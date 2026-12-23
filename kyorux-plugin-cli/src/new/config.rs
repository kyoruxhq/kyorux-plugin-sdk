use std::{collections::HashSet, fmt::Write};

use kyorux_plugin_check::schema_fields;
use serde_json::Value;

use crate::Result;

pub(super) fn generate(schema: &Value) -> Result<String> {
    let (_, config) = schema_fields(schema, "schema")?
        .into_iter()
        .find(|(name, _)| *name == "config")
        .ok_or("schema requires a config record")?;
    let mut generator = Generator {
        source: "use serde::Deserialize;\n".into(),
        next: 0,
    };
    generator.record("Config", config)?;
    Ok(generator.source)
}

struct Generator {
    source: String,
    next: usize,
}

impl Generator {
    fn record(&mut self, ty: &str, spec: &Value) -> Result<()> {
        let mut fields = String::new();
        let mut used = HashSet::new();
        for (name, field) in schema_fields(spec, ty)? {
            if field.get("required").is_some_and(|v| !v.is_boolean()) {
                return Err(format!("{ty}.{name}.required must be a boolean").into());
            }
            let mut id = identifier(name);
            while !used.insert(id.clone()) {
                id.push('_');
            }
            let mut kind = self.field_type(field)?;
            if kind.contains("serde_json::Value") {
                fields.push_str("    // No exact Rust mapping. Check the JSON value before use.\n");
            }
            if name != id {
                writeln!(fields, "    #[serde(rename = {name:?})]")?;
            }
            if let Some(value) = field.get("default").filter(|v| !v.is_null()) {
                let mut value = value.clone();
                normalize_default(field, &mut value, &format!("{ty}.{name}"))?;
                let function = format!("default_{}_{id}", ty.to_ascii_lowercase());
                let literal = match kind.as_str() {
                    "String" => format!("{:?}.into()", value.as_str().unwrap()),
                    "bool" | "i64" => value.to_string(),
                    "f64" => format!("{:?}", value.as_f64().unwrap()),
                    _ => format!(
                        "serde_json::from_str({:?}).expect(\"default from schema.json\")",
                        value.to_string()
                    ),
                };
                writeln!(fields, "    #[serde(default = {function:?})]")?;
                writeln!(
                    self.source,
                    "\nfn {function}() -> {kind} {{\n    {literal}\n}}"
                )?;
            } else if field["required"] != true {
                kind = format!("Option<{kind}>");
            }
            writeln!(fields, "    pub {id}: {kind},")?;
        }
        writeln!(
            self.source,
            "\n#[derive(Deserialize)]\n#[serde(deny_unknown_fields)]\npub struct {ty} {{\n{fields}}}"
        )?;
        Ok(())
    }

    fn field_type(&mut self, spec: &Value) -> Result<String> {
        Ok(match spec["type"].as_str() {
            Some("string") => "String".into(),
            Some("integer") => "i64".into(),
            Some("number") => "f64".into(),
            Some("boolean") => "bool".into(),
            // The gateway removes duplicate set entries in declaration order.
            Some("array" | "set") => format!("Vec<{}>", self.field_type(&spec["elements"])?),
            Some("map") if spec["keys"]["type"] == "string" => {
                format!(
                    "std::collections::BTreeMap<String, {}>",
                    self.field_type(&spec["values"])?
                )
            }
            Some("record") => {
                self.next += 1;
                let ty = format!("Record{}", self.next);
                self.record(&ty, spec)?;
                ty
            }
            _ => "serde_json::Value".into(),
        })
    }
}

// Use a safe Rust identifier and keep the original spelling on the wire.
fn identifier(name: &str) -> String {
    let mut id: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    const KEYWORDS: &str = "as async await break const continue crate dyn else enum extern false \
        fn for if impl in let loop match mod move mut pub ref return self static struct super \
        trait true type unsafe use where while abstract become box do final gen macro override \
        priv try typeof unsized virtual yield";
    if !id.starts_with(|c: char| c.is_ascii_lowercase())
        || KEYWORDS.split_whitespace().any(|keyword| keyword == id)
    {
        id.insert_str(0, "field_");
    }
    id
}

// Check the literal before embedding it in a serde default function. Lua
// exports can represent an empty array as {} and an integer as 1.0.
fn normalize_default(spec: &Value, value: &mut Value, path: &str) -> Result<()> {
    let mismatch = || format!("{path}.default must match type {}", spec["type"]);
    match spec["type"].as_str() {
        Some("string") if value.is_string() => {}
        Some("boolean") if value.is_boolean() => {}
        Some("number") if value.is_number() => {}
        Some("integer") if value.is_i64() => {}
        Some("integer") if value.is_f64() => {
            let number = value.as_f64().unwrap();
            if number.fract() != 0.0 || number < i64::MIN as f64 || number >= -(i64::MIN as f64) {
                return Err(mismatch().into());
            }
            *value = Value::from(number as i64);
        }
        Some("array" | "set") => {
            if value.as_object().is_some_and(|map| map.is_empty()) {
                *value = Value::Array(Vec::new());
            }
            for item in value.as_array_mut().ok_or_else(mismatch)? {
                normalize_default(&spec["elements"], item, path)?;
            }
        }
        Some("map") => {
            for item in value.as_object_mut().ok_or_else(mismatch)?.values_mut() {
                normalize_default(&spec["values"], item, path)?;
            }
        }
        Some("record") => {
            let values = value.as_object_mut().ok_or_else(mismatch)?;
            let fields = schema_fields(spec, path)?;
            if let Some(key) = values
                .keys()
                .find(|k| !fields.iter().any(|(name, _)| name == k))
            {
                return Err(format!("{path}.default contains unknown field {key:?}").into());
            }
            for (name, field) in fields {
                let optional = field["required"] != true && field["default"].is_null();
                match values.get_mut(name) {
                    Some(Value::Null) if optional => {}
                    Some(item) => normalize_default(field, item, &format!("{path}.{name}"))?,
                    None if !optional && field["default"].is_null() => {
                        return Err(format!("{path}.default requires {name:?}").into());
                    }
                    None => {}
                }
            }
        }
        Some("foreign" | "any") => {}
        _ => return Err(mismatch().into()),
    }
    Ok(())
}
