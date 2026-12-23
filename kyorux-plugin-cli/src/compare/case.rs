use std::collections::BTreeSet;

use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub type Config = Map<String, Value>;
pub type Headers = Vec<(String, String)>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub name: String,
    pub config: Config,
    pub probe_config: Option<Config>,
    #[serde(default)]
    pub consumers: Vec<Config>,
    #[serde(default)]
    pub plugins: Vec<Config>,
    #[serde(default)]
    pub upstream: Response,
    pub requests: Vec<Request>,
    #[serde(default)]
    pub stubs: Vec<Stub>,
    #[serde(default)]
    pub ignore: Vec<Ignore>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Ignore {
    pub field: String,
    pub reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stub {
    pub name: String,
    pub port: u16,
    pub responses: Vec<Response>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
pub struct Response {
    pub status: Option<u16>,
    #[serde(default)]
    pub headers: Headers,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub disconnect: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub method: String,
    pub path: String,
    #[serde(default)]
    pub headers: Headers,
    pub body: Option<String>,
    pub body_base64: Option<String>,
    #[serde(default)]
    pub wait_ms: u64,
}

impl Request {
    pub fn bytes(&self) -> Result<Vec<u8>> {
        if let Some(data) = &self.body_base64 {
            ensure!(self.body.is_none(), "choose body or body_base64");
            return STANDARD.decode(data).context("invalid body_base64");
        }
        Ok(self.body.as_deref().unwrap_or_default().as_bytes().to_vec())
    }
}

fn headers(items: &Headers) -> Result<()> {
    for (name, value) in items {
        let header = name
            .parse::<http::HeaderName>()
            .with_context(|| format!("invalid header {name}"))?;
        http::HeaderValue::from_str(value).with_context(|| format!("invalid value for {name}"))?;
        ensure!(
            !matches!(
                header.as_str(),
                "content-length" | "transfer-encoding" | "connection" | "expect"
            ),
            "{name} is managed by the comparator"
        );
    }
    Ok(())
}

pub fn parse(input: &str) -> Result<Case> {
    let case: Case = serde_norway::from_str(input)?;
    ensure!(
        !case.name.trim().is_empty() && !case.name.contains(char::is_control),
        "invalid case name"
    );
    ensure!(!case.requests.is_empty(), "requests must not be empty");
    for req in &case.requests {
        req.method
            .parse::<http::Method>()
            .context("invalid method")?;
        ensure!(
            req.path.starts_with('/') && req.path.bytes().all(|b| b.is_ascii_graphic()),
            "invalid path {}",
            req.path
        );
        headers(&req.headers)?;
        req.bytes()?;
    }
    let mut names = BTreeSet::new();
    for stub in &case.stubs {
        ensure!(
            kyorux_plugin_check::valid_name(&stub.name) && names.insert(stub.name.as_str()),
            "invalid or duplicate stub name {}",
            stub.name
        );
        ensure!(
            !stub.responses.is_empty(),
            "empty responses for {}",
            stub.name
        );
    }
    let entities = serde_json::to_string(&(
        &case.config,
        &case.probe_config,
        &case.consumers,
        &case.plugins,
    ))?;
    for reference in entities.split("${stubs.").skip(1) {
        let (name, _) = reference
            .split_once('}')
            .context("unterminated stub reference")?;
        ensure!(names.contains(name), "undeclared stub {name}");
    }
    for response in
        std::iter::once(&case.upstream).chain(case.stubs.iter().flat_map(|s| &s.responses))
    {
        headers(&response.headers)?;
        ensure!(
            (200..600).contains(&response.status.unwrap_or(200)),
            "invalid response status"
        );
        ensure!(
            !response.disconnect
                || (response.status.is_none()
                    && response.headers.is_empty()
                    && response.body.is_empty()),
            "disconnect cannot include status, headers or body"
        );
    }
    for entry in &case.ignore {
        ensure!(
            !entry.field.is_empty() && !entry.reason.trim().is_empty(),
            "ignore requires field and reason"
        );
    }
    Ok(case)
}
