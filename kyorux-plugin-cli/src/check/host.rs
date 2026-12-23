//! Type-check all WIT imports, including unused ones. No request, consumer,
//! counter store or network is available while describe() runs.
use kyorux_plugin_check::component::{
    MemoryBudget, consumers, counters, outbound_http, request, response, runtime, types,
};

pub(super) struct Inspector(pub MemoryBudget);
impl types::Host for Inspector {}

macro_rules! unavailable {
    ($($name:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)*) => {$(
        fn $name(&mut self, $($arg: $ty),*) -> wasmtime::Result<$ret> {
            Err(wasmtime::format_err!("{} is unavailable during describe", stringify!($name)))
        }
    )*};
}

impl request::Host for Inspector {
    unavailable! {
        header(_name: String) -> Option<Vec<u8>>;
        headers(_name: String) -> Vec<Vec<u8>>;
        method() -> String;
        path() -> String;
        raw_path() -> String;
        all_headers() -> Vec<(String, Vec<u8>)>;
        port() -> u16;
        http_version() -> String;
        uri_captures() -> Vec<(String, String)>;
        query() -> Option<String>;
        scheme() -> String;
        host() -> String;
        client_ip() -> String;
        body() -> Option<Vec<u8>>;
        route_id() -> Option<String>;
        route_name() -> Option<String>;
        service_id() -> Option<String>;
        service_name() -> Option<String>;
        request_id() -> String;
    }
}

impl response::Host for Inspector {
    unavailable! {
        status() -> u16;
        all_headers() -> Vec<(String, Vec<u8>)>;
        header(_name: String) -> Option<Vec<u8>>;
        headers(_name: String) -> Vec<Vec<u8>>;
    }
}

impl consumers::Host for Inspector {
    unavailable! { current() -> Option<consumers::Consumer>; lookup(_key: consumers::ConsumerKey) -> Option<consumers::Consumer>; }

    fn authenticate(&mut self, _: String) -> wasmtime::Result<Result<(), String>> {
        Ok(Err("authenticate is available only in access".into()))
    }
    fn clear_identity_headers(&mut self) -> wasmtime::Result<Result<(), String>> {
        Ok(Err(
            "clear-identity-headers is available only in access".into()
        ))
    }
}

impl runtime::Host for Inspector {
    fn write(&mut self, _: runtime::Level, _: String) -> wasmtime::Result<()> {
        Ok(())
    }
    unavailable! {
        state() -> Vec<u8>;
        set_state(_data: Vec<u8>) -> Result<(), String>;
        now() -> u64;
    }
}

impl counters::Host for Inspector {
    fn incr(
        &mut self,
        _: String,
        _: String,
        _: i64,
        _: u64,
    ) -> wasmtime::Result<Result<i64, String>> {
        Ok(Err("counters unavailable".into()))
    }
    fn get(&mut self, _: String, _: String) -> wasmtime::Result<Result<Option<i64>, String>> {
        Ok(Err("counters unavailable".into()))
    }
}

impl outbound_http::Host for Inspector {
    fn send(
        &mut self,
        _: outbound_http::Request,
    ) -> wasmtime::Result<Result<outbound_http::Response, outbound_http::HttpError>> {
        Ok(Err(outbound_http::HttpError::Unavailable))
    }
}
