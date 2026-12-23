use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;
use std::str::Utf8Error;

use crate::bindings::kyorux::plugin::{
    request as host, response,
    types::{Batch, Snapshot},
};
use crate::{Action, Change, Plan, Read, Target};

mod capabilities;
pub use capabilities::{Counter, Http};
mod testing;
pub use testing::TestCtx;

pub struct Ctx {
    request: Request,
    // Log receives &Ctx and shares the response read API with both filters.
    batch: RefCell<Batch>,
}

impl Ctx {
    pub(crate) fn new(plan: Rc<Plan>, snapshot: Option<Snapshot>) -> Self {
        let input = match snapshot {
            Some(Snapshot::Inline((a, b, c, d, e, f, g, h))) => {
                Input::Inline([a, b, c, d, e, f, g, h].map(u64::to_le_bytes))
            }
            Some(Snapshot::Packed(data)) => Input::Packed(data),
            None => Input::Dynamic,
        };
        Self {
            request: Request { plan, input },
            batch: RefCell::new(Batch {
                mask: 0,
                changes: Vec::new(),
            }),
        }
    }

    pub(crate) fn for_log(plan: Rc<Plan>) -> Self {
        let mut ctx = Self::new(plan, None);
        ctx.request.input = Input::Log;
        ctx
    }

    pub fn request(&self) -> &Request {
        &self.request
    }

    /// Upstream changes are valid only in access.
    pub fn upstream(&mut self) -> Upstream<'_> {
        Upstream(self)
    }

    /// Read the response in header_filter, body_filter or log. Record
    /// response changes in access or header_filter.
    pub fn response(&self) -> ResponseView<'_> {
        ResponseView(self)
    }

    pub(crate) fn finish(self) -> Batch {
        self.batch.into_inner()
    }

    // Only a strictly increasing prefix can be represented as a mask.
    // Once order requires an explicit change, keep the entire tail explicit.
    fn apply_rule(&self, matches: impl Fn(&Change) -> bool) -> bool {
        let mut batch = self.batch.borrow_mut();
        if batch.changes.is_empty()
            && let Some(index) = self.request.plan.rules.iter().take(63).position(matches)
            && batch.mask < (1u64 << index)
        {
            batch.mask |= 1u64 << index;
            return true;
        }
        false
    }

    fn record(&self, change: Change) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Input::Test(fields) = &self.request.input {
            let count = self.batch.borrow().changes.len() + 1;
            fields
                .validate(&change, count)
                .unwrap_or_else(|e| panic!("TestCtx {}: {e}", fields.phase.name()));
        }
        if !self.apply_rule(|rule| *rule == change) {
            self.batch.borrow_mut().changes.push(change);
        }
    }

    fn header(&self, target: Target, name: &str, action: Action) {
        assert!(
            !matches!(self.request.input, Input::Log),
            "header is invalid in log"
        );
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(self.request.input, Input::Test(_)) {
            return self.record(Change::header(target, name, action));
        }
        // A declared clear_header needs no allocation on the access path.
        if !self.apply_rule(|rule| {
            matches!(rule, Change::Header(h)
            if h.target == target && h.name == name && h.action == action)
        }) {
            self.batch
                .borrow_mut()
                .changes
                .push(Change::header(target, name, action));
        }
    }
}

enum Input {
    Inline([[u8; 8]; 8]),
    Packed(Vec<u8>),
    Dynamic,
    Log,
    Test(Box<testing::Fields>),
}

pub struct Request {
    plan: Rc<Plan>,
    input: Input,
}

fn decode(bytes: Cow<'_, [u8]>) -> Result<Cow<'_, str>, Utf8Error> {
    match bytes {
        Cow::Borrowed(value) => str::from_utf8(value).map(Cow::Borrowed),
        Cow::Owned(value) => String::from_utf8(value)
            .map(Cow::Owned)
            .map_err(|e| e.utf8_error()),
    }
}

fn decode_all(values: Vec<Vec<u8>>) -> Result<Vec<String>, Utf8Error> {
    values
        .into_iter()
        .map(|v| String::from_utf8(v).map_err(|e| e.utf8_error()))
        .collect()
}

impl Request {
    /// The outer option distinguishes undeclared reads from absent values.
    fn snapshot(&self, matches: impl Fn(&Read) -> bool) -> Option<Option<&[u8]>> {
        let mut bytes = match &self.input {
            Input::Inline(words) => words.as_flattened(),
            Input::Packed(bytes) => bytes.as_slice(),
            _ => return None,
        };
        for read in &self.plan.reads {
            let (len, rest) = bytes
                .split_first_chunk::<4>()
                .expect("missing field length");
            let len = u32::from_le_bytes(*len);
            bytes = rest;
            let value = if len == u32::MAX {
                None
            } else {
                let (value, rest) = bytes.split_at(len as usize);
                bytes = rest;
                Some(value)
            };
            if matches(read) {
                return Some(value);
            }
        }
        None
    }

    /// First value in arrival order. Only absence returns Ok(None).
    /// Invalid UTF-8 returns an error, including for declared reads. Use
    /// [Self::header_bytes] to read opaque values.
    pub fn header(&self, name: &str) -> Result<Option<Cow<'_, str>>, Utf8Error> {
        self.header_bytes(name).map(decode).transpose()
    }

    /// First value as bytes, including for declared reads. Only absence returns None.
    #[inline]
    pub fn header_bytes(&self, name: &str) -> Option<Cow<'_, [u8]>> {
        match &self.input {
            Input::Test(fields) => fields.request.first(name).map(Cow::Borrowed),
            _ => match self.snapshot(
                |read| matches!(read, Read::Header(k) if k == name || k.eq_ignore_ascii_case(name)),
            ) {
                Some(value) => value.map(Cow::Borrowed),
                None => host::header(name).map(Cow::Owned),
            },
        }
    }

    /// All occurrences in arrival order. Use [Self::headers_bytes] when a
    /// value can contain invalid UTF-8. A missing header returns an empty list.
    pub fn headers(&self, name: &str) -> Result<Vec<String>, Utf8Error> {
        decode_all(self.headers_bytes(name))
    }

    /// All occurrences as bytes in arrival order. A missing header returns an empty list.
    pub fn headers_bytes(&self, name: &str) -> Vec<Vec<u8>> {
        match &self.input {
            Input::Test(fields) => fields.request.all(name),
            _ => host::headers(name),
        }
    }

    fn field(&self, read: Read, setter: &str) -> Option<Option<&[u8]>> {
        match &self.input {
            Input::Test(fields) => Some(fields.get(read, setter)),
            _ => self.snapshot(|field| *field == read),
        }
    }

    fn text(&self, read: Read, setter: &str, fallback: fn() -> String) -> Cow<'_, str> {
        match self.field(read, setter) {
            Some(value) => Cow::Borrowed(
                str::from_utf8(value.expect("missing request field"))
                    .expect("invalid request field"),
            ),
            None => Cow::Owned(fallback()),
        }
    }

    fn optional_text(
        &self,
        read: Read,
        setter: &str,
        fallback: fn() -> Option<String>,
    ) -> Option<Cow<'_, str>> {
        match self.field(read, setter) {
            Some(value) => {
                value.map(|v| Cow::Borrowed(str::from_utf8(v).expect("invalid request field")))
            }
            None => fallback().map(Cow::Owned),
        }
    }

    pub fn method(&self) -> Cow<'_, str> {
        self.text(Read::Method, "set_method", host::method)
    }

    /// Normalized like kong.request.get_path(). Use this for access checks.
    pub fn path(&self) -> Cow<'_, str> {
        self.text(Read::Path, "set_path", host::path)
    }

    /// Original path without the query. Unsafe for path-based authorization.
    pub fn raw_path(&self) -> Cow<'_, str> {
        self.text(Read::RawPath, "set_path", host::raw_path)
    }

    /// All header pairs with lower-case names and repeated values preserved.
    /// Any invalid UTF-8 returns an error. Use [Self::all_headers_bytes] for opaque values.
    pub fn all_headers(&self) -> Result<Vec<(String, String)>, Utf8Error> {
        decode_headers(self.all_headers_bytes())
    }

    /// All header pairs with lower-case names and raw values, including repeated values.
    pub fn all_headers_bytes(&self) -> Vec<(String, Vec<u8>)> {
        match &self.input {
            Input::Test(fields) => fields.request.0.clone(),
            _ => host::all_headers(),
        }
    }

    /// Decoded pairs in wire order. A bare key has no value.
    pub fn query_args(&self) -> Result<Vec<(String, Option<String>)>, Utf8Error> {
        let query = self.query().unwrap_or_default();
        query
            .split('&')
            .filter(|s| !s.is_empty())
            .map(|pair| {
                let (key, value) = pair
                    .split_once('=')
                    .map_or((pair, None), |(k, v)| (k, Some(v)));
                Ok((
                    unescape(key, true)?,
                    value.map(|v| unescape(v, true)).transpose()?,
                ))
            })
            .collect()
    }

    /// Downstream listener port.
    pub fn port(&self) -> u16 {
        match &self.input {
            Input::Test(fields) => fields.port.expect("call TestCtx::set_port"),
            _ => host::port(),
        }
    }

    /// Downstream protocol version, for example "1.1" or "2.0".
    pub fn http_version(&self) -> String {
        match &self.input {
            Input::Test(fields) => fields
                .version
                .clone()
                .expect("call TestCtx::set_http_version"),
            _ => host::http_version(),
        }
    }

    /// Route captures by name or decimal group number.
    pub fn uri_captures(&self) -> std::collections::BTreeMap<String, String> {
        match &self.input {
            Input::Test(fields) => fields.captures.clone(),
            _ => host::uri_captures().into_iter().collect(),
        }
    }

    /// Raw query without the leading question mark.
    pub fn query(&self) -> Option<Cow<'_, str>> {
        self.optional_text(Read::Query, "set_query", host::query)
    }

    pub fn scheme(&self) -> Cow<'_, str> {
        self.text(Read::Scheme, "set_scheme", host::scheme)
    }

    pub fn host(&self) -> Cow<'_, str> {
        self.text(Read::Host, "set_host", host::host)
    }

    pub fn client_ip(&self) -> Cow<'_, str> {
        self.text(Read::ClientIp, "set_client_ip", host::client_ip)
    }

    pub fn route_id(&self) -> Option<Cow<'_, str>> {
        self.optional_text(Read::RouteId, "set_route_id", host::route_id)
    }

    pub fn route_name(&self) -> Option<Cow<'_, str>> {
        self.optional_text(Read::RouteName, "set_route_name", host::route_name)
    }

    pub fn service_id(&self) -> Option<Cow<'_, str>> {
        self.optional_text(Read::ServiceId, "set_service_id", host::service_id)
    }

    pub fn service_name(&self) -> Option<Cow<'_, str>> {
        self.optional_text(Read::ServiceName, "set_service_name", host::service_name)
    }

    pub fn request_id(&self) -> Cow<'_, str> {
        self.text(Read::RequestId, "set_request_id", host::request_id)
    }

    pub fn body(&self) -> Option<Cow<'_, [u8]>> {
        match self.field(Read::Body, "set_body") {
            Some(value) => value.map(Cow::Borrowed),
            None => host::body().map(Cow::Owned),
        }
    }
}

pub struct Upstream<'a>(&'a Ctx);

impl Upstream<'_> {
    /// Replace all values of a header with a text or byte value.
    pub fn set_header(&self, name: &str, value: impl AsRef<[u8]>) {
        self.0
            .header(Target::Upstream, name, Action::Set(value.as_ref().into()));
    }

    /// Append a text or byte value to a header.
    pub fn add_header(&self, name: &str, value: impl AsRef<[u8]>) {
        self.0
            .header(Target::Upstream, name, Action::Add(value.as_ref().into()));
    }

    pub fn clear_header(&self, name: &str) {
        self.0.header(Target::Upstream, name, Action::Clear);
    }

    pub fn set_method(&self, method: &str) {
        self.0.record(Change::UpstreamMethod(method.into()));
    }

    pub fn set_path(&self, path: &str) {
        self.0.record(Change::UpstreamPath(path.into()));
    }

    /// Supply the raw query without '?'. An empty string clears it.
    pub fn set_query(&self, query: &str) {
        self.0.record(Change::UpstreamQuery(query.into()));
    }

    pub fn set_body(&self, body: &[u8]) {
        self.0.record(Change::UpstreamBody(body.into()));
    }
}

/// Response reads reflect phase entry, before applying recorded changes.
pub struct ResponseView<'a>(&'a Ctx);

impl<'a> ResponseView<'a> {
    /// All header pairs with lower-case names and repeated values preserved.
    /// Any invalid UTF-8 returns an error. Use [Self::all_headers_bytes] for opaque values.
    pub fn all_headers(&self) -> Result<Vec<(String, String)>, Utf8Error> {
        decode_headers(self.all_headers_bytes())
    }

    /// All header pairs with lower-case names and raw values, including repeated values.
    pub fn all_headers_bytes(&self) -> Vec<(String, Vec<u8>)> {
        match &self.0.request.input {
            Input::Test(fields) => fields.response.0.clone(),
            _ => response::all_headers(),
        }
    }

    pub fn status(&self) -> u16 {
        match &self.0.request.input {
            Input::Test(fields) => fields
                .status
                .expect("call TestCtx::set_response_status before reading status"),
            _ => response::status(),
        }
    }

    /// First value in arrival order. Only absence returns Ok(None).
    /// Invalid UTF-8 returns an error. Use [Self::header_bytes] for opaque values.
    pub fn header(&self, name: &str) -> Result<Option<Cow<'a, str>>, Utf8Error> {
        self.header_bytes(name).map(decode).transpose()
    }

    /// First value as bytes. Only absence returns None.
    pub fn header_bytes(&self, name: &str) -> Option<Cow<'a, [u8]>> {
        match &self.0.request.input {
            Input::Test(fields) => fields.response.first(name).map(Cow::Borrowed),
            _ => response::header(name).map(Cow::Owned),
        }
    }

    /// All occurrences in arrival order. Use [Self::headers_bytes] when a
    /// value can contain invalid UTF-8. A missing header returns an empty list.
    pub fn headers(&self, name: &str) -> Result<Vec<String>, Utf8Error> {
        decode_all(self.headers_bytes(name))
    }

    /// All occurrences as bytes in arrival order. A missing header returns an empty list.
    pub fn headers_bytes(&self, name: &str) -> Vec<Vec<u8>> {
        match &self.0.request.input {
            Input::Test(fields) => fields.response.all(name),
            _ => response::headers(name),
        }
    }

    pub fn set_status(&self, status: u16) {
        assert!(
            !matches!(self.0.request.input, Input::Log),
            "response-status is invalid in log"
        );
        self.0.record(Change::ResponseStatus(status));
    }

    /// Replace all values of a header with a text or byte value.
    pub fn set_header(&self, name: &str, value: impl AsRef<[u8]>) {
        self.0
            .header(Target::Response, name, Action::Set(value.as_ref().into()));
    }

    /// Append a text or byte value to a header.
    pub fn add_header(&self, name: &str, value: impl AsRef<[u8]>) {
        self.0
            .header(Target::Response, name, Action::Add(value.as_ref().into()));
    }

    pub fn clear_header(&self, name: &str) {
        self.0.header(Target::Response, name, Action::Clear);
    }
}

#[cfg(test)]
mod tests;

fn decode_headers(values: Vec<(String, Vec<u8>)>) -> Result<Vec<(String, String)>, Utf8Error> {
    values
        .into_iter()
        .map(|(name, data)| Ok((name, String::from_utf8(data).map_err(|e| e.utf8_error())?)))
        .collect()
}

fn unescape(text: &str, query: bool) -> Result<String, Utf8Error> {
    let mut bytes = text.as_bytes();
    let mut result = Vec::with_capacity(bytes.len());
    while let Some((&byte, rest)) = bytes.split_first() {
        if let [b'%', a, b, tail @ ..] = bytes
            && let Some(high) = char::from(*a).to_digit(16)
            && let Some(low) = char::from(*b).to_digit(16)
        {
            let decoded = (high * 16 + low) as u8;
            if !query && b"!*'();:@&=+$,/?%#[]".contains(&decoded) {
                result.extend([b'%', a.to_ascii_uppercase(), b.to_ascii_uppercase()]);
            } else {
                result.push(decoded);
            }
            bytes = tail;
        } else {
            result.push(if query && byte == b'+' { b' ' } else { byte });
            bytes = rest;
        }
    }
    String::from_utf8(result).map_err(|e| e.utf8_error())
}
