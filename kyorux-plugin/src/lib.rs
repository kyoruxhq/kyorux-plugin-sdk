//! Rust guest API for versioned WebAssembly plugins.
mod context;

#[doc(hidden)]
#[allow(unsafe_code)]
pub mod bindings {
    wit_bindgen::generate!({
        path: "../wit",
        world: "context",
        generate_unused_types: true,
        additional_derives: [PartialEq, Eq],
    });
}

pub use bindings::kyorux::plugin::types::{
    Action, Change, ConfigError, Flow, HeaderChange, LogInfo, Plan, Read, Response, Target,
};
pub use bindings::kyorux::plugin::{
    consumers::{Consumer, ConsumerKey},
    http::{HttpError, Request as HttpRequest, Response as HttpResponse},
};
pub use context::{Counter, Ctx, Http, Request, ResponseView, TestCtx, Upstream};
pub use kyorux_plugin_macros::plugin;
use serde::de::DeserializeOwned;

pub mod prelude {
    pub use crate::{
        Action, Change, ConfigError, Consumer, ConsumerKey, Ctx, Error, Flow, HeaderChange,
        HttpError, HttpRequest, HttpResponse, LogInfo, Phase, Plan, Plugin, Read, Response, Result,
        Target, constant_time_eq, log, plugin,
    };
    pub use serde::Deserialize;
}

pub mod log;
pub use kyorux_plugin_check::Phase;

/// A diagnostic returned by a plugin phase. Keep credentials out of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(String);
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}
impl From<String> for Error {
    fn from(value: String) -> Self {
        Self(value)
    }
}
impl From<&str> for Error {
    fn from(value: &str) -> Self {
        Self(value.into())
    }
}
impl From<std::str::Utf8Error> for Error {
    fn from(value: std::str::Utf8Error) -> Self {
        Self(value.to_string())
    }
}
impl From<HttpError> for Error {
    fn from(value: HttpError) -> Self {
        Self(value.name().into())
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Compare secret bytes without short-circuiting on a mismatch.
/// Execution time can depend on the input lengths.
// Inlining it into a loop over keys saves a quarter of the guest instructions.
#[inline]
pub fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    use std::hint::black_box;
    use subtle::ConstantTimeEq;

    if left.len() != right.len() {
        return false;
    }
    // Words take fewer steps than bytes, which matters in a guest that checks
    // a list of keys on every request. Hide each step from the optimizer, so
    // that it cannot stop at the first difference.
    let (left, left_tail) = left.as_chunks::<8>();
    let (right, right_tail) = right.as_chunks::<8>();
    let words = left.iter().zip(right).fold(0, |diff, (a, b)| {
        black_box(diff | (u64::from_le_bytes(*a) ^ u64::from_le_bytes(*b)))
    });
    let diff = left_tail
        .iter()
        .zip(right_tail)
        .fold(words, |diff, (a, b)| black_box(diff | u64::from(a ^ b)));
    diff.ct_eq(&0).into()
}

impl Change {
    pub fn header(target: Target, name: &str, action: Action) -> Self {
        Self::Header(HeaderChange {
            target,
            name: name.into(),
            action,
        })
    }
}

impl Flow {
    /// Return a local response. The host drops upstream changes, keeps
    /// response header changes and uses the status supplied here.
    pub fn exit(status: u16, message: &str) -> Self {
        Self::Exit(Response {
            status,
            headers: vec![(
                "content-type".into(),
                "application/json; charset=utf-8".into(),
            )],
            body: serde_json::json!({ "message": message })
                .to_string()
                .into_bytes(),
        })
    }

    /// Recorded changes follow the same rules as [`Flow::exit`].
    pub fn respond(response: Response) -> Self {
        Self::Exit(response)
    }
}

#[allow(
    clippy::derivable_impls,
    reason = "wit-bindgen derives apply to every type, including enums"
)]
impl Default for Plan {
    fn default() -> Self {
        Self {
            reads: Vec::new(),
            rules: Vec::new(),
        }
    }
}

/// One configured instance can serve many requests. Keep request data in
/// the phase context, never in the plugin or a global.
pub trait Plugin: Sized {
    type Config: DeserializeOwned;

    fn new(config: Self::Config) -> Result<Self, ConfigError>;

    /// Optionally declare frequent access reads and static changes for speed.
    fn plan() -> Plan {
        Plan::default()
    }

    fn access(&self, _ctx: &mut Ctx) -> Result<Flow> {
        Ok(Flow::Continue)
    }

    fn header_filter(&self, _ctx: &mut Ctx) -> Result<()> {
        Ok(())
    }

    fn body_filter(&self, _ctx: &mut Ctx, _chunk: &[u8], _eof: bool) -> Result<Option<Vec<u8>>> {
        Ok(None)
    }

    fn log(&self, _ctx: &Ctx, _info: &LogInfo) {}
}

#[doc(hidden)]
pub mod guest;
