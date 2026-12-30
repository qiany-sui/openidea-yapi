use crate::{
    credentials,
    dependencies::{DependencyResolver, MavenConfig},
    parse,
    transport::{Client, normalize_base},
    yapi::{self, Plan},
};
use openidea_plugin::{
    Error, FileKind, Invocation, Plugin,
    host::{self, Project},
    views::{Body, View, ViewEvent, Viewport, Views},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use zeroize::Zeroizing;

#[derive(Default, Serialize, Deserialize)]
struct Config {
    base: String,
    #[serde(default)]
    maven: MavenConfig,
}
#[derive(Default)]
struct State {
    config: Config,
    selected: Vec<String>,
    token: Zeroizing<String>,
    plan: Option<Plan>,
    nonce: u64,
    status: String,
}
#[derive(Default)]
pub struct YapiPlugin {
    projects: BTreeMap<String, State>,
    next_nonce: u64,
}

fn project(ctx: &Invocation) -> Result<(Project, String), Error> {
    let p = ctx.project().ok_or("请先打开并信任 Java 项目")?;
    let root = p.root()?;
    Ok((p, root))
}
fn config_key(root: &str) -> String {
    format!(
        "target.{:x}",
        Sha256::digest(format!("{root}\0config").as_bytes())
    )
}

const MAX_JAVA_FILES: usize = 5000;
const JAVA_SEARCH_LIMIT: u32 = MAX_JAVA_FILES as u32 + 1;

fn source_limit(total: u64, size: u64) -> Option<&'static str> {
    if size > 1024 * 1024 {
        Some("单个 Java 文件超过 1 MiB，请缩小源码文件后同步")
    } else if total + size > 20 * 1024 * 1024 {
        Some("Java 源码超过 20 MiB，请打开较小的模块后同步")
    } else {
        None
    }
}

fn read_java(p: &Project, task: &host::Task, path: &str, count: usize) -> Result<String, Error> {
    if task.is_cancelled() {
        return Err(Error::Cancelled);
    }
    if count >= MAX_JAVA_FILES {
        return Err("接口相关 Java 源码超过 5000 个文件，请减少所选 Controller".into());
    }
    task.report(count as u32, None, Some("读取接口相关 Java 源码"));
    p.read_file(path)
}

// 只有完整源码能放进预算时，才全量解析以兼容多顶层类和非标准文件名。
fn small_project_sources(
    p: &Project,
    task: &host::Task,
    paths: &BTreeSet<String>,
) -> Result<Option<BTreeMap<String, String>>, Error> {
    if paths.len() > MAX_JAVA_FILES {
        return Ok(None);
    }
    let mut total = 0;
    for path in paths {
        if task.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let size = p.stat(path)?.size;
        if source_limit(total, size).is_some() {
            return Ok(None);
        }
        total += size;
    }
    // 未保存的编辑器内容可能比磁盘文件大，超限时丢弃整份缓存，按选区重新读取。
    let mut files = BTreeMap::new();
    total = 0;
    for path in paths {
        let text = read_java(p, task, path, files.len())?;
        let size = text.len() as u64;
        if source_limit(total, size).is_some() {
            return Ok(None);
        }
        total += size;
        files.insert(path.clone(), text);
    }
    Ok(Some(files))
}

fn directory_files(p: &Project, prefix: &str) -> Result<Vec<String>, Error> {
    let root = format!("{}/", p.root()?.trim_end_matches('/'));
    let relative = prefix.strip_prefix(&root).ok_or("所选目录不在当前项目内")?;
    // 文件夹名里的 glob 字符不能改变选区，搜索后再按完整目录前缀过滤。
    let pattern = relative.replace(['*', '?', '[', ']', '{', '}', '\\'], "?");
    let mut found = p.find_files(&format!("{pattern}**/*.java"), JAVA_SEARCH_LIMIT)?;
    if found.len() > MAX_JAVA_FILES {
        return Err("所选目录中的 Java 文件超过 5000 个，请选择较小的目录".into());
    }
    found.retain(|path| path.starts_with(prefix));
    Ok(found)
}

fn scan(p: &Project, selected: &[String], config: &MavenConfig) -> Result<Vec<parse::Api>, Error> {
    let task = host::begin_task("YApi：解析 Controller 与 DTO", true);
    if selected.is_empty() {
        return Err("请在 Controller 文件或目录上执行「YApi：预览并同步」".into());
    }
    let mut paths: BTreeSet<_> = p
        .find_files("**/*.java", JAVA_SEARCH_LIMIT)?
        .into_iter()
        .collect();
    let mut directories = BTreeSet::new();
    let mut controllers = BTreeSet::new();
    for path in selected {
        if path.ends_with(".java") {
            controllers.insert(path.clone());
            paths.insert(path.clone());
        } else if p.stat(path)?.kind == FileKind::Directory {
            directories.insert(format!("{}/", path.trim_end_matches('/')));
        } else {
            return Err("请选择 Java Controller 文件或目录".into());
        }
    }
    let project_files = small_project_sources(p, &task, &paths)?;
    let on_demand = project_files.is_none();
    let mut cache = project_files.unwrap_or_default();
    let mut total: u64 = cache.values().map(|text| text.len() as u64).sum();
    let mut load = |cache: &mut BTreeMap<String, String>, path: &str| -> Result<(), Error> {
        if cache.contains_key(path) {
            return Ok(());
        }
        let text = read_java(p, &task, path, cache.len())?;
        if let Some(error) = source_limit(total, text.len() as u64) {
            return Err(error.into());
        }
        total += text.len() as u64;
        cache.insert(path.to_owned(), text);
        Ok(())
    };
    if on_demand {
        paths = controllers.clone();
        for prefix in &directories {
            paths.extend(directory_files(p, prefix)?);
        }
        for path in paths {
            load(&mut cache, &path)?;
        }
    }
    let mut input = parse::Sources::default();
    for (path, text) in &cache {
        if task.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let file = parse::source(path, text);
        if directories.iter().any(|dir| path.starts_with(dir)) && file.has_controller() {
            controllers.insert(path.clone());
        }
        if on_demand {
            if !controllers.contains(path) {
                continue;
            }
            file.check_top_level_types()?;
        }
        input.push(file);
    }
    if controllers.is_empty() {
        return Err("所选目录中没有可同步的 Spring Controller 接口".into());
    }
    let mut apis = Vec::new();
    for path in &controllers {
        if task.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let mut resolver = DependencyResolver::new(p, path, config);
        apis.extend(input.analyze(std::slice::from_ref(path), &mut |names| {
            if task.is_cancelled() {
                return Err("解析已取消".into());
            }
            if on_demand {
                let mut candidates = BTreeSet::new();
                for name in names {
                    // 成员类型声明在外部类文件中，例如 dto.Outer.Inner 位于 Outer.java。
                    for simple in name.rsplit('.') {
                        let found = p
                            .find_files(&format!("**/{simple}.java"), JAVA_SEARCH_LIMIT)
                            .map_err(|e| e.to_string())?;
                        if found.len() > MAX_JAVA_FILES {
                            return Err(format!(
                                "类型 {simple} 的候选源码超过 5000 个，请打开较小的模块"
                            ));
                        }
                        candidates.extend(found);
                    }
                }
                let mut sources = Vec::new();
                for candidate in candidates {
                    load(&mut cache, &candidate).map_err(|e| e.to_string())?;
                    let text = &cache[&candidate];
                    let file = parse::source(&candidate, text);
                    if file.declares_any(names) {
                        file.check_top_level_types()?;
                        sources.push((candidate, text.clone()));
                    }
                }
                if !sources.is_empty() {
                    return Ok(sources);
                }
            }
            resolver.resolve(names)
        })?);
        if apis.len() > yapi::MAX_APIS {
            return Err("所选接口超过 200 个，请减少文件或选择较小的目录".into());
        }
    }
    let mut identities = BTreeSet::new();
    for api in &apis {
        if !identities.insert((&api.method, &api.path)) {
            return Err(
                format!("多个 Controller 定义相同接口：{} {}", api.method, api.path).into(),
            );
        }
    }
    Ok(apis)
}
impl YapiPlugin {
    fn state(&mut self, root: &str) -> Result<&mut State, Error> {
        if !self.projects.contains_key(root) {
            let config = host::storage::get(&config_key(root))?
                .map(|s| serde_json::from_str(&s))
                .transpose()
                .map_err(|_| "YApi 本机配置损坏")?
                .unwrap_or_default();
            self.projects.insert(
                root.into(),
                State {
                    config,
                    ..Default::default()
                },
            );
        }
        Ok(self.projects.get_mut(root).unwrap())
    }
    fn publish(&mut self, root: &str) -> Result<(), Error> {
        let s = self.state(root)?;
        let saved = !s.config.base.is_empty()
            && host::storage::get(&credentials::key(root, &s.config.base))?.is_some();
        host::post_view_message(
            "sync",
            &json!({
                "base":s.config.base,"maven":s.config.maven,"selected":s.selected,
                "hasToken":!s.token.is_empty(),"hasSavedToken":saved,
                "nonce":s.nonce,"plan":s.plan,"status":s.status
            })
            .to_string(),
        )
    }
    fn message(&mut self, ctx: &Invocation, raw: &str) -> Result<(), Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Message {
            action: String,
            #[serde(default)]
            base: String,
            #[serde(default)]
            token: String,
            #[serde(default)]
            remember: bool,
            #[serde(default)]
            passphrase: String,
            #[serde(default)]
            maven: Option<MavenConfig>,
            #[serde(default)]
            nonce: u64,
            #[serde(default)]
            selected: Vec<usize>,
        }
        let mut msg: Message = serde_json::from_str(raw).map_err(|_| "无效的 YApi 操作")?;
        let supplied = Zeroizing::new(std::mem::take(&mut msg.token));
        let passphrase = Zeroizing::new(std::mem::take(&mut msg.passphrase));
        let (p, root) = project(ctx)?;
        if msg.action == "ready" {
            return self.publish(&root);
        }
        if msg.action == "preview" {
            self.next_nonce += 1;
            let nonce = self.next_nonce;
            let state = self.state(&root)?;
            state.plan = None;
            state.nonce = nonce;
            let base = normalize_base(&msg.base)?;
            if state.config.base != base {
                state.token = Zeroizing::new(String::new());
            }
            state.config.base = base;
            if let Some(maven) = msg.maven {
                state.config.maven = maven;
            }
            let key = credentials::key(&root, &state.config.base);
            if msg.remember && passphrase.trim().is_empty() {
                return Err("请设置本机解锁口令，或取消勾选加密保存".into());
            }
            if !supplied.is_empty() {
                crate::transport::validate_token(&supplied)?;
                state.token = supplied;
            } else if state.token.is_empty() {
                state.token = credentials::unlock(&key, &passphrase)?;
            }
            if state.selected.is_empty()
                && let Some(editor) = ctx.editor()
                && editor.path().ends_with(".java")
            {
                state.selected.push(editor.path());
            }
            let apis = scan(&p, &state.selected, &state.config.maven)?;
            let mut client = Client::new(&state.config.base, &state.token)?;
            let plan = yapi::preview(&mut client, &apis)?;
            host::storage::set(
                &config_key(&root),
                &serde_json::to_string(&state.config).map_err(|_| "无法保存配置")?,
            )?;
            // 预览成功后才替换已保存的凭据，避免输错 token 覆盖可用密文。
            if msg.remember {
                credentials::save(&key, &state.token, &passphrase)?;
            }
            state.status = format!(
                "已预览 {} 个接口。目标项目为 {}（{}）",
                plan.items.len(),
                plan.project_name,
                plan.project_id
            );
            if msg.remember {
                state.status.push_str("\n已在本机加密保存 token。");
            }
            state.plan = Some(plan);
        } else if msg.action == "sync" {
            let state = self.state(&root)?;
            if msg.nonce != state.nonce {
                return Err("预览已失效，请重新预览".into());
            }
            let plan = state.plan.take().ok_or("预览已失效，请重新预览")?;
            if msg.selected.is_empty() {
                state.status = "未选择接口，没有写入".into();
                return self.publish(&root);
            }
            if !host::confirm(
                "同步到 YApi",
                &format!(
                    "目标：{}\n项目：{}（{}）\n将同步选中的 {} 个接口。不会删除远端接口。",
                    state.config.base,
                    plan.project_name,
                    plan.project_id,
                    msg.selected.len()
                ),
            )? {
                state.status = "已取消，没有写入".into();
                return self.publish(&root);
            }
            let apis = scan(&p, &state.selected, &state.config.maven)?;
            if serde_json::to_value(&apis).ok() != serde_json::to_value(&plan.apis).ok() {
                return Err("源码已变化，请重新预览".into());
            }
            let mut client = Client::new(&state.config.base, &state.token)?;
            state.status = yapi::execute(&mut client, &plan, &msg.selected)?;
        } else if msg.action == "delete_saved" {
            let state = self.state(&root)?;
            let base = normalize_base(&msg.base)?;
            if state.config.base != base {
                return Err("服务地址已变化，请重新核对后删除".into());
            }
            if host::confirm(
                "删除本机加密 token",
                &format!(
                    "删除当前项目在 {base} 的加密 token，并清除会话 token？此操作不会撤销 YApi 服务端的 token。"
                ),
            )? {
                host::storage::delete(&credentials::key(&root, &base))?;
                state.token = Zeroizing::new(String::new());
                state.plan = None;
                state.status = "已删除当前项目和服务地址的本机加密 token".into();
            }
        } else if msg.action == "forget" {
            let state = self.state(&root)?;
            state.token = Zeroizing::new(String::new());
            state.plan = None;
            state.status = "已清除会话 token，请重新输入 token 或解锁后预览".into();
        } else {
            return Err("未知的 YApi 操作".into());
        }
        self.publish(&root)
    }
}
impl Plugin for YapiPlugin {
    fn run_command(
        &mut self,
        id: &str,
        ctx: &Invocation,
        _arg: Option<&str>,
    ) -> Result<Option<String>, Error> {
        if id != "preview" {
            return Err("未知命令".into());
        }
        let (p, root) = project(ctx)?;
        let mut selected = ctx.selected_paths();
        if selected.is_empty()
            && let Some(e) = ctx.editor()
        {
            selected.push(e.path());
        }
        let s = self.state(&root)?;
        s.selected = selected.clone();
        s.plan = None;
        s.status = "正在解析所选 Controller…".into();
        host::reveal_view("sync")?;
        self.publish(&root)?;
        let result = scan(&p, &selected, &self.state(&root)?.config.maven);
        self.state(&root)?.status = match &result {
            Ok(apis) => format!(
                "解析到 {} 个接口。核对 YApi 地址，输入项目 token 或解锁后预览。",
                apis.len()
            ),
            Err(error) => format!("解析失败：{error}\n未生成同步预览，没有写入 YApi。"),
        };
        self.publish(&root)?;
        host::refresh_view("sync");
        result.map(|_| None)
    }
}
impl Views for YapiPlugin {
    fn render(
        &mut self,
        _view: &str,
        _viewport: Option<Viewport>,
        ctx: &Invocation,
    ) -> Result<View, Error> {
        if ctx.project().is_none() {
            return Ok(View::message(
                "请先打开 Java 项目，再从 Controller 执行 YApi 同步。",
            ));
        }
        Ok(View::new(Body::Html(include_str!("view.html").into())))
    }
    fn handle(&mut self, _view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        if let ViewEvent::Message(raw) = event {
            let raw = Zeroizing::new(raw);
            if let Err(e) = self.message(ctx, &raw) {
                let (_, root) = project(ctx)?;
                let s = self.state(&root)?;
                s.plan = None;
                s.status = e.to_string();
                self.publish(&root)?;
            }
        }
        Ok(())
    }
}
