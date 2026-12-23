use std::{fs, path::Path};

use crate::Result;

mod config;

pub fn available(name: &str) -> Result<()> {
    if kyorux_plugin_check::BUNDLED.lines().any(|n| n == name) {
        return Err(
            format!("choose another name because {name} is bundled with the gateway").into(),
        );
    }
    Ok(())
}

pub fn create(name: &str, from_schema: Option<&Path>, sdk_path: Option<&Path>) -> Result<()> {
    if !kyorux_plugin_check::valid_name(name) {
        return Err("use a plugin name with only lowercase letters, digits and hyphens".into());
    }
    available(name)?;
    let project = Path::new(name);
    let sdk = if let Some(path) = sdk_path {
        let dir = if path.join("kyorux-plugin").is_dir() {
            path.join("kyorux-plugin")
        } else {
            path.to_owned()
        };
        if !dir.join("Cargo.toml").is_file() {
            return Err(format!(
                "{} must point to an SDK checkout or its kyorux-plugin directory",
                path.display()
            )
            .into());
        }
        let dir = fs::canonicalize(dir)?;
        format!(
            "path = {}",
            serde_json::to_string(dir.to_str().ok_or("the SDK path must be UTF-8")?)?
        )
    } else {
        format!(
            "git = \"https://github.com/kyoruxhq/kyorux-plugin-sdk\", tag = \"v{}\"",
            env!("CARGO_PKG_VERSION")
        )
    };
    let schema = if let Some(path) = from_schema {
        let schema = fs::read_to_string(path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        // The Admin API leaves out the name, because it is in the URL.
        match serde_json::from_str::<serde_json::Value>(&schema) {
            Ok(serde_json::Value::Object(mut fields)) if !fields.contains_key("name") => {
                fields.insert("name".into(), name.into());
                serde_json::to_string_pretty(&fields)? + "\n"
            }
            _ => schema,
        }
    } else {
        include_str!("../../template/schema.json").replace("{{name}}", name)
    };
    let parsed = kyorux_plugin_check::validate_schema(name, &schema)?;
    crate::check::warn_schema(&parsed);
    let config = config::generate(&parsed)?;
    let (param, header, guard, yaml, instructions) = if from_schema.is_some() {
        (
            "_config",
            "\"x-api-key\".into()",
            "Guard { header: \"x-example\".into() }",
            "{}",
            "The exported schema supplies Config. Port the Lua logic in new and access.\nThe sample still checks x-api-key. Fill required fields in kong.yml before use.",
        )
    } else {
        (
            "config",
            "config.header",
            r##"Guard::new(serde_json::from_str(r#"{"header":"x-example"}"#).unwrap()).unwrap()"##,
            r#"{ header: "x-api-key" }"#,
            "Change config.header in kong.yml to require a different header.",
        )
    };
    let files = [
        (
            "compare/example.yaml",
            include_str!("../../template/example.yaml")
                .replace("{{name}}", name)
                .replace("{{config}}", yaml),
        ),
        (
            "compare/case.schema.json",
            include_str!("../../template/case.schema.json").into(),
        ),
        (
            "Cargo.toml",
            include_str!("../../template/Cargo.toml.in")
                .replace("{{name}}", name)
                .replace("{{sdk}}", &sdk),
        ),
        (
            "README.md",
            include_str!("../../template/README.md")
                .replace("{{name}}", name)
                .replace("{{instructions}}", instructions),
        ),
        (
            "kong.yml",
            include_str!("../../template/kong.yml")
                .replace("{{name}}", name)
                .replace("{{config}}", yaml),
        ),
        (
            ".gitignore",
            include_str!("../../template/gitignore").into(),
        ),
        ("schema.json", schema),
        ("src/config.rs", config),
        (
            "src/lib.rs",
            include_str!("../../template/src/lib.rs.in")
                .replace("{{name}}", name)
                .replace("{{config}}", param)
                .replace("{{header}}", header)
                .replace("{{test_guard}}", guard),
        ),
    ];
    fs::create_dir(project).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            format!("choose another directory because {name} already exists")
        } else {
            format!("cannot create {name}: {error}")
        }
    })?;
    fs::create_dir(project.join("src"))?;
    fs::create_dir(project.join("compare"))?;
    for (file, contents) in files {
        fs::write(project.join(file), contents)?;
    }
    println!("Created {name}. Run cd {name} and then cargo test");
    Ok(())
}
