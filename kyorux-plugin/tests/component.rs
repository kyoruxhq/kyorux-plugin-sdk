use std::{fs, path::PathBuf, process::Command};
use wit_component::{ComponentEncoder, DecodedWasm, decode};

fn build_component(args: &[&str], filename: &str) -> Vec<String> {
    let output = Command::new(env!("CARGO"))
        .args([
            "build",
            "--locked",
            "--release",
            "--target",
            "wasm32-unknown-unknown",
            "--message-format=json-render-diagnostics",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    // Ask Cargo for the artifact path so custom target directories work.
    let module = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find_map(|msg| {
            let path = PathBuf::from(msg["filenames"][0].as_str()?);
            path.ends_with(filename).then_some(path)
        })
        .expect("guest cdylib");
    let component = ComponentEncoder::default()
        .module(&fs::read(&module).unwrap())
        .unwrap()
        .validate(true)
        .encode()
        .unwrap();
    let DecodedWasm::Component(resolve, id) = decode(&component).unwrap() else {
        panic!("expected a component");
    };
    let world = &resolve.worlds[id];
    let mut exports: Vec<_> = world
        .exports
        .keys()
        .map(|key| resolve.name_world_key(key))
        .collect();
    exports.sort();
    for key in world.imports.keys() {
        let name = resolve.name_world_key(key);
        assert!(!name.starts_with("wasi:"), "unexpected WASI import {name}");
    }
    fs::write(module.with_extension("component.wasm"), component).unwrap();
    exports
}

#[test]
fn exports_only_written_phases() {
    assert_eq!(
        build_component(&["-p", "header-auth"], "header_auth.wasm"),
        ["access", "access-outcome", "configure", "describe"]
    );
}

#[test]
fn filters_and_log_do_not_require_access() {
    assert_eq!(
        build_component(&["--example", "filters"], "filters.wasm"),
        [
            "body-filter",
            "configure",
            "describe",
            "header-filter",
            "log"
        ]
    );
}
