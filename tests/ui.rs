use openidea_plugin::{
    Plugin, ProcessOutput,
    mock::MockHost,
    views::{ViewEvent, Views},
};
use openidea_yapi::YapiPlugin;
use serde_json::{Value, json};
const JAVA: &str = r#"@RestController public class Demo { @GetMapping("/hello") public String hello(){return "";} }"#;
fn event(p: &mut YapiPlugin, h: &MockHost, v: Value) {
    p.handle("sync", ViewEvent::Message(v.to_string()), &h.invocation())
        .unwrap();
}
fn last(h: &MockHost) -> Value {
    serde_json::from_str(&h.view_messages().last().unwrap().1).unwrap()
}

#[test]
fn command_parse_failure_reaches_panel_and_replaces_stale_selection() {
    let h = MockHost::install().with_capabilities(&[
        "project.read",
        "editor.read",
        "storage",
        "process:curl",
    ]);
    h.add_file("Demo.java", JAVA);
    h.select_paths(&["/project/Demo.java"]);
    let mut p = YapiPlugin::default();
    p.run_command("preview", &h.invocation(), None).unwrap();
    h.on_process("curl", |_, stdin| {
        let data = if stdin.unwrap().contains("/api/project/get") {
            json!({"_id":1,"name":"fixture"})
        } else {
            json!([])
        };
        Ok(ProcessOutput {
            status: Some(0),
            stdout: format!("{}\nOI_YAPI_STATUS:200", json!({"errcode":0,"data":data})),
            stderr: String::new(),
        })
    });
    event(
        &mut p,
        &h,
        json!({"action":"preview","base":"http://fixture","token":"fixture-token"}),
    );
    assert!(last(&h)["plan"].is_object());
    let nonce = last(&h)["nonce"].clone();
    let requests = h.process_runs().len();
    h.add_file("Callback.java", r#"@RestController class Callback {
        @PostMapping("/internal/callback") public String callback(@RequestBody Input body) { return ""; }
    } class Input { Map<String, MissingValue> result; }"#);
    h.select_paths(&["/project/Callback.java"]);
    let error = p.run_command("preview", &h.invocation(), None).unwrap_err();
    event(&mut p, &h, json!({"action":"ready"}));
    assert_eq!(last(&h)["selected"], json!(["/project/Callback.java"]));
    assert!(last(&h)["plan"].is_null());
    assert!(
        last(&h)["status"]
            .as_str()
            .unwrap()
            .contains(&error.to_string())
    );
    assert!(
        last(&h)["status"]
            .as_str()
            .unwrap()
            .contains("MissingValue")
    );
    event(
        &mut p,
        &h,
        json!({"action":"sync","nonce":nonce,"selected":[0]}),
    );
    assert!(last(&h)["status"].as_str().unwrap().contains("预览已失效"));
    assert_eq!(h.process_runs().len(), requests);
}

#[test]
fn preview_from_focused_controller_reports_parse_error_without_network() {
    let h = MockHost::install();
    let text = r#"@RestController class Callback {
        @PostMapping("/internal/callback") public String callback(@RequestBody Missing body) { return ""; }
    }"#;
    h.add_file("Callback.java", text);
    h.open_editor("/project/Callback.java", "java", text, &[]);
    let mut p = YapiPlugin::default();
    event(
        &mut p,
        &h,
        json!({"action":"preview","base":"http://fixture","token":"fixture-token"}),
    );
    assert_eq!(last(&h)["selected"], json!(["/project/Callback.java"]));
    assert!(last(&h)["status"].as_str().unwrap().contains("Missing"));
    assert!(h.process_runs().is_empty());
}
#[test]
fn scanning_is_local_and_token_never_enters_storage_or_view() {
    let h = MockHost::install().with_capabilities(&[
        "project.read",
        "editor.read",
        "storage",
        "process:curl",
    ]);
    h.add_file("Demo.java", JAVA);
    h.select_paths(&["/project/Demo.java"]);
    h.on_process("curl", |_, stdin| {
        let data = if stdin.unwrap().contains("/api/project/get") {
            json!({"_id":1,"name":"fixture"})
        } else {
            json!([])
        };
        Ok(ProcessOutput {
            status: Some(0),
            stdout: format!("{}\nOI_YAPI_STATUS:200", json!({"errcode":0,"data":data})),
            stderr: String::new(),
        })
    });
    let mut p = YapiPlugin::default();
    p.run_command("preview", &h.invocation(), None).unwrap();
    assert!(h.process_runs().is_empty());
    event(
        &mut p,
        &h,
        json!({"action":"preview","base":"http://fixture","token":"sensitive-fixture"}),
    );
    assert_eq!(
        last(&h)["plan"]["items"][0]["action"],
        "新增",
        "{}",
        last(&h)["status"]
    );
    assert!(!format!("{:?}", h.storage()).contains("sensitive-fixture"));
    assert!(!format!("{:?}", h.view_messages()).contains("sensitive-fixture"));
    let count = h.process_runs().len();
    event(
        &mut p,
        &h,
        json!({"action":"sync","nonce":last(&h)["nonce"],"selected":[0]}),
    );
    assert_eq!(h.process_runs().len(), count); // 默认确认框取消，不执行网络写入。
    event(
        &mut p,
        &h,
        json!({"action":"preview","base":"http://fixture"}),
    );
    assert!(last(&h)["plan"].is_object());
    let count = h.process_runs().len();
    drop(p);
    let mut restarted = YapiPlugin::default();
    event(&mut restarted, &h, json!({"action":"ready"}));
    assert_eq!(last(&h)["base"], "http://fixture");
    assert_eq!(last(&h)["hasToken"], false);
    event(
        &mut restarted,
        &h,
        json!({"action":"preview","base":"http://fixture"}),
    );
    assert!(last(&h)["plan"].is_null());
    assert_eq!(h.process_runs().len(), count);
}
#[test]
fn switching_project_does_not_reuse_configuration_or_preview() {
    let h = MockHost::install();
    h.add_file("Demo.java", JAVA);
    h.select_paths(&["/project/Demo.java"]);
    let mut p = YapiPlugin::default();
    p.run_command("preview", &h.invocation(), None).unwrap();
    h.set_project_root(Some("/other"));
    event(&mut p, &h, json!({"action":"ready"}));
    assert_eq!(last(&h)["base"], "");
    assert!(last(&h)["plan"].is_null());
}

#[test]
fn clear_session_token_invalidates_preview_without_external_tools() {
    let h = MockHost::install().with_capabilities(&[
        "project.read",
        "editor.read",
        "storage",
        "process:curl",
    ]);
    h.add_file("Demo.java", JAVA);
    h.select_paths(&["/project/Demo.java"]);
    h.on_process("curl", |_, stdin| {
        let data = if stdin.unwrap().contains("/api/project/get") {
            json!({"_id":1,"name":"fixture"})
        } else {
            json!([])
        };
        Ok(ProcessOutput {
            status: Some(0),
            stdout: format!("{}\nOI_YAPI_STATUS:200", json!({"errcode":0,"data":data})),
            stderr: String::new(),
        })
    });
    let mut p = YapiPlugin::default();
    p.run_command("preview", &h.invocation(), None).unwrap();
    event(
        &mut p,
        &h,
        json!({"action":"preview","base":"http://fixture","token":"session-secret"}),
    );
    assert!(last(&h)["plan"].is_object());
    let count = h.process_runs().len();
    event(&mut p, &h, json!({"action":"forget"}));
    assert_eq!(last(&h)["hasToken"], false);
    assert!(last(&h)["plan"].is_null());
    event(
        &mut p,
        &h,
        json!({"action":"preview","base":"http://fixture"}),
    );
    assert!(last(&h)["plan"].is_null());
    assert_eq!(h.process_runs().len(), count);
    assert!(!format!("{:?}", h.storage()).contains("session-secret"));
    assert!(!format!("{:?}", h.view_messages()).contains("session-secret"));
}

#[test]
fn issue_10_saved_token_is_locked_after_restart_and_bound_to_project_and_server() {
    use openidea_plugin::host::storage;
    let h = MockHost::install().with_capabilities(&[
        "project.read",
        "editor.read",
        "storage",
        "process:curl",
    ]);
    h.add_file("Demo.java", JAVA);
    h.select_paths(&["/project/Demo.java"]);
    h.on_process("curl", |_, stdin| {
        let request = stdin.unwrap();
        assert!(request.contains("token=sample-secret"));
        assert!(!request.contains("fixture passphrase"));
        let data = if request.contains("/api/project/get") {
            json!({"_id":1,"name":"fixture"})
        } else {
            json!([])
        };
        Ok(ProcessOutput {
            status: Some(0),
            stdout: format!("{}\nOI_YAPI_STATUS:200", json!({"errcode":0,"data":data})),
            stderr: String::new(),
        })
    });
    let save = |base: &str| json!({"action":"preview","base":base,"token":"sample-secret","remember":true,"passphrase":"fixture passphrase"});
    let unlock =
        |base: &str, password: &str| json!({"action":"preview","base":base,"passphrase":password});
    let base = "https://example.test/a";
    let other = "https://example.test/b";
    let mut p = YapiPlugin::default();
    p.run_command("preview", &h.invocation(), None).unwrap();
    event(&mut p, &h, save("https://EXAMPLE.test/a/"));
    assert!(last(&h)["plan"].is_object(), "{}", last(&h)["status"]);
    assert_eq!(last(&h)["hasSavedToken"], true);
    let key_a = storage::keys("token.").unwrap().pop().unwrap();
    let encrypted = storage::get(&key_a).unwrap().unwrap();
    event(&mut p, &h, save(base));
    assert_ne!(storage::get(&key_a).unwrap().unwrap(), encrypted);
    drop(p);

    let mut p = YapiPlugin::default();
    p.run_command("preview", &h.invocation(), None).unwrap();
    assert_eq!(last(&h)["hasToken"], false);
    assert_eq!(last(&h)["hasSavedToken"], true);
    let requests = h.process_runs().len();
    for password in ["", "wrong passphrase"] {
        event(&mut p, &h, unlock(base, password));
        assert!(last(&h)["status"].as_str().unwrap().contains("口令"));
        assert_eq!(last(&h)["hasToken"], false);
        assert!(last(&h)["plan"].is_null());
    }
    event(&mut p, &h, unlock(other, "fixture passphrase"));
    assert_eq!(last(&h)["hasSavedToken"], false);
    assert_eq!(h.process_runs().len(), requests);
    event(&mut p, &h, unlock(base, "fixture passphrase"));
    assert!(last(&h)["plan"].is_object(), "{}", last(&h)["status"]);
    event(&mut p, &h, json!({"action":"forget"}));
    assert_eq!(last(&h)["hasToken"], false);
    assert_eq!(last(&h)["hasSavedToken"], true);

    event(&mut p, &h, save(other));
    let key_b = storage::keys("token.")
        .unwrap()
        .into_iter()
        .find(|k| k != &key_a)
        .unwrap();
    storage::set(&key_b, &encrypted).unwrap();
    event(&mut p, &h, json!({"action":"forget"}));
    let requests = h.process_runs().len();
    event(&mut p, &h, unlock(other, "fixture passphrase"));
    assert!(last(&h)["plan"].is_null());
    assert_eq!(last(&h)["hasToken"], false);

    h.set_project_root(Some("/other"));
    h.select_paths(&["/other/Demo.java"]);
    p.run_command("preview", &h.invocation(), None).unwrap();
    event(&mut p, &h, unlock(base, "fixture passphrase"));
    assert_eq!(last(&h)["hasSavedToken"], false);
    assert_eq!(h.process_runs().len(), requests);
    for secret in ["sample-secret", "fixture passphrase", "wrong passphrase"] {
        assert!(!format!("{:?}", h.storage()).contains(secret));
        assert!(!format!("{:?}", h.view_messages()).contains(secret));
    }
    assert!(!format!("{:?}", h.view_messages()).contains(&encrypted));

    h.set_project_root(Some("/project"));
    event(&mut p, &h, json!({"action":"delete_saved","base":other}));
    assert!(storage::get(&key_b).unwrap().is_some());
    h.answer_next_prompt(Some(&[]));
    event(&mut p, &h, json!({"action":"delete_saved","base":other}));
    assert!(storage::get(&key_b).unwrap().is_none());
    assert!(storage::get(&key_a).unwrap().is_some());
    assert_eq!(last(&h)["hasSavedToken"], false);
    assert_eq!(last(&h)["hasToken"], false);
    assert!(last(&h)["plan"].is_null());
    assert_eq!(h.process_runs().len(), requests);
}

#[test]
fn issue_10_empty_passphrase_or_failed_preview_never_saves_credentials() {
    let h = MockHost::install().with_capabilities(&[
        "project.read",
        "editor.read",
        "storage",
        "process:curl",
    ]);
    h.add_file("Demo.java", JAVA);
    h.select_paths(&["/project/Demo.java"]);
    let mut p = YapiPlugin::default();
    p.run_command("preview", &h.invocation(), None).unwrap();
    let mut save = json!({"action":"preview","base":"https://example.test","remember":true,"token":"sample-secret","passphrase":" "});
    event(&mut p, &h, save.clone());
    assert!(last(&h)["status"].as_str().unwrap().contains("口令"));
    assert!(h.process_runs().is_empty());
    h.on_process("curl", |_, _| {
        Ok(ProcessOutput {
            status: Some(0),
            stdout: "{\"errcode\":1}\nOI_YAPI_STATUS:200".into(),
            stderr: String::new(),
        })
    });
    save["passphrase"] = json!("fixture passphrase");
    event(&mut p, &h, save);
    assert_eq!(h.process_runs().len(), 1);
    assert!(h.storage().is_empty());
    assert!(last(&h)["plan"].is_null());
}

#[test]
fn recreated_instance_ignores_legacy_remember_configuration() {
    use openidea_plugin::host;
    use sha2::{Digest, Sha256};
    let h = MockHost::install().with_capabilities(&["storage", "project.read"]);
    let key = format!("target.{:x}", Sha256::digest(b"/project\0config"));
    host::storage::set(&key, r#"{"base":"http://fixture","remember":true}"#).unwrap();
    let mut p = YapiPlugin::default();
    event(&mut p, &h, json!({"action":"ready"}));
    assert_eq!(last(&h)["base"], "http://fixture");
    assert_eq!(last(&h)["hasToken"], false);
    event(
        &mut p,
        &h,
        json!({"action":"preview","base":"http://fixture"}),
    );
    assert!(last(&h)["plan"].is_null());
    assert!(h.process_runs().is_empty());
    assert_eq!(
        host::storage::get(&key).unwrap().unwrap(),
        r#"{"base":"http://fixture","remember":true}"#
    );
}

#[test]
fn dependency_failure_keeps_context_and_never_requests_yapi() {
    let h = MockHost::install().with_capabilities(&[
        "project.read",
        "editor.read",
        "storage",
        "process:curl",
    ]);
    h.add_file("pom.xml", "<project/>");
    h.add_file("C.java", r#"import external.Reply; @RestController class C { @GetMapping("/external") public Reply<String> get() { return null; } }"#);
    h.select_paths(&["/project/C.java"]);
    let mut p = YapiPlugin::default();
    assert!(p.run_command("preview", &h.invocation(), None).is_err());
    event(
        &mut p,
        &h,
        json!({"action":"preview","base":"http://fixture","token":"secret","maven":{"settings":"/custom/settings.xml","repository":"/custom/repo"}}),
    );
    let status = last(&h)["status"].as_str().unwrap().to_string();
    assert!(status.contains("process:mvn"), "{status}");
    assert!(status.contains("Reply"), "{status}");
    assert_eq!(last(&h)["maven"]["settings"], "/custom/settings.xml");
    assert!(last(&h)["plan"].is_null());
    assert!(!h.process_runs().iter().any(|r| r.program == "curl"));
}

fn large_project() -> MockHost {
    let h = MockHost::install().with_capabilities(&[
        "project.read",
        "editor.read",
        "storage",
        "process:curl",
    ]);
    for i in 0..5001 {
        h.add_file(&format!("unrelated/Unused{i}.java"), "class Unused {}");
    }
    h
}

#[test]
fn issue_10_directory_preview_deduplicates_and_rescans_before_sync() {
    for large in [false, true] {
        let h = if large {
            large_project()
        } else {
            MockHost::install().with_capabilities(&[
                "project.read",
                "editor.read",
                "storage",
                "process:curl",
            ])
        };
        h.add_dir("web");
        h.add_dir("web/nested");
        h.add_file("web/Demo.java", JAVA);
        h.add_file("web/nested/Orders.java", "class Orders {}");
        h.open_editor(
            "/project/web/nested/Orders.java",
            "java",
            r#"package web; import data.Order;
            @Controller class Orders {
                // 查询订单
                @GetMapping("/orders") public Order list() {return null;}
            }"#,
            &[],
        );
        h.add_file(
            "data/Order.java",
            "package data; class Order { String name; }",
        );
        h.add_file(
            "web/OtherController.java",
            "class OtherController {} class DTO {}",
        );
        h.add_file("web/Empty.java", "@RestController class Empty {}");
        h.add_file("web/notes.md", "说明");
        h.add_file("web2/Outside.java", JAVA);
        h.select_paths(&[
            "/project/web",
            "/project/web/nested",
            "/project/web/Demo.java",
        ]);
        let mut p = YapiPlugin::default();
        p.run_command("preview", &h.invocation(), None).unwrap();
        assert!(last(&h)["status"].as_str().unwrap().contains("2 个接口"));
        assert!(h.process_runs().is_empty());
        h.on_process("curl", |_, stdin| {
            let data = if stdin.unwrap().contains("/api/project/get") {
                json!({"_id":1,"name":"fixture"})
            } else {
                json!([])
            };
            Ok(ProcessOutput {
                status: Some(0),
                stdout: format!("{}\nOI_YAPI_STATUS:200", json!({"errcode":0,"data":data})),
                stderr: String::new(),
            })
        });
        event(
            &mut p,
            &h,
            json!({"action":"preview","base":"http://fixture","token":"fixture-token"}),
        );
        let view = last(&h);
        let items = view["plan"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        let orders = items.iter().find(|i| i["path"] == "/orders").unwrap();
        assert_eq!(orders["payload"]["title"], "查询订单");
        assert!(
            orders["payload"]["res_body"]
                .as_str()
                .unwrap()
                .contains("name")
        );
        let before = h.process_runs().len();
        h.add_file(
            "web/Added.java",
            &JAVA.replace("Demo", "Added").replace("/hello", "/added"),
        );
        h.answer_next_prompt(Some(&[]));
        event(
            &mut p,
            &h,
            json!({"action":"sync","nonce":view["nonce"],"selected":[0]}),
        );
        assert!(last(&h)["status"].as_str().unwrap().contains("源码已变化"));
        assert!(last(&h)["plan"].is_null());
        assert_eq!(h.process_runs().len(), before);
    }
}

#[test]
fn issue_10_empty_invalid_and_conflicting_directories_never_start_sync() {
    let h = MockHost::install();
    h.add_dir("empty");
    h.add_file("empty/Service.java", "class Service {}");
    h.add_file("empty/README.md", "");
    h.add_dir("web");
    h.add_file("web/Demo.java", JAVA);
    h.add_file("web/Duplicate.java", &JAVA.replace("Demo", "Duplicate"));
    let mut p = YapiPlugin::default();
    for (selection, expected) in [
        ("/project/empty", "没有可同步"),
        ("/project/empty/README.md", "Java"),
        ("/project/web", "相同接口"),
    ] {
        h.select_paths(&[selection]);
        let err = p.run_command("preview", &h.invocation(), None).unwrap_err();
        assert!(err.to_string().contains(expected), "{err}");
        assert!(last(&h)["plan"].is_null());
    }
    assert!(h.process_runs().is_empty());
}

#[test]
fn issue_10_directory_does_not_skip_unsupported_inherited_routes() {
    let h = MockHost::install();
    h.add_dir("web");
    h.add_file("web/Demo.java", JAVA);
    h.add_file(
        "web/Child.java",
        "@RestController class Child extends Base {}",
    );
    h.select_paths(&["/project/web"]);
    let mut p = YapiPlugin::default();
    let err = p.run_command("preview", &h.invocation(), None).unwrap_err();
    assert!(err.to_string().contains("继承映射"), "{err}");
    assert!(last(&h)["plan"].is_null());
    assert!(h.process_runs().is_empty());
}

#[test]
fn issue_10_directory_limits_are_applied_before_network_access() {
    let h = MockHost::install();
    h.add_dir("web");
    h.select_paths(&["/project/web"]);
    let mut p = YapiPlugin::default();
    for i in 0..201 {
        h.add_file(
            &format!("web/Demo{i}.java"),
            &JAVA
                .replace("Demo", &format!("Demo{i}"))
                .replace("/hello", &format!("/hello{i}")),
        );
    }
    let err = p.run_command("preview", &h.invocation(), None).unwrap_err();
    assert!(err.to_string().contains("200"), "{err}");
    assert!(h.process_runs().is_empty());
}

#[test]
fn issue_10_large_directory_names_are_literal_and_not_globs() {
    let h = large_project();
    h.add_dir("web[1]");
    h.add_file("web[1]/Demo.java", JAVA);
    h.add_file("web222/Demo.java", JAVA);
    h.add_file("web1/Demo.java", JAVA);
    h.select_paths(&["/project/web[1]"]);
    let mut p = YapiPlugin::default();
    p.run_command("preview", &h.invocation(), None).unwrap();
    assert!(last(&h)["status"].as_str().unwrap().contains("1 个接口"));
    assert!(h.process_runs().is_empty());
}

#[test]
fn issue_10_large_folder_is_not_silently_truncated() {
    let h = large_project();
    h.add_file("Web.java", JAVA);
    h.select_paths(&["/project"]);
    let mut p = YapiPlugin::default();
    let err = p.run_command("preview", &h.invocation(), None).unwrap_err();
    assert!(err.to_string().contains("5000"), "{err}");
    assert!(h.process_runs().is_empty());
}

#[test]
fn issue_11_small_file_count_over_20_mib_previews_and_syncs_only_selected_api() {
    let h = MockHost::install().with_capabilities(&[
        "project.read",
        "editor.read",
        "storage",
        "process:curl",
    ]);
    let filler = format!("/*{}*/", "注".repeat((1024 * 1024 - 4) / 3));
    for i in 0..20 {
        h.add_file(&format!("other/Unused{i}.java"), &filler);
    }
    h.add_dir("web");
    h.add_file(
        "web/Orders.java",
        r#"package web; import dto.Order; @RestController class Orders {
            @GetMapping("/orders") public Order list(){return null;}
        }"#,
    );
    h.add_file("other/Outside.java", JAVA);
    h.add_file("model/Order.java", "package dto; class Order { int id; }");
    h.open_editor(
        "/project/model/Order.java",
        "java",
        "package dto; class Order { String number; }",
        &[],
    );
    h.select_paths(&["/project/web/Orders.java"]);
    let mut p = YapiPlugin::default();
    p.run_command("preview", &h.invocation(), None).unwrap();
    assert!(last(&h)["status"].as_str().unwrap().contains("1 个接口"));
    assert!(h.process_runs().is_empty());

    h.on_process("curl", |_, stdin| {
        let input = stdin.unwrap();
        let data = if input.contains("/api/project/get") {
            json!({"_id":1,"name":"fixture"})
        } else if input.contains("/api/interface/list_menu") {
            json!([{"_id":2,"name":"Orders","list":[]}])
        } else {
            assert!(input.contains("/api/interface/add"));
            assert!(input.contains("/orders"));
            json!({"_id":3})
        };
        Ok(ProcessOutput {
            status: Some(0),
            stdout: format!("{}\nOI_YAPI_STATUS:200", json!({"errcode":0,"data":data})),
            stderr: String::new(),
        })
    });
    event(
        &mut p,
        &h,
        json!({"action":"preview","base":"http://fixture","token":"fixture-token"}),
    );
    let view = last(&h);
    let items = view["plan"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["path"], "/orders");
    let schema: Value =
        serde_json::from_str(items[0]["payload"]["res_body"].as_str().unwrap()).unwrap();
    assert_eq!(schema["properties"]["number"]["type"], "string");
    h.answer_next_prompt(Some(&[]));
    event(
        &mut p,
        &h,
        json!({"action":"sync","nonce":view["nonce"],"selected":[0]}),
    );
    assert!(last(&h)["status"].as_str().unwrap().contains("新增 1"));
    h.select_paths(&["/project/web"]);
    p.run_command("preview", &h.invocation(), None).unwrap();
    assert!(last(&h)["status"].as_str().unwrap().contains("1 个接口"));

    // 选区本身超限时不能截断目录，或沿用上次预览。
    let before = h.process_runs().len();
    h.select_paths(&["/project"]);
    let error = p.run_command("preview", &h.invocation(), None).unwrap_err();
    assert!(error.to_string().contains("20 MiB"), "{error}");
    assert!(last(&h)["plan"].is_null());
    assert_eq!(h.process_runs().len(), before);
}

#[test]
fn issue_11_oversized_file_only_blocks_when_needed() {
    let large = " ".repeat(1024 * 1024 + 1);
    for unsaved in [false, true] {
        let h = MockHost::install();
        h.add_file("Demo.java", JAVA);
        if unsaved {
            h.add_file("Big.java", "class Big {}");
            h.open_editor("/project/Big.java", "java", &large, &[]);
        } else {
            h.add_file("Big.java", &large);
        }
        let mut p = YapiPlugin::default();
        h.select_paths(&["/project/Demo.java"]);
        p.run_command("preview", &h.invocation(), None).unwrap();
        h.select_paths(&["/project/Big.java"]);
        let error = p.run_command("preview", &h.invocation(), None).unwrap_err();
        assert!(error.to_string().contains("1 MiB"), "{error}");
        assert!(last(&h)["plan"].is_null());
        assert!(h.process_runs().is_empty());
    }
}

#[test]
fn large_project_resolves_only_controller_dependencies_across_modules() {
    let h = large_project();
    h.add_file(
        "api/C.java",
        r#"package api; import dto.Input;
        @RestController class C { @PostMapping("/internal/callback")
        public Input call(@RequestBody Input body) { return body; } }"#,
    );
    h.add_file(
        "model/Input.java",
        "package dto; class Input { Detail detail; }",
    );
    h.add_file(
        "model/Detail.java",
        "package dto; class Detail { String name; }",
    );
    h.add_file(
        "other/Input.java",
        "package other; class Input { Missing wrong; }",
    );
    h.add_file("unrelated/Huge.java", &" ".repeat(1024 * 1024 + 1));
    h.add_file("api/D.java", r#"package api; import dto.Input;
        @RestController class D { @GetMapping("/internal/other") public Input get() { return null; } }"#);
    h.open_editor(
        "/project/model/Detail.java",
        "java",
        "package dto; class Detail { int count; }",
        &[],
    );
    h.select_paths(&["/project/api/C.java", "/project/api/D.java"]);
    let mut p = YapiPlugin::default();
    p.run_command("preview", &h.invocation(), None).unwrap();
    assert!(last(&h)["status"].as_str().unwrap().contains("2"));
    assert!(h.process_runs().is_empty());
    h.on_process("curl", |_, stdin| {
        let data = if stdin.unwrap().contains("/api/project/get") {
            json!({"_id":1,"name":"fixture"})
        } else {
            json!([])
        };
        Ok(ProcessOutput {
            status: Some(0),
            stdout: format!("{}\nOI_YAPI_STATUS:200", json!({"errcode":0,"data":data})),
            stderr: String::new(),
        })
    });
    event(
        &mut p,
        &h,
        json!({"action":"preview","base":"http://fixture","token":"fixture-token"}),
    );
    let plan = last(&h);
    assert_eq!(plan["plan"]["items"].as_array().unwrap().len(), 2, "{plan}");
    for item in plan["plan"]["items"].as_array().unwrap() {
        let schema: Value =
            serde_json::from_str(item["payload"]["res_body"].as_str().unwrap()).unwrap();
        assert_eq!(
            schema["properties"]["detail"]["properties"]["count"]["type"],
            "integer"
        );
        assert!(schema["properties"].get("wrong").is_none());
    }
}

#[test]
fn large_project_keeps_wildcard_import_ambiguity_and_size_guards() {
    for (imports, dto, expected) in [
        (
            "import a.*; import b.*;",
            "package a; class Input { String name; }".to_string(),
            "同名歧义",
        ),
        ("import a.Input;", " ".repeat(1024 * 1024 + 1), "1 MiB"),
    ] {
        let h = large_project();
        h.add_file("C.java", &format!("{imports} @RestController class C {{ @GetMapping(\"/x\") public Input get() {{ return null; }} }}"));
        h.add_file("a/Input.java", &dto);
        h.add_file("b/Input.java", "package b; class Input { int id; }");
        h.select_paths(&["/project/C.java"]);
        let error = YapiPlugin::default()
            .run_command("preview", &h.invocation(), None)
            .unwrap_err()
            .to_string();
        assert!(error.contains(expected), "{error}");
        assert!(h.process_runs().is_empty());
    }
}

#[test]
fn small_project_keeps_types_declared_in_non_matching_filenames() {
    let h = MockHost::install();
    h.add_file(
        "C.java",
        r#"@RestController class C { @GetMapping("/x") public Reply get(){ return null; } }"#,
    );
    h.add_file(
        "Models.java",
        "class Reply { String text; } class Other { int id; }",
    );
    h.select_paths(&["/project/C.java"]);
    YapiPlugin::default()
        .run_command("preview", &h.invocation(), None)
        .unwrap();
}

#[test]
fn large_project_rejects_duplicate_fully_qualified_dtos() {
    let h = large_project();
    h.add_file("C.java", r#"import dto.Reply; @RestController class C { @GetMapping("/x") public Reply get(){ return null; } }"#);
    for module in ["one", "two"] {
        h.add_file(
            &format!("{module}/Reply.java"),
            "package dto; class Reply { String text; }",
        );
    }
    h.select_paths(&["/project/C.java"]);
    let e = YapiPlugin::default()
        .run_command("preview", &h.invocation(), None)
        .unwrap_err()
        .to_string();
    assert!(e.contains("同名歧义"), "{e}");
}

#[test]
fn large_project_does_not_hide_duplicate_types_in_multi_class_files() {
    let h = large_project();
    h.add_file("C.java", r#"import dto.Input; @RestController class C { @GetMapping("/x") public Input get(){ return null; } }"#);
    h.add_file(
        "Input.java",
        "package dto; class Input { Detail value; } class Detail { String text; }",
    );
    h.add_file("Detail.java", "package dto; class Detail { int id; }");
    h.select_paths(&["/project/C.java"]);
    let e = YapiPlugin::default()
        .run_command("preview", &h.invocation(), None)
        .unwrap_err()
        .to_string();
    assert!(e.contains("独立文件"), "{e}");
}

#[test]
fn issue_3_nested_response_generates_complete_yapi_preview_in_large_and_small_projects() {
    for large in [false, true] {
        let h = if large {
            large_project()
        } else {
            MockHost::install().with_capabilities(&[
                "project.read",
                "editor.read",
                "storage",
                "process:curl",
            ])
        };
        h.add_file(
            "ModelAchievementController.java",
            include_str!("fixtures/nested/ModelAchievementController.java"),
        );
        h.add_file(
            "ModelAchievementOverviewResp.java",
            include_str!("fixtures/nested/ModelAchievementOverviewResp.java"),
        );
        h.select_paths(&["/project/ModelAchievementController.java"]);
        let mut p = YapiPlugin::default();
        p.run_command("preview", &h.invocation(), None).unwrap();
        assert!(h.process_runs().is_empty());
        h.on_process("curl", |_, stdin| {
            let data = if stdin.unwrap().contains("/api/project/get") {
                json!({"_id":1,"name":"fixture"})
            } else {
                json!([])
            };
            Ok(ProcessOutput {
                status: Some(0),
                stdout: format!("{}\nOI_YAPI_STATUS:200", json!({"errcode":0,"data":data})),
                stderr: String::new(),
            })
        });
        event(
            &mut p,
            &h,
            json!({"action":"preview","base":"http://fixture","token":"fixture-token"}),
        );
        let result = last(&h);
        let items = result["plan"]["items"]
            .as_array()
            .unwrap_or_else(|| panic!("{result}"));
        assert_eq!(items.len(), 1);
        let payload = &items[0]["payload"];
        assert_eq!(payload["path"], "/model/achievement/overview");
        let schema: Value = serde_json::from_str(payload["res_body"].as_str().unwrap()).unwrap();
        assert_eq!(schema["properties"].as_object().unwrap().len(), 6);
        for section in [
            "model",
            "warning",
            "judged",
            "product",
            "battle",
            "instruction",
        ] {
            let props = &schema["properties"][section]["properties"];
            assert_eq!(props.as_object().unwrap().len(), 2);
            assert_eq!(props["total"]["type"], "integer");
            assert_eq!(props["mom"]["type"], "integer");
        }
    }
}

#[test]
fn large_project_finds_direct_nested_response_in_outer_file() {
    for (imports, ty) in [
        ("import dto.Outer;", "Outer.Inner"),
        ("import dto.Outer.Inner;", "Inner"),
        ("import static dto.Outer.Inner;", "Inner"),
        ("", "dto.Outer.Inner"),
    ] {
        let h = large_project();
        h.add_file("C.java", &format!(r#"package api; {imports} @RestController class C {{ @GetMapping("/nested") public {ty} get() {{ return null; }} }}"#));
        h.add_file(
            "Outer.java",
            "package dto; class Outer { static class Inner { String value; } }",
        );
        h.add_file(
            "unrelated/dto.java",
            "package unrelated; class dto {} class Other {}",
        );
        h.select_paths(&["/project/C.java"]);
        YapiPlugin::default()
            .run_command("preview", &h.invocation(), None)
            .unwrap();
        assert!(h.process_runs().is_empty());
    }
}

#[test]
fn issue_5_json_format_reaches_yapi_preview_in_large_and_small_projects() {
    for large in [false, true] {
        let h = if large {
            large_project()
        } else {
            MockHost::install().with_capabilities(&[
                "project.read",
                "editor.read",
                "storage",
                "process:curl",
            ])
        };
        h.add_file(
            "StatController.java",
            r#"@RestController class StatController {
            @GetMapping("/stats") public Stat stat() { return null; }
        }"#,
        );
        h.add_file(
            "Stat.java",
            r#"class Stat {
            @JsonFormat(pattern="yyyy-MM-dd", timezone="GMT+8") LocalDate statDate;
        }"#,
        );
        h.select_paths(&["/project/StatController.java"]);
        let mut p = YapiPlugin::default();
        p.run_command("preview", &h.invocation(), None).unwrap();
        assert!(h.process_runs().is_empty());
        h.on_process("curl", |_, stdin| {
            let data = if stdin.unwrap().contains("/api/project/get") {
                json!({"_id":1,"name":"fixture"})
            } else {
                json!([])
            };
            Ok(ProcessOutput {
                status: Some(0),
                stdout: format!("{}\nOI_YAPI_STATUS:200", json!({"errcode":0,"data":data})),
                stderr: String::new(),
            })
        });
        event(
            &mut p,
            &h,
            json!({"action":"preview","base":"http://fixture","token":"fixture-token"}),
        );
        let result = last(&h);
        let item = &result["plan"]["items"][0];
        assert_eq!(item["action"], "新增", "{result}");
        assert_eq!(item["payload"]["path"], "/stats");
        let schema: Value =
            serde_json::from_str(item["payload"]["res_body"].as_str().unwrap()).unwrap();
        let field = &schema["properties"]["statDate"];
        assert_eq!(field["type"], "string");
        assert!(field.get("format").is_none());
        assert!(
            field["description"]
                .as_str()
                .unwrap()
                .contains("yyyy-MM-dd")
        );
        assert!(field["description"].as_str().unwrap().contains("GMT+8"));
    }
}

#[test]
fn issue_9_recipient_enum_reaches_preview_in_large_and_small_projects() {
    for large in [false, true] {
        let h = if large {
            large_project()
        } else {
            MockHost::install().with_capabilities(&[
                "project.read",
                "editor.read",
                "storage",
                "process:curl",
            ])
        };
        h.add_file("api/Orders.java", r#"package api; import dto.CostOrderRecipientsListV2Resp;
            @RestController class Orders {
                @GetMapping("/recipients") public CostOrderRecipientsListV2Resp list() { return null; }
            }"#);
        h.add_file("dto/CostOrderRecipientsListV2Resp.java",
            "package dto; import model.RecipientType; class CostOrderRecipientsListV2Resp { RecipientType recipientType; }");
        h.add_file("model/RecipientType.java",
            "package model; enum RecipientType { PERSON(1), COMPANY(2); RecipientType(int code) {} }");
        h.select_paths(&["/project/api/Orders.java"]);
        let mut p = YapiPlugin::default();
        p.run_command("preview", &h.invocation(), None).unwrap();
        assert!(h.process_runs().is_empty());
        h.on_process("curl", |_, stdin| {
            let data = if stdin.unwrap().contains("/api/project/get") {
                json!({"_id":1,"name":"fixture"})
            } else {
                json!([])
            };
            Ok(ProcessOutput {
                status: Some(0),
                stdout: format!("{}\nOI_YAPI_STATUS:200", json!({"errcode":0,"data":data})),
                stderr: String::new(),
            })
        });
        event(
            &mut p,
            &h,
            json!({"action":"preview","base":"http://fixture","token":"fixture-token"}),
        );
        let result = last(&h);
        let item = &result["plan"]["items"][0];
        assert_eq!(item["action"], "新增", "{result}");
        let schema: Value =
            serde_json::from_str(item["payload"]["res_body"].as_str().unwrap()).unwrap();
        assert_eq!(
            schema["properties"]["recipientType"],
            json!({"type":"string","enum":["PERSON","COMPANY"]})
        );
    }
}

#[test]
fn issue_7_reported_dto_reaches_preview_in_large_and_small_projects() {
    for large in [false, true] {
        let h = if large {
            large_project()
        } else {
            MockHost::install().with_capabilities(&[
                "project.read",
                "editor.read",
                "storage",
                "process:curl",
            ])
        };
        h.add_file(
            "LedgerController.java",
            r#"@RestController class LedgerController {
            @GetMapping("/ledger") public ModelAchievementLedgerResp ledger() { return null; }
        }"#,
        );
        h.add_file(
            "ModelAchievementLedgerResp.java",
            include_str!("fixtures/json_format/ModelAchievementLedgerResp.java"),
        );
        h.select_paths(&["/project/LedgerController.java"]);
        let mut p = YapiPlugin::default();
        p.run_command("preview", &h.invocation(), None).unwrap();
        assert!(h.process_runs().is_empty());
        h.on_process("curl", |_, stdin| {
            let data = if stdin.unwrap().contains("/api/project/get") {
                json!({"_id":1,"name":"fixture"})
            } else {
                json!([])
            };
            Ok(ProcessOutput {
                status: Some(0),
                stdout: format!("{}\nOI_YAPI_STATUS:200", json!({"errcode":0,"data":data})),
                stderr: String::new(),
            })
        });
        event(
            &mut p,
            &h,
            json!({"action":"preview","base":"http://fixture","token":"fixture-token"}),
        );
        let result = last(&h);
        let item = &result["plan"]["items"][0];
        assert_eq!(item["action"], "新增", "{result}");
        assert_eq!(item["payload"]["path"], "/ledger");
        let schema: Value =
            serde_json::from_str(item["payload"]["res_body"].as_str().unwrap()).unwrap();
        assert_eq!(schema["properties"].as_object().unwrap().len(), 3);
        assert_eq!(schema["properties"]["models"]["type"], "array");
        for nested in [
            &schema["properties"]["models"]["items"],
            &schema["properties"]["totalRow"],
        ] {
            assert_eq!(nested["properties"].as_object().unwrap().len(), 2);
            assert_eq!(nested["properties"]["id"]["type"], "integer");
            assert_eq!(nested["properties"]["Name"]["type"], "string");
        }
        assert_eq!(schema["properties"]["statDate"]["type"], "string");
        assert!(schema["properties"]["statDate"].get("format").is_none());
        let desc = schema["properties"]["statDate"]["description"]
            .as_str()
            .unwrap();
        assert!(desc.contains("yyyy-MM-dd"), "{schema}");
    }
}

#[test]
fn binary_fields_reach_the_preview_payload_without_remote_writes() {
    let h = MockHost::install().with_capabilities(&[
        "project.read",
        "editor.read",
        "storage",
        "process:curl",
    ]);
    h.add_file(
        "Demo.java",
        r#"@RestController class Demo {
        @PostMapping("/bytes") public Payload echo(@RequestBody Payload body) { return body; }
    } class Payload { byte[] payload; Byte[] boxed; byte[][] chunks; }"#,
    );
    h.select_paths(&["/project/Demo.java"]);
    h.on_process("curl", |_, stdin| {
        let request = stdin.unwrap();
        let data = if request.contains("/api/project/get") {
            json!({"_id":1,"name":"fixture"})
        } else if request.contains("/api/interface/list_menu") {
            json!([])
        } else {
            panic!("preview must not write");
        };
        Ok(ProcessOutput {
            status: Some(0),
            stdout: format!("{}\nOI_YAPI_STATUS:200", json!({"errcode":0,"data":data})),
            stderr: String::new(),
        })
    });
    let mut plugin = YapiPlugin::default();
    plugin
        .run_command("preview", &h.invocation(), None)
        .unwrap();
    assert!(h.process_runs().is_empty());
    event(
        &mut plugin,
        &h,
        json!({"action":"preview","base":"http://fixture","token":"fixture-token"}),
    );
    let panel = last(&h);
    let item = &panel["plan"]["items"][0];
    assert_eq!(item["action"], "新增", "{}", panel["status"]);
    for body in ["req_body_other", "res_body"] {
        let schema: Value = serde_json::from_str(item["payload"][body].as_str().unwrap()).unwrap();
        assert_eq!(schema["properties"]["payload"], json!({"type":"string"}));
        assert_eq!(
            schema["properties"]["boxed"],
            json!({"type":"array","items":{"type":"integer"}})
        );
        assert_eq!(
            schema["properties"]["chunks"],
            json!({"type":"array","items":{"type":"string"}})
        );
    }
    assert_eq!(h.process_runs().len(), 2);
}
