//! Runtime-independent checks shared with native plugin tests.
use crate::{LoadError, Phase};
use http::{HeaderName, HeaderValue, Method, StatusCode, uri::PathAndQuery};

pub const MAX_CHANGES: usize = 64;
pub const MAX_CHANGE_STRINGS: usize = 64 * 1024;
pub const MAX_BODY_BYTES: usize = 1024 * 1024;

pub fn validate_phase(phase: Phase, response: bool, name: &str) -> Result<(), LoadError> {
    if phase == Phase::Access || (phase == Phase::HeaderFilter && response) {
        return Ok(());
    }
    Err(LoadError::new(format!(
        "{name} is disallowed in {}",
        phase.name()
    )))
}

pub fn count(n: usize) -> Result<(), LoadError> {
    if n > MAX_CHANGES {
        return Err(LoadError::new("batch exceeds 64 changes"));
    }
    Ok(())
}

#[derive(Default)]
pub struct Size {
    pub strings: usize,
    pub bodies: usize,
}

impl Size {
    pub fn add(&mut self, other: &Self) -> Result<(), LoadError> {
        self.strings += other.strings;
        self.bodies += other.bodies;
        if self.strings > MAX_CHANGE_STRINGS {
            return Err(LoadError::new("changes exceed 64 KiB of strings"));
        }
        if self.bodies > MAX_BODY_BYTES {
            return Err(LoadError::new("changes exceed 1 MiB of body bytes"));
        }
        Ok(())
    }
}

pub fn status(code: u16) -> Result<StatusCode, LoadError> {
    if !(200..=599).contains(&code) {
        return Err(LoadError::new(format!("invalid response-status {code}")));
    }
    Ok(StatusCode::from_u16(code).expect("final HTTP status"))
}

pub fn writable_header(name: &str) -> Result<HeaderName, LoadError> {
    let name = HeaderName::from_bytes(name.as_bytes())
        .map_err(|_| LoadError::new(format!("invalid header name {name:?}")))?;
    let normalized = name.as_str();
    let replaced;
    let normalized = if normalized.contains('_') {
        replaced = normalized.replace('_', "-");
        &replaced
    } else {
        normalized
    };
    if matches!(
        normalized,
        "proxy"
            | "connection"
            | "keep-alive"
            | "proxy-connection"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
            | "content-length"
            | "expect"
            | "host"
            | "http2-settings"
            | "proxy-authenticate"
            | "proxy-authorization"
    ) {
        return Err(LoadError::new(format!("gateway-managed header {name:?}")));
    }
    Ok(name)
}

pub fn header_value(name: &HeaderName, value: Vec<u8>) -> Result<HeaderValue, LoadError> {
    HeaderValue::from_maybe_shared(value)
        .map_err(|_| LoadError::new(format!("invalid value for header {name:?}")))
}

pub fn method(value: String) -> Result<Method, LoadError> {
    let method = Method::from_bytes(value.as_bytes())
        .ok()
        .filter(|method| *method != Method::CONNECT)
        .ok_or_else(|| LoadError::new("invalid upstream-method"))?;
    Ok(method)
}
pub fn path(value: String) -> Result<Vec<u8>, LoadError> {
    let invalid = || LoadError::new("invalid upstream-path");
    let path: PathAndQuery = value.parse().map_err(|_| invalid())?;
    if !value.starts_with('/') || path.path() != value {
        return Err(invalid());
    }
    Ok(value.into_bytes())
}
pub fn query(value: String) -> Result<Option<String>, LoadError> {
    let invalid = || LoadError::new("invalid upstream-query");
    let path: PathAndQuery = format!("/?{value}").parse().map_err(|_| invalid())?;
    if path.query() != Some(value.as_str()) {
        return Err(invalid());
    }
    Ok((!value.is_empty()).then_some(value))
}
