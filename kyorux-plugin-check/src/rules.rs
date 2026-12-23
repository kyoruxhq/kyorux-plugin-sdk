//! Validate and size declared changes once, before a plugin is used.
pub use crate::validation::*;
use crate::{
    LoadError,
    component::{
        MAX_RULES,
        types::{Action, Change, Target},
    },
};
use bytes::Bytes;
use http::{HeaderName, HeaderValue, Method, StatusCode};
impl From<&Change> for Size {
    fn from(change: &Change) -> Self {
        match change {
            Change::Header(header) => Self {
                strings: header.name.len()
                    + match &header.action {
                        Action::Set(value) | Action::Add(value) => value.len(),
                        Action::Clear => 0,
                    },
                bodies: 0,
            },
            Change::UpstreamMethod(value)
            | Change::UpstreamPath(value)
            | Change::UpstreamQuery(value) => Self {
                strings: value.len(),
                bodies: 0,
            },
            Change::UpstreamBody(body) => Self {
                strings: 0,
                bodies: body.len(),
            },
            Change::ResponseStatus(_) => Self::default(),
        }
    }
}

pub enum HeaderAction {
    Set(HeaderValue),
    Add(HeaderValue),
    Clear,
}

pub enum Mutation {
    Header(Target, HeaderName, HeaderAction),
    Method(Method),
    Path(Vec<u8>),
    Query(Option<String>),
    Body(Bytes),
    Status(StatusCode),
}

impl Mutation {
    pub fn parse(change: Change) -> Result<Self, LoadError> {
        let change = match change {
            Change::Header(header) => {
                let name = writable_header(&header.name)?;
                let action = match header.action {
                    Action::Set(value) => HeaderAction::Set(header_value(&name, value)?),
                    Action::Add(value) => HeaderAction::Add(header_value(&name, value)?),
                    Action::Clear => HeaderAction::Clear,
                };
                Self::Header(header.target, name, action)
            }
            Change::UpstreamMethod(value) => Self::Method(method(value)?),
            Change::UpstreamPath(value) => Self::Path(path(value)?),
            Change::UpstreamQuery(value) => Self::Query(query(value)?),
            Change::UpstreamBody(body) => Self::Body(Bytes::from(body)),
            Change::ResponseStatus(code) => Self::Status(status(code)?),
        };
        Ok(change)
    }

    pub fn validate_phase(&self, phase: crate::Phase) -> Result<(), LoadError> {
        validate_phase(
            phase,
            matches!(self, Self::Header(Target::Response, ..) | Self::Status(_)),
            self.name(),
        )
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Header(Target::Upstream, ..) => "upstream header",
            Self::Header(Target::Response, ..) => "response header",
            Self::Method(_) => "upstream-method",
            Self::Path(_) => "upstream-path",
            Self::Query(_) => "upstream-query",
            Self::Body(_) => "upstream-body",
            Self::Status(_) => "response-status",
        }
    }
}

pub type StaticRules = Vec<(Mutation, Size)>;

pub fn parse_rules(rules: Vec<Change>) -> Result<StaticRules, LoadError> {
    if rules.len() > MAX_RULES {
        return Err(LoadError::new("static rules exceed 63 changes"));
    }
    let mut size = Size::default();
    rules
        .into_iter()
        .enumerate()
        .map(|(index, rule)| {
            let rule_size = Size::from(&rule);
            size.add(&rule_size)?;
            let rule = Mutation::parse(rule)
                .map_err(|error| LoadError::new(format!("static rule {index}: {error}")))?;
            Ok((rule, rule_size))
        })
        .collect()
}
