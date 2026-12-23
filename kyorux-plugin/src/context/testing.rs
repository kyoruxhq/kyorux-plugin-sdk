use crate::{Consumer, HttpError, HttpRequest, HttpResponse};
use std::ops::{Deref, DerefMut};
use std::rc::Rc;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    time::Instant,
};

use super::{Change, Ctx, Input, Read};

#[derive(Default)]
pub(super) struct Headers(pub(super) Vec<(String, Vec<u8>)>);

impl Headers {
    pub(super) fn first(&self, name: &str) -> Option<&[u8]> {
        self.0
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_slice())
    }

    pub(super) fn all(&self, name: &str) -> Vec<Vec<u8>> {
        self.0
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
            .collect()
    }

    fn set(&mut self, name: &str, value: &[u8]) {
        self.0.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
        self.add(name, value);
    }

    fn add(&mut self, name: &str, value: &[u8]) {
        self.0.push((name.to_ascii_lowercase(), value.into()));
    }
}

type CounterEntries = HashMap<(String, String), (i64, Option<Instant>)>;

#[derive(Default)]
pub(super) struct Fields {
    #[cfg(not(target_arch = "wasm32"))]
    size: RefCell<kyorux_plugin_check::validation::Size>,
    pub state: Vec<u8>,
    pub phase: crate::Phase,
    pub now: u64,
    pub port: Option<u16>,
    pub version: Option<String>,
    pub captures: std::collections::BTreeMap<String, String>,
    pub consumer: Option<Consumer>,
    pub consumers: Vec<Consumer>,
    pub authenticated: RefCell<Option<String>>,
    pub clear_identity: Cell<bool>,
    pub counters: RefCell<CounterEntries>,
    pub http_requests: RefCell<Vec<HttpRequest>>,
    pub http_responses: RefCell<VecDeque<Result<HttpResponse, HttpError>>>,
    pub request: Headers,
    pub response: Headers,
    pub status: Option<u16>,
    values: Vec<(Read, Option<Vec<u8>>)>,
}

impl Fields {
    pub(super) fn get(&self, read: Read, setter: &str) -> Option<&[u8]> {
        if let Some((_, value)) = self.values.iter().find(|(field, _)| *field == read) {
            return value.as_deref();
        }
        if read == Read::Query {
            return None;
        }
        panic!("call TestCtx::{setter} before reading this field")
    }

    fn set(&mut self, field: Read, value: Option<&[u8]>) {
        self.values.retain(|(key, _)| *key != field);
        self.values.push((field, value.map(Vec::from)));
    }
}

/// A host-free context for exercising plugin code in native tests.
/// Starts in access. Call set_phase before invoking a different phase.
/// Headers and query default to absent. Set every other field you read,
/// using None to simulate a missing body, unmatched entity or absent name.
pub struct TestCtx(Ctx);

impl TestCtx {
    pub fn new<'a>(headers: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let mut ctx = Ctx::new(Rc::default(), None);
        ctx.request.input = Input::Test(Box::default());
        let mut test = Self(ctx);
        for (name, value) in headers {
            test.add_header(name, value);
        }
        test
    }

    fn fields(&mut self) -> &mut Fields {
        let Input::Test(fields) = &mut self.0.request.input else {
            unreachable!()
        };
        fields
    }

    pub fn phase(&self) -> crate::Phase {
        let Input::Test(fields) = &self.0.request.input else {
            unreachable!()
        };
        fields.phase
    }

    /// Start a phase with an empty batch, preserving request state.
    pub fn set_phase(&mut self, phase: crate::Phase) {
        self.fields().phase = phase;
        #[cfg(not(target_arch = "wasm32"))]
        self.fields().size.take();
        self.0.batch.get_mut().changes.clear();
    }
    pub fn set_consumer(&mut self, consumer: Option<Consumer>) {
        self.fields().consumer = consumer;
    }
    pub fn set_now(&mut self, ms: u64) {
        self.fields().now = ms;
    }
    pub fn set_port(&mut self, port: u16) {
        self.fields().port = Some(port);
    }
    pub fn set_http_version(&mut self, version: &str) {
        self.fields().version = Some(version.into());
    }
    pub fn set_uri_capture(&mut self, key: &str, value: &str) {
        self.fields().captures.insert(key.into(), value.into());
    }

    pub fn add_consumer(&mut self, consumer: Consumer) {
        self.fields().consumers.push(consumer);
    }

    pub fn authenticated_consumer(&mut self) -> Option<String> {
        self.fields().authenticated.borrow().clone()
    }

    pub fn identity_headers_cleared(&mut self) -> bool {
        self.fields().clear_identity.get()
    }

    pub fn queue_http_response(&mut self, response: Result<HttpResponse, HttpError>) {
        self.fields()
            .http_responses
            .borrow_mut()
            .push_back(response);
    }

    pub fn http_requests(&mut self) -> Vec<HttpRequest> {
        self.fields().http_requests.borrow().clone()
    }

    pub fn set_header(&mut self, name: &str, value: impl AsRef<[u8]>) {
        self.fields().request.set(name, value.as_ref());
    }

    pub fn add_header(&mut self, name: &str, value: impl AsRef<[u8]>) {
        self.fields().request.add(name, value.as_ref());
    }

    pub fn set_response_header(&mut self, name: &str, value: impl AsRef<[u8]>) {
        self.fields().response.set(name, value.as_ref());
    }

    pub fn add_response_header(&mut self, name: &str, value: impl AsRef<[u8]>) {
        self.fields().response.add(name, value.as_ref());
    }

    pub fn set_response_status(&mut self, status: u16) {
        self.fields().status = Some(status);
    }

    pub fn set_method(&mut self, value: &str) {
        self.fields().set(Read::Method, Some(value.as_bytes()));
    }

    pub fn set_path(&mut self, value: &str) {
        self.fields().set(Read::RawPath, Some(value.as_bytes()));
        let path = super::unescape(value, false).expect("invalid path encoding");
        let mut segments = Vec::new();
        for segment in path.split('/') {
            match segment {
                "" | "." => (),
                ".." => {
                    segments.pop();
                }
                _ => segments.push(segment),
            }
        }
        let mut normalized = format!("/{}", segments.join("/"));
        if value == "*" {
            normalized = "*".into();
        } else if !segments.is_empty() && ["/", "/.", "/.."].iter().any(|tail| path.ends_with(tail))
        {
            normalized.push('/');
        }
        self.fields().set(Read::Path, Some(normalized.as_bytes()));
    }

    pub fn set_query(&mut self, value: &str) {
        self.fields().set(Read::Query, Some(value.as_bytes()));
    }

    pub fn set_scheme(&mut self, value: &str) {
        self.fields().set(Read::Scheme, Some(value.as_bytes()));
    }

    pub fn set_host(&mut self, value: &str) {
        self.fields().set(Read::Host, Some(value.as_bytes()));
    }

    pub fn set_client_ip(&mut self, value: &str) {
        self.fields().set(Read::ClientIp, Some(value.as_bytes()));
    }

    pub fn set_body(&mut self, value: Option<&[u8]>) {
        self.fields().set(Read::Body, value);
    }

    pub fn set_route_id(&mut self, value: Option<&str>) {
        self.fields().set(Read::RouteId, value.map(str::as_bytes));
    }

    pub fn set_route_name(&mut self, value: Option<&str>) {
        self.fields().set(Read::RouteName, value.map(str::as_bytes));
    }

    pub fn set_service_id(&mut self, value: Option<&str>) {
        self.fields().set(Read::ServiceId, value.map(str::as_bytes));
    }

    pub fn set_service_name(&mut self, value: Option<&str>) {
        self.fields()
            .set(Read::ServiceName, value.map(str::as_bytes));
    }

    pub fn set_request_id(&mut self, value: &str) {
        self.fields().set(Read::RequestId, Some(value.as_bytes()));
    }

    pub fn changes(&self) -> Vec<Change> {
        self.0.batch.borrow().changes.clone()
    }
}

impl Deref for TestCtx {
    type Target = Ctx;
    fn deref(&self) -> &Ctx {
        &self.0
    }
}

impl DerefMut for TestCtx {
    fn deref_mut(&mut self) -> &mut Ctx {
        &mut self.0
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Fields {
    pub(super) fn validate(
        &self,
        change: &Change,
        count: usize,
    ) -> Result<(), kyorux_plugin_check::LoadError> {
        use crate::{Action, Target};
        use kyorux_plugin_check::validation as check;
        check::count(count)?;
        let mut size = check::Size::default();
        let (response, name) = match change {
            Change::Header(h) => {
                let name = check::writable_header(&h.name)?;
                size.strings = h.name.len();
                if let Action::Set(v) | Action::Add(v) = &h.action {
                    size.strings += v.len();
                    check::header_value(&name, v.clone())?;
                }
                (h.target == Target::Response, "header")
            }
            Change::ResponseStatus(code) => {
                check::status(*code)?;
                if self.phase == crate::Phase::HeaderFilter && self.status.is_some_and(|s| s < 200)
                {
                    return Err(kyorux_plugin_check::LoadError::new(
                        "response-status cannot replace an informational response",
                    ));
                }
                (true, "response-status")
            }
            Change::UpstreamMethod(v) => {
                size.strings = v.len();
                check::method(v.clone())?;
                (false, "upstream-method")
            }
            Change::UpstreamPath(v) => {
                size.strings = v.len();
                check::path(v.clone())?;
                (false, "upstream-path")
            }
            Change::UpstreamQuery(v) => {
                size.strings = v.len();
                check::query(v.clone())?;
                (false, "upstream-query")
            }
            Change::UpstreamBody(v) => {
                size.bodies = v.len();
                (false, "upstream-body")
            }
        };
        check::validate_phase(self.phase, response, name)?;
        self.size.borrow_mut().add(&size)
    }
}
