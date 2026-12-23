use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn cli(dir: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kyorux-plugin"));
    cmd.current_dir(dir).env("CARGO_NET_OFFLINE", "true");
    cmd
}

fn success(cmd: &mut Command) -> String {
    let output = cmd.output().unwrap();
    assert!(output.status.success(), "{cmd:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn failed(output: Output, code: i32) -> String {
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    String::from_utf8(output.stderr).unwrap()
}

fn new(dir: &Path, name: &str) -> Command {
    let mut cmd = cli(dir);
    cmd.args(["new", name, "--sdk-path"])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap());
    cmd
}

#[test]
fn new_project_builds_and_passes_check() {
    let tmp = tempfile::tempdir().unwrap();
    success(&mut new(tmp.path(), "my-check"));
    let project = tmp.path().join("my-check");
    for path in [
        "schema.json",
        "README.md",
        ".gitignore",
        "kong.yml",
        "compare/example.yaml",
        "compare/case.schema.json",
    ] {
        assert!(project.join(path).is_file(), "{path}");
    }
    success(
        Command::new(env!("CARGO"))
            .args(["test", "--offline"])
            .current_dir(&project),
    );
    success(cli(&project).arg("build"));
    let wasm = project.join("my-check.wasm");
    let bytes = fs::read(&wasm).unwrap();
    let report: Value = serde_json::from_str(&success(cli(&project).args([
        "check",
        "my-check.wasm",
        "--json",
    ])))
    .unwrap();
    assert_eq!(report["ok"], true);
    assert_eq!(report["name"], "my-check");
    assert_eq!(report["size"], bytes.len());
    assert_eq!(report["outbound_http"], false);
    assert_eq!(report["phases"], serde_json::json!(["access"]));
    assert_eq!(report["contract"], "0.1.0");
    assert_eq!(report["declared_reads"], serde_json::json!([]));
    assert_eq!(
        report["gateway_versions"],
        serde_json::json!(["2.0.0-beta.3"])
    );
    fs::write(project.join("schema.json"), "{}").unwrap();
    assert!(failed(cli(&project).arg("build").output().unwrap(), 1).contains("schema"));
    assert_eq!(fs::read(wasm).unwrap(), bytes);
}

#[test]
fn new_refuses_existing_directory() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("exists")).unwrap();
    for (name, reason) in [
        ("exists", "already exists"),
        ("key-auth", "bundled"),
        ("Bad_Name", "name"),
    ] {
        let message = failed(new(tmp.path(), name).output().unwrap(), 1);
        assert!(message.contains(reason), "{message}");
        assert_eq!(message.lines().count(), 1);
    }
    failed(cli(tmp.path()).arg("check").output().unwrap(), 2);
}

#[test]
fn check_reports_each_item() {
    let tmp = tempfile::tempdir().unwrap();
    success(&mut new(tmp.path(), "show-items"));
    let project = tmp.path().join("show-items");
    success(cli(&project).arg("build"));
    let output = success(cli(&project).args(["check", "show-items.wasm"]));
    assert!(!output.contains('\x1b'));
    for label in [
        "contract",
        "name",
        "schema",
        "phases",
        "declared reads",
        "gateway versions",
        "imports",
        "outbound HTTP",
        "size",
    ] {
        assert!(
            output
                .lines()
                .any(|line| line.contains(label) && line.contains("ok")),
            "{label}: {output}"
        );
    }
    fs::write(project.join("bad.wasm"), b"broken").unwrap();
    let bad = cli(&project)
        .args(["check", "bad.wasm", "--json"])
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&bad.stdout).unwrap();
    assert_eq!(report["ok"], false);
    assert!(report["error"].as_str().unwrap().contains("component"));
}

#[test]
fn build_explains_missing_wasm_target() {
    let tmp = tempfile::tempdir().unwrap();
    let message = failed(
        cli(tmp.path())
            .arg("build")
            .env("RUSTC", tmp.path().join("missing"))
            .output()
            .unwrap(),
        1,
    );
    assert!(
        message.contains("rustup target add wasm32-unknown-unknown"),
        "{message}"
    );
    let message = failed(
        cli(tmp.path())
            .arg("build")
            .env("PATH", tmp.path())
            .output()
            .unwrap(),
        1,
    );
    assert!(message.contains("rustup component add cargo"), "{message}");
}

#[test]
fn exported_schema_generates_typed_config_and_defaults() {
    let tmp = tempfile::tempdir().unwrap();
    let schema = tmp.path().join("export.json");
    fs::write(&schema,serde_json::json!({"name":"imported","fields":[
        {"consumer":{"type":"foreign","reference":"consumers"}},
        {"config":{"type":"record","fields":[
            {"type":{"type":"string","required":true}},
            {"max-age":{"type":"integer","default":12}},
            {"enabled":{"type":"boolean","default":false}},
            {"aliases":{"type":"set","elements":{"type":"string"}}},
            {"nest":{"type":"array","elements":{"type":"record","fields":[{"rate":{"type":"number","required":true}}]}}},
            {"map":{"type":"map","keys":{"type":"string"},"values":{"type":"integer"}}},
            {"other":{"type":"any"}}
        ]}}
    ]}).to_string()).unwrap();
    let message = failed(
        new(tmp.path(), "mismatch")
            .arg("--from-schema")
            .arg(&schema)
            .output()
            .unwrap(),
        1,
    );
    assert!(message.contains("imported") && !tmp.path().join("mismatch").exists());
    success(new(tmp.path(), "imported").arg("--from-schema").arg(schema));
    let project = tmp.path().join("imported");
    let file = project.join("src/config.rs");
    let mut source = fs::read_to_string(&file).unwrap();
    assert!(source.contains("serde_json::Value") && source.contains("//"));
    source.push_str(r##"
#[test]
fn mapped_config() {
    assert!(serde_json::from_str::<Config>("{}").is_err());
    let config: Config = serde_json::from_str(r#"{"type":"bearer","aliases":["a"],"nest":[{"rate":0.5}],"map":{"k":2}}"#).unwrap();
    assert_eq!(config.max_age,12_i64);
    assert!(!config.enabled);
    assert_eq!(config.aliases.unwrap()[0],"a");
    assert_eq!(config.nest.unwrap()[0].rate,0.5_f64);
    assert_eq!(config.map.unwrap()["k"],2_i64);
}
"##);
    fs::write(file, source).unwrap();
    success(
        Command::new(env!("CARGO"))
            .args(["test", "--offline"])
            .current_dir(&project),
    );
    success(cli(&project).arg("build"));
}

#[test]
fn default_dependency_uses_the_sdk_release_tag() {
    let tmp = tempfile::tempdir().unwrap();
    success(cli(tmp.path()).args(["new", "tagged"]));
    let manifest = fs::read_to_string(tmp.path().join("tagged/Cargo.toml")).unwrap();
    assert!(manifest.contains("git = \"https://github.com/kyoruxhq/kyorux-plugin-sdk\""));
    assert!(manifest.contains(&format!("tag = \"v{}\"", env!("CARGO_PKG_VERSION"))));
}

#[test]
fn bad_schema_is_rejected_before_creating_a_project() {
    let tmp = tempfile::tempdir().unwrap();
    let schema = tmp.path().join("bad.json");
    for spec in [
        serde_json::json!({"type":"array"}),
        serde_json::json!({"type":"integer","required":"false"}),
        serde_json::json!({"type":"integer","default":"bad"}),
        serde_json::json!({"type":"set","elements":{"type":"number"},"default":["bad"]}),
    ] {
        fs::write(
            &schema,
            serde_json::json!({"name":"broken","fields":[
                {"config":{"type":"record","fields":[{"sample":spec}]}}
            ]})
            .to_string(),
        )
        .unwrap();
        let error = failed(
            new(tmp.path(), "broken")
                .arg("--from-schema")
                .arg(&schema)
                .output()
                .unwrap(),
            1,
        );
        assert!(error.contains("sample"), "{error}");
        assert!(!tmp.path().join("broken").exists());
    }
}

#[test]
fn admin_api_export_gets_the_plugin_name() {
    let tmp = tempfile::tempdir().unwrap();
    let schema = tmp.path().join("export.json");
    // As returned by GET /schemas/plugins/header-auth.
    fs::write(&schema, r#"{"entity_checks":[],"fields":[{"config":{"fields":[{"keys":{"required":true,"type":"array","elements":{"type":"string"}}}],"type":"record","required":true}}]}"#).unwrap();
    success(new(tmp.path(), "exported").arg("--from-schema").arg(schema));
    let schema = fs::read_to_string(tmp.path().join("exported/schema.json")).unwrap();
    assert!(schema.contains(r#""name": "exported""#), "{schema}");
}

#[test]
fn check_identifies_outbound_http_in_the_example() {
    let tmp = tempfile::tempdir().unwrap();
    success(&mut new(tmp.path(), "http-auth"));
    let project = tmp.path().join("http-auth");
    for file in ["schema.json", "src/lib.rs"] {
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../examples/http-auth")
                .join(file),
            project.join(file),
        )
        .unwrap();
    }
    success(cli(&project).arg("build"));
    let report: Value = serde_json::from_str(&success(cli(&project).args([
        "check",
        "http-auth.wasm",
        "--json",
    ])))
    .unwrap();
    assert_eq!(report["outbound_http"], true);
    assert!(
        report["imports"]
            .as_array()
            .unwrap()
            .iter()
            .any(|import| import == "kyorux:plugin/http@0.1.0")
    );
}

#[test]
fn warns_for_unchecked_rules_and_requires_lock_and_version() {
    let dir = tempfile::tempdir().unwrap();
    let schema = dir.path().join("input.json");
    let descriptor = serde_json::json!({
        "name":"guard", "entity_checks":[],
        "fields":[{"config":{"type":"record","fields":[
            {"header":{"type":"string","match":"abc","custom_validator":true,"other_rule":1}}
        ]}}]
    });
    fs::write(&schema, descriptor.to_string()).unwrap();
    let project = dir.path().join("guard");
    let warn = |output: Output| {
        assert!(output.status.success(), "{output:?}");
        let text = String::from_utf8_lossy(&output.stderr);
        for rule in ["match", "custom_validator", "entity_checks", "other_rule"] {
            assert!(text.contains(rule), "{text}");
        }
    };
    warn(
        new(dir.path(), "guard")
            .arg("--from-schema")
            .arg(schema)
            .output()
            .unwrap(),
    );
    assert!(
        failed(
            cli(&project).args(["build", "--locked"]).output().unwrap(),
            1
        )
        .contains("lock")
    );
    warn(cli(&project).arg("build").output().unwrap());
    warn(
        cli(&project)
            .args(["check", "guard.wasm"])
            .output()
            .unwrap(),
    );
    warn(cli(&project).args(["build", "--locked"]).output().unwrap());
    let lib = project.join("src/lib.rs");
    fs::write(
        &lib,
        fs::read_to_string(&lib).unwrap().replace("0.1.0", "1.2-x"),
    )
    .unwrap();
    assert!(failed(cli(&project).arg("build").output().unwrap(), 1).contains("x.y.z"));
}
