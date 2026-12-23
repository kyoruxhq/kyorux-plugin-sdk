mod host;

use kyorux_plugin_check::{
    FILE_LIMIT, LoadError, check_header,
    component::{self, DeclaredRead, Limits, bindings},
};
use serde_json::json;
use std::{fs::File, io::Read, path::Path};
use wasmtime::component::{HasSelf, Linker};

use crate::Result;
use host::Inspector;

// The first release scheduled to ship this contract. Do not promise
// compatibility with future beta releases.
const GATEWAYS: &[&str] = &["2.0.0-beta.3"];

pub fn file(path: &Path, json: bool) -> Result<()> {
    inspect(&read(path)?, json)?;
    Ok(())
}

pub fn component_name(path: &Path) -> Result<String> {
    inspect_with_output(&read(path)?, None)
}

fn read(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(FILE_LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    Ok(bytes)
}

pub fn inspect(bytes: &[u8], json: bool) -> Result<String> {
    inspect_with_output(bytes, Some(json))
}

fn inspect_with_output(bytes: &[u8], output: Option<bool>) -> Result<String> {
    if bytes.len() as u64 > FILE_LIMIT {
        return Err("file exceeds 32 MiB".into());
    }
    if output == Some(false) {
        println!("ok  size  {} bytes", bytes.len());
    }
    check_header(bytes)?;
    let limits = Limits::default();
    let engine = component::engine()?;
    let component = component::compile(&engine, bytes)?;
    let mut linker = Linker::new(&engine);
    bindings::Plugin::add_to_linker::<_, HasSelf<Inspector>>(&mut linker, |state| state)
        .map_err(|e| LoadError::wasmtime("could not define contract imports", e))?;
    let pre = linker
        .instantiate_pre(&component)
        .map_err(|e| LoadError::wasmtime("invalid component import", e))?;
    let ty = component.component_type();
    let imports: Vec<_> = ty.imports(&engine).map(|(name, _)| name).collect();
    if output == Some(false) {
        println!("ok  imports  {}", list(imports.join(", ")));
    }
    let store = component::limited_store(&engine, &limits, Inspector, |state| &mut state.0);
    let description = component::describe(&pre, store, &limits)?;
    let info = description.info;
    crate::new::available(&info.name)?;
    let Some(json) = output else {
        return Ok(info.name);
    };
    let warnings = warn_schema(&description.schema);
    let phases = description.phases;
    let phases: Vec<_> = [
        (phases.access, "access"),
        (phases.header_filter, "header-filter"),
        (phases.body_filter, "body-filter"),
        (phases.log, "log"),
    ]
    .into_iter()
    .filter_map(|(present, name)| present.then_some(name))
    .collect();
    let reads: Vec<_> = description
        .reads
        .iter()
        .map(|read| match read {
            DeclaredRead::Header(name) => format!("header({name})"),
            DeclaredRead::Field(field) => format!("{field:?}"),
        })
        .collect();
    let outbound = description.outbound_http;
    if json {
        println!(
            "{}",
            json!({
                "ok": true,
                "name": info.name,
                "version": info.version,
                "contract": info.contract,
                "size": bytes.len(),
                "schema": "ok",
                "warnings": warnings,
                "phases": phases,
                "declared_reads": reads,
                "imports": imports,
                "outbound_http": outbound,
                "gateway_versions": GATEWAYS
            })
        );
    } else {
        println!("ok  contract  {}", info.contract);
        println!("ok  gateway versions  {}", GATEWAYS.join(", "));
        println!("ok  name  {} {}", info.name, info.version.escape_debug());
        println!("ok  schema");
        println!("ok  phases  {}", list(phases.join(", ")));
        println!("ok  declared reads  {}", list(reads.join(", ")));
        println!("ok  outbound HTTP  {}", if outbound { "yes" } else { "no" });
    }
    Ok(info.name)
}

fn list(value: String) -> String {
    if value.is_empty() {
        "none".into()
    } else {
        value
    }
}

/// Only walk descriptors. A key inside a default value is data.
pub fn warn_schema(schema: &serde_json::Value) -> Vec<String> {
    fn visit(spec: &serde_json::Value, path: &str, warnings: &mut Vec<String>) {
        let Some(fields) = spec.as_object() else {
            return;
        };
        for (key, value) in fields {
            match key.as_str() {
                "fields" => {
                    for (field, child) in
                        kyorux_plugin_check::schema_fields(spec, path).unwrap_or_default()
                    {
                        visit(child, &format!("{path}.{field}"), warnings);
                    }
                }
                "keys" | "values" | "elements" => visit(value, &format!("{path}.{key}"), warnings),
                "name" | "description" | "type" | "reference" | "encrypted" | "referenceable"
                | "default" | "required" | "uuid" | "eq" | "between" | "one_of" | "gt"
                | "len_eq" | "len_min" | "len_max" | "starts_with" => (),
                _ => warnings.push(format!(
                    "gateway does not enforce {path}.{key}. Check it in the plugin."
                )),
            }
        }
    }
    let mut warnings = Vec::new();
    visit(schema, "schema", &mut warnings);
    for warning in &warnings {
        eprintln!("warning: {}", warning.escape_debug());
    }
    warnings
}
