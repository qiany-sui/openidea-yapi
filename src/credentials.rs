use aes_gcm::{
    Aes256Gcm, KeyInit,
    aead::{Aead, Payload},
};
use argon2::{Algorithm, Argon2, Params, Version};
use openidea_plugin::{Error, host::storage};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

#[derive(Serialize, Deserialize)]
struct SavedToken {
    salt: [u8; 16],
    nonce: [u8; 12],
    ciphertext: Vec<u8>,
}

// v1 固定派生参数。存储键同时用于认证，复制密文到其他项目或服务地址无法解锁。
pub(crate) fn key(root: &str, base: &str) -> String {
    format!("token.v1.{:x}", Sha256::digest(format!("{root}\0{base}")))
}

fn cipher(passphrase: &str, salt: &[u8; 16]) -> Result<Aes256Gcm, Error> {
    let params = Params::new(19 * 1024, 2, 1, Some(32)).map_err(|_| "无法初始化口令参数")?;
    let mut key = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(passphrase.as_bytes(), salt, key.as_mut())
        .map_err(|_| "无法派生本机加密密钥")?;
    Aes256Gcm::new_from_slice(key.as_ref()).map_err(|_| "无法初始化本机加密".into())
}

pub(crate) fn save(key: &str, token: &str, passphrase: &str) -> Result<(), Error> {
    let mut salt = [0u8; 16];
    let mut nonce = [0u8; 12];
    getrandom::fill(&mut salt).map_err(|_| "无法获取安全随机数")?;
    getrandom::fill(&mut nonce).map_err(|_| "无法获取安全随机数")?;
    let ciphertext = cipher(passphrase, &salt)?
        .encrypt(
            &nonce.into(),
            Payload {
                msg: token.as_bytes(),
                aad: key.as_bytes(),
            },
        )
        .map_err(|_| "无法加密项目 token")?;
    let saved = SavedToken {
        salt,
        nonce,
        ciphertext,
    };
    storage::set(
        key,
        &serde_json::to_string(&saved).map_err(|_| "无法保存加密 token")?,
    )
}

pub(crate) fn unlock(key: &str, passphrase: &str) -> Result<Zeroizing<String>, Error> {
    let saved = storage::get(key)?.ok_or("请输入当前项目和服务地址的 YApi token")?;
    if passphrase.trim().is_empty() {
        return Err("本机已保存加密 token，请输入解锁口令或重新输入 token".into());
    }
    let saved: SavedToken =
        serde_json::from_str(&saved).map_err(|_| "已保存的 token 格式无效，请重新输入 token")?;
    let token = cipher(passphrase, &saved.salt)?
        .decrypt(
            &saved.nonce.into(),
            Payload {
                msg: &saved.ciphertext,
                aad: key.as_bytes(),
            },
        )
        .map_err(|_| "口令错误或已保存的 token 损坏，请重试或重新输入 token")?;
    let token = Zeroizing::new(String::from_utf8(token).map_err(|_| "已保存的 token 格式无效")?);
    crate::transport::validate_token(&token)?;
    Ok(token)
}
