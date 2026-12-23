use std::collections::{BTreeMap, BTreeSet};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Serialize;
use serde_json::{Value, json};

use super::{
    case::Ignore,
    wire::{Message, header_values},
};

pub type Fields = BTreeMap<String, Value>;

pub const NOISE: &str = "Date, Via and Server values, X-Kong-*-Latency, request IDs, connection framing, ephemeral ports";

#[derive(Serialize, Default)]
pub struct Report {
    pub name: String,
    pub differences: Vec<String>,
    pub ignored: Vec<Ignore>,
}

pub fn cut(s: &str) -> String {
    s.chars().take(200).collect()
}

fn bytes(raw: &[u8], id: Option<&str>) -> Value {
    match std::str::from_utf8(raw) {
        Ok(text) => Value::String(match id {
            Some(id) => text.replace(id, "<request-id>"),
            None => text.to_owned(),
        }),
        Err(_) => json!({"base64":STANDARD.encode(raw)}),
    }
}

fn message(fields: &mut Fields, prefix: &str, msg: &Message, id: Option<&str>, ports: (u16, u16)) {
    let mut add = |key: &str, value| {
        fields.insert(format!("{prefix}.{key}"), value);
    };
    if msg.status != 0 {
        add("status", json!(msg.status));
    } else {
        add("method", json!(msg.method));
        add("target", bytes(msg.target.as_bytes(), id));
    }
    let body = bytes(&msg.body, id);
    let parsed = body
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    // Distinguish JSON strings from unquoted bytes and binary payloads.
    add(
        "body",
        match parsed {
            Some(value) => json!({"json":value}),
            None => json!({"bytes":body}),
        },
    );
    for (kind, headers) in [("headers", &msg.headers), ("trailers", &msg.trailers)] {
        let mut grouped: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for (name, raw) in headers {
            let key = name.to_ascii_lowercase();
            let value = match key.as_str() {
                "content-length" | "connection" | "transfer-encoding" | "keep-alive"
                | "trailer" => continue,
                "date" | "via" | "server" => json!("<value>"),
                k if k.starts_with("x-kong-") && k.ends_with("-latency") => json!("<latency>"),
                "x-forwarded-port" if raw == ports.0.to_string().as_bytes() => json!("<port>"),
                "host" if raw == format!("127.0.0.1:{}", ports.1).as_bytes() => {
                    json!("127.0.0.1:<port>")
                }
                _ => bytes(raw, id),
            };
            grouped.entry(key).or_default().push(value);
        }
        for (key, values) in grouped {
            add(&format!("{kind}.{key}"), Value::Array(values));
        }
    }
}

pub fn normalized(
    response: &Message,
    calls: &[(String, Vec<Message>)],
    ports: (u16, u16),
) -> Fields {
    // One substitution across the whole exchange preserves equality constraints.
    let id = std::iter::once(response)
        .chain(calls.iter().flat_map(|(_, v)| v))
        .flat_map(|m| header_values(&m.headers, "x-kong-request-id"))
        .filter_map(|v| std::str::from_utf8(v).ok())
        .find(|s| !s.is_empty());
    let mut fields = Fields::new();
    message(&mut fields, "response", response, id, ports);
    for (name, requests) in calls {
        fields.insert(format!("{name}.count"), json!(requests.len()));
        for (i, req) in requests.iter().enumerate() {
            message(&mut fields, &format!("{name}[{}]", i + 1), req, id, ports);
        }
    }
    fields
}

impl Report {
    pub fn compare(&mut self, step: usize, lua: &Fields, rust: &Fields, ignore: &[Ignore]) {
        for key in lua.keys().chain(rust.keys()).collect::<BTreeSet<_>>() {
            if lua.get(key) == rust.get(key) {
                continue;
            }
            if let Some(item) = ignore.iter().find(|item| item.field == *key) {
                if !self.ignored.iter().any(|entry| entry.field == *key) {
                    self.ignored.push(item.clone());
                }
                continue;
            }
            let show = |fields: &Fields| {
                fields
                    .get(key)
                    .map(|v| cut(&v.to_string()))
                    .unwrap_or_else(|| "<missing>".into())
            };
            self.differences.push(format!(
                "request {step} {key} Lua={} Rust={}",
                show(lua),
                show(rust)
            ));
        }
    }
}
