#![cfg(unix)]
use std::{env, fs, os::unix::fs::PermissionsExt, process::Command};

fn compare(mode: &str, extra: &str, json: bool) -> (bool, String) {
    // Port reservations must be handed off to a separate process. Avoid
    // racing another mock launch in the same ephemeral port range.
    static LAUNCH: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LAUNCH.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    for file in ["docker", "gateway"] {
        let bin = path.join(file);
        fs::write(&bin, include_str!("gateway.py")).unwrap();
        fs::set_permissions(bin, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::create_dir_all(path.join("lua/kong/plugins/test")).unwrap();
    for file in ["handler", "schema"] {
        fs::write(path.join(format!("lua/kong/plugins/test/{file}.lua")), "").unwrap();
    }
    fs::write(path.join("schema.json"), r#"{"name":"test"}"#).unwrap();
    fs::write(path.join("test.wasm"), "stub").unwrap();
    fs::create_dir(path.join("compare")).unwrap();
    let url = if mode == "outbound" {
        r#", url: "${stubs.identity}""#
    } else {
        ""
    };
    let case = format!(
        "name: stub\nconfig: {{mode: {mode}{url}}}\nrequests: [{{method: GET, path: /p?x=%2F}}]\n{extra}"
    );
    fs::write(path.join("compare/test.yaml"), case).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_kyorux-plugin"));
    command
        .current_dir(path)
        .env(
            "PATH",
            format!("{}:{}", path.display(), env::var("PATH").unwrap()),
        )
        .arg("compare");
    if mode != "images" {
        command.args(["--gateway-bin", "./gateway"]);
    }
    if json {
        command.arg("--json");
    }
    let output = command.output().unwrap();
    let report = String::from_utf8(output.stdout).unwrap();
    assert!(matches!(output.status.code(), Some(0 | 1)), "{report}");
    assert!(
        path.join("removed").exists(),
        "{report} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    if mode == "images" {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("Pulling ghcr.io/kyoruxhq/kyorux-gateway:2.0.0-beta.3"),
            "{stderr}"
        );
        assert_eq!(
            fs::read_to_string(path.join("pulled")).unwrap(),
            "ghcr.io/kyoruxhq/kyorux-gateway:2.0.0-beta.3"
        );
        assert_eq!(fs::read_to_string(path.join("removed")).unwrap(), "aa");
    }
    (output.status.success(), report)
}

#[test]
fn equal_results_pass() {
    let (ok, out) = compare("equal", "", true);
    assert!(ok, "{out}");
    let report: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(report["passed"], 1);
    assert!(report["limits"].as_str().unwrap().contains("security"));
}
#[test]
fn status_difference_is_shown_with_both_values() {
    let (ok, out) = compare("status", "", false);
    assert!(!ok && out.contains("Lua=401 Rust=403"), "{out}");
}
#[test]
fn missing_upstream_call_is_shown() {
    let (ok, out) = compare("missing", "", false);
    assert!(!ok && out.contains("upstream.count Lua=1 Rust=0"), "{out}");
}
#[test]
fn repeated_header_difference_is_shown() {
    let (ok, out) = compare("repeat", "", false);
    assert!(
        !ok && out.contains("response.headers.x-many") && out.contains("second"),
        "{out}"
    );
    let (ok, out) = compare(
        "repeat",
        "ignore: [{field: response.headers.x-many, reason: experimental}]",
        false,
    );
    assert!(ok && out.contains("experimental"), "{out}");
}
#[test]
fn plugin_that_did_not_run_fails() {
    let (ok, out) = compare("skipped", "", false);
    assert!(!ok && out.contains("execution"), "{out}");
}
#[test]
fn invalid_config_is_compared() {
    let probe = "probe_config: {mode: equal}";
    let (ok, out) = compare("invalid", probe, false);
    assert!(ok, "{out}");
    let (ok, out) = compare("different", probe, false);
    assert!(
        !ok && out.contains("config.mode") && out.contains("config.other"),
        "{out}"
    );
}

#[test]
fn configuration_rejection_without_a_probe_fails() {
    let (ok, out) = compare("invalid", "", false);
    assert!(!ok && out.contains("probe_config"), "{out}");
}

#[test]
fn outbound_call_difference_is_shown() {
    let (ok, out) = compare(
        "outbound",
        "stubs: [{name: identity, port: 0, responses: [{status: 200}]}]",
        false,
    );
    assert!(
        !ok && out.contains("stubs.identity[1].target")
            && out.contains("/verify")
            && out.contains("/wrong"),
        "{out}"
    );
}

#[test]
fn default_images_pull_only_the_missing_gateway_and_clean_up_both() {
    let (ok, out) = compare("images", "", true);
    assert!(ok, "{out}");
}
