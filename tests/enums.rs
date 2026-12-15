use openidea_yapi::parse::{analyze, analyze_with_resolver};
use serde_json::{Value, json};

#[test]
fn issue_9_recipient_type_constants_are_not_dto_fields() {
    let input = [
        (
            "OrderController.java".into(),
            r#"@RestController class OrderController {
                @GetMapping("/recipients") public CostOrderRecipientsListV2Resp list() { return null; }
            }"#.into(),
        ),
        (
            "CostOrderRecipientsListV2Resp.java".into(),
            r#"class CostOrderRecipientsListV2Resp {
                /** 收件人类型 */
                @NotNull private RecipientType recipientType;
                private Long id;
            }"#.into(),
        ),
        (
            "RecipientType.java".into(),
            r#"@Getter public enum RecipientType implements Serializable {
                /** 个人 */ PERSON(1, "个人,收件人"),
                COMPANY(2, "公司);"), // 不把构造参数拆成常量
                ;
                private final int code;
                private final String label;
                RecipientType(int code, String label) { this.code = code; this.label = label; }
                public int getCode() { return code; }
            }"#.into(),
        ),
    ];
    let apis = analyze(&input, &["OrderController.java".into()]).unwrap();
    let resp = &apis[0].response_schema;
    assert_eq!(resp["properties"]["id"]["type"], "integer");
    assert_eq!(resp["required"], json!(["recipientType"]));
    assert_eq!(
        resp["properties"]["recipientType"],
        json!({"type":"string","enum":["PERSON","COMPANY"],"description":"收件人类型"})
    );
}

fn enum_schema(declaration: &str) -> Result<Value, String> {
    let source = format!(
        r#"@RestController class C {{
            @PostMapping("/kind") public Kind item(@RequestBody Kind body) {{ return body; }}
        }} {declaration}"#
    );
    let apis = analyze(&[("C.java".into(), source)], &["C.java".into()])?;
    assert_eq!(
        apis[0].request_schema.as_ref(),
        Some(&apis[0].response_schema)
    );
    Ok(apis[0].response_schema.clone())
}

#[test]
fn enum_names_and_literal_json_properties_reach_both_bodies() {
    for (source, values) in [
        ("enum Kind { B, A }", json!(["B", "A"])),
        ("enum Kind { ONLY; }", json!(["ONLY"])),
        (
            r#"enum Kind { @JsonProperty("") EMPTY, LAST }"#,
            json!(["", "LAST"]),
        ),
        (
            "enum Kind { @JsonProperty EMPTY, LAST }",
            json!(["", "LAST"]),
        ),
        (
            r#"enum Kind {
                A("user's (primary", 1) { public int id() { return 1; } },
                B("other", 2) { public int id() { return 2; } };
                Kind(String label, int code) {}
                public abstract int id();
            }"#,
            json!(["A", "B"]),
        ),
        (
            r#"enum Kind { @JsonProperty("a,b") A, @com.fasterxml.jackson.annotation.JsonProperty(value="乙") B, @Deprecated C, }"#,
            json!(["a,b", "乙", "C"]),
        ),
    ] {
        assert_eq!(
            enum_schema(source).unwrap(),
            json!({"type":"string","enum":values})
        );
    }
}

#[test]
fn enum_query_parameters_are_scalar_even_without_request_param() {
    let source = r#"@RestController class C {
        @GetMapping("/search") public String list(Kind type, @RequestParam Kind other) { return ""; }
    } enum Kind { A, B }"#;
    let apis = analyze(&[("C.java".into(), source.into())], &["C.java".into()]).unwrap();
    assert_eq!(apis[0].query.len(), 2);
    assert_eq!(apis[0].query[0]["name"], "type");
    assert_eq!(apis[0].query[1]["name"], "other");
}

#[test]
fn enum_nested_in_dto_resolves_in_arrays_lists_and_maps() {
    let source = r#"@RestController class C {
        @PostMapping("/batch") public Batch batch(@RequestBody Batch body) { return body; }
    }
    enum Kind { OTHER }
    class Batch {
        enum Kind { ONE, TWO }
        Kind[] types;
        List<Kind> kinds;
        Map<String, Kind> byId;
    }"#;
    let apis = analyze(&[("C.java".into(), source.into())], &["C.java".into()]).unwrap();
    let expected = json!({"type":"string","enum":["ONE","TWO"]});
    for body in [
        apis[0].request_schema.as_ref().unwrap(),
        &apis[0].response_schema,
    ] {
        let fields = &body["properties"];
        assert_eq!(fields["types"]["items"], expected);
        assert_eq!(fields["kinds"]["items"], expected);
        assert_eq!(fields["byId"]["additionalProperties"], expected);
    }
}

#[test]
fn enum_from_java_8_jar_keeps_constants_and_serialization_annotations() {
    use std::{
        fs,
        io::Write,
        path::Path,
        process::{Command, Stdio},
    };
    let java = std::env::var("YAPI_TEST_JAVA").unwrap_or("java".into());
    let bin = Path::new(&java).parent().unwrap();
    let dir = std::env::temp_dir().join(format!("yapi-enum-test-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    for name in ["JsonProperty", "JsonValue"] {
        fs::write(dir.join(format!("{name}.java")), format!(
            "package com.fasterxml.jackson.annotation; import java.lang.annotation.*;
             @Retention(RetentionPolicy.RUNTIME) public @interface {name} {{ String value() default \"\"; }}"
        )).unwrap();
    }
    fs::write(
        dir.join("RecipientType.java"),
        r#"package fixture;
        import com.fasterxml.jackson.annotation.*;
        public enum RecipientType {
            @JsonProperty("person") PERSON(1), COMPANY(2);
            static final RecipientType DEFAULT = PERSON;
            private final int code;
            RecipientType(int code) { this.code = code; }
            public int getCode() { return code; }
            static { if (System.currentTimeMillis() > 0) throw new AssertionError(); }
        }
        enum Custom { A; @JsonValue public int value() { return ordinal(); } }"#,
    )
    .unwrap();
    let compiled = Command::new(bin.join("javac"))
        .current_dir(&dir)
        .args([
            "--release",
            "8",
            "-d",
            ".",
            "JsonProperty.java",
            "JsonValue.java",
            "RecipientType.java",
        ])
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    assert!(
        Command::new(bin.join("jar"))
            .current_dir(&dir)
            .args(["cf", "types.jar", "fixture"])
            .status()
            .unwrap()
            .success()
    );
    let mut child = Command::new(java)
        .args([
            "-jar",
            concat!(env!("CARGO_MANIFEST_DIR"), "/resources/java-types.jar"),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(
        child.stdin.take().unwrap(),
        "{}\nfixture.RecipientType\nfixture.Custom",
        dir.join("types.jar").display()
    )
    .unwrap();
    let output = child.wait_with_output().unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert!(output.status.success());
    let metadata: Value = serde_json::from_slice(&output.stdout).unwrap();
    let parse = |name: &str| {
        let source = format!(
            r#"import fixture.{name}; @RestController class C {{
            @GetMapping("/type") public {name} get() {{ return null; }}
        }}"#
        );
        analyze_with_resolver(
            &[("C.java".into(), source)],
            &["C.java".into()],
            &mut |names| {
                let key = &names[0];
                Ok(vec![(
                    format!("dependency:{key}"),
                    metadata[key].as_str().unwrap().into(),
                )])
            },
        )
    };
    assert_eq!(
        parse("RecipientType").unwrap()[0].response_schema,
        json!({"type":"string","enum":["person","COMPANY"]})
    );
    assert!(parse("Custom").unwrap_err().contains("JsonValue"));
}

#[test]
fn enum_rejects_custom_json_and_incomplete_constants_instead_of_guessing() {
    for (source, detail) in [
        ("enum Kind { A; @JsonValue int code; }", "JsonValue"),
        (
            "enum Kind { A; @JsonValue public String label() { return name(); } }",
            "JsonValue",
        ),
        (
            "enum Kind { A; @JsonCreator static Kind from(int n) { return A; } }",
            "JsonCreator",
        ),
        (
            "@JsonFormat(shape=JsonFormat.Shape.OBJECT) enum Kind { A }",
            "JsonFormat",
        ),
        ("enum Kind { @JsonProperty(Keys.A) A, B }", "JsonProperty"),
        ("enum Kind { @JsonIgnore A, B }", "JsonIgnore"),
        (
            r#"enum Kind { A { @JsonProperty("other") public int getCode() { return 1; } }, B }"#,
            "JsonProperty",
        ),
        ("enum Kind { }", "枚举"),
        ("enum Kind { A,,B }", "枚举"),
        ("enum Kind { A B }", "枚举"),
        (r#"enum Kind { A, @JsonProperty("A") B }"#, "重复"),
    ] {
        let error = enum_schema(source).unwrap_err();
        assert!(
            error.contains("Kind") && error.contains(detail),
            "{source}: {error}"
        );
    }
}
