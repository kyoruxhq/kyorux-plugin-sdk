//! Contract checks usable without a WebAssembly runtime.
use serde_json::Value;
use std::collections::HashSet;

#[cfg(feature = "component")]
pub mod component;
#[cfg(feature = "component")]
pub mod rules;
#[cfg(feature = "validation")]
pub mod validation;

pub const CONTRACT: &str = "0.1.0";
pub const FILE_LIMIT: u64 = 32 * 1024 * 1024;
pub const BUNDLED: &str = include_str!("../bundled_plugins.txt");

pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

pub fn check_header(bytes: &[u8]) -> Result<(), LoadError> {
    match bytes.get(..8) {
        Some(b"\0asm\x01\0\0\0") => {
            return Err(LoadError::new(
                "expected a WebAssembly component, found a core module",
            ));
        }
        Some(b"\0asm\x0d\0\x01\0") => {}
        _ => return Err(LoadError::new("invalid WebAssembly component header")),
    }
    Ok(())
}

/// A file-independent diagnostic for the caller to associate with its path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadError(String);

impl std::fmt::Display for LoadError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for LoadError {}

impl LoadError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

pub fn validate_schema(name: &str, json: &str) -> Result<Value, LoadError> {
    let schema: Value = serde_json::from_str(json)
        .map_err(|error| LoadError::new(format!("invalid plugin schema JSON: {error}")))?;
    match schema["name"].as_str() {
        Some(schema_name) if schema_name == name => {}
        Some(schema_name) => {
            return Err(LoadError::new(format!(
                "schema name {schema_name:?} does not match plugin name {name:?}"
            )));
        }
        None => return Err(LoadError::new("plugin schema requires a string name")),
    }
    let fields = schema_fields(&schema, "schema")?;
    let mut config_found = false;
    for (field, spec) in fields {
        if field == "config" {
            if spec["type"] != "record" {
                return Err(LoadError::new("schema.config must be a record"));
            }
            config_found = true;
        }
        validate_field(spec, &format!("schema.{field}"))?;
    }
    if !config_found {
        return Err(LoadError::new("plugin schema requires a config record"));
    }
    Ok(schema)
}

pub fn schema_fields<'a>(
    record: &'a Value,
    path: &str,
) -> Result<Vec<(&'a str, &'a Value)>, LoadError> {
    let entries = record["fields"]
        .as_array()
        .ok_or_else(|| LoadError::new(format!("{path}.fields must be an array")))?;
    let mut names = HashSet::new();
    entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let (name, spec) = entry
                .as_object()
                .filter(|entry| entry.len() == 1)
                .and_then(|entry| entry.iter().next())
                .ok_or_else(|| {
                    LoadError::new(format!("{path}.fields[{index}] must define one field"))
                })?;
            if name.is_empty() || !names.insert(name) {
                return Err(LoadError::new(format!(
                    "{path}.fields[{index}] has an empty or duplicate field name {name:?}"
                )));
            }
            Ok((name.as_str(), spec))
        })
        .collect()
}

fn validate_field(spec: &Value, path: &str) -> Result<(), LoadError> {
    match spec["type"].as_str() {
        Some("record") => {
            for (name, field) in schema_fields(spec, path)? {
                validate_field(field, &format!("{path}.{name}"))?;
            }
        }
        Some("array" | "set") => validate_field(&spec["elements"], &format!("{path}.elements"))?,
        Some("map") => {
            validate_field(&spec["keys"], &format!("{path}.keys"))?;
            validate_field(&spec["values"], &format!("{path}.values"))?;
        }
        Some("string" | "integer" | "number" | "boolean" | "foreign" | "any") => {}
        Some(kind) => {
            return Err(LoadError::new(format!(
                "{path} has unsupported type {kind:?}"
            )));
        }
        None => return Err(LoadError::new(format!("{path} requires a string type"))),
    }
    Ok(())
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Access,
    HeaderFilter,
    BodyFilter,
    Log,
}

impl Phase {
    pub fn name(self) -> &'static str {
        match self {
            Self::Access => "access",
            Self::HeaderFilter => "header-filter",
            Self::BodyFilter => "body-filter",
            Self::Log => "log",
        }
    }
}
