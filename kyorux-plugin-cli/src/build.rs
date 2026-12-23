use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::Value;
use wit_component::ComponentEncoder;

use crate::{Result, check};

const TARGET: &str = "wasm32-unknown-unknown";

fn prerequisites() -> Result<()> {
    if !Command::new("cargo")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return Err("Cargo is missing. Run rustup component add cargo".into());
    }
    // rustc also works for toolchains installed without rustup.
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let installed = Command::new(rustc)
        .args(["--print", "target-libdir", "--target", TARGET])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|dir| fs::read_dir(dir.trim()).ok())
        .is_some_and(|files| {
            files
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().starts_with("libstd-"))
        });
    if !installed {
        return Err(format!("Missing {TARGET}. Run rustup target add {TARGET}").into());
    }
    Ok(())
}

pub fn build(locked: bool) -> Result<()> {
    prerequisites()?;
    if !Path::new("Cargo.toml").is_file() {
        return Err("run kyorux-plugin build in the plugin directory containing Cargo.toml".into());
    }
    let output = Command::new("cargo")
        .args([
            "build",
            "--lib",
            "--release",
            "--target",
            TARGET,
            "--message-format=json-render-diagnostics",
        ])
        .args(locked.then_some("--locked"))
        .env("CARGO_TERM_COLOR", "never")
        .env("CARGO_PROFILE_RELEASE_OPT_LEVEL", "3")
        .env("CARGO_PROFILE_RELEASE_LTO", "fat")
        .env("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "1")
        .env("CARGO_PROFILE_RELEASE_PANIC", "abort")
        .env("CARGO_PROFILE_RELEASE_STRIP", "symbols")
        .output()?;
    if !output.status.success() {
        std::io::stderr().write_all(&output.stderr)?;
        return Err(
            "Cargo build failed. Fix the errors above and run kyorux-plugin build again".into(),
        );
    }
    // Ask Cargo for the artifact, respecting workspace and target directory overrides.
    let manifest = fs::canonicalize("Cargo.toml")?;
    let module = String::from_utf8(output.stdout)?
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|m| {
            m["reason"] == "compiler-artifact"
                && m["manifest_path"]
                    .as_str()
                    .and_then(|path| fs::canonicalize(path).ok())
                    .as_ref()
                    == Some(&manifest)
        })
        .find_map(|m| {
            m["filenames"]
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .find(|path| path.ends_with(".wasm"))
                .map(PathBuf::from)
        })
        .ok_or("no plugin built. Set crate-type = [\"cdylib\"] under [lib] in Cargo.toml")?;
    let bytes = ComponentEncoder::default()
        .module(&fs::read(module)?)
        .and_then(|encoder| encoder.validate(true).encode())
        .map_err(|error| format!("cannot make a component: {error:#}"))?;
    let name = check::inspect(&bytes, false)?;
    let path = format!("{name}.wasm");
    let mut temp = tempfile::Builder::new();
    // Use normal file permissions subject to umask so a mounted directory
    // can be read by a gateway running under a different user.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temp.permissions(fs::Permissions::from_mode(0o644));
    }
    let mut file = temp.tempfile_in(".")?;
    file.write_all(&bytes)?;
    file.persist(&path)
        .map_err(|error| format!("cannot write {path}: {}", error.error))?;
    println!("Built {path}");
    Ok(())
}
