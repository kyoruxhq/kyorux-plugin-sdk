#[cfg(target_arch = "wasm32")]
mod fixture {
    use kyorux_plugin::{guest::Instance, prelude::*};

    #[allow(unsafe_code, clippy::too_many_arguments)]
    mod abi {
        use super::Component;

        wit_bindgen::generate!({
            path: "../wit",
            world: "plugin",
            features: ["access", "header-filter", "body-filter", "log"],
            with: {
                "kyorux:plugin/types@0.1.0": kyorux_plugin::bindings::kyorux::plugin::types,
                "kyorux:plugin/request@0.1.0": kyorux_plugin::bindings::kyorux::plugin::request,
                "kyorux:plugin/runtime@0.1.0": kyorux_plugin::bindings::kyorux::plugin::runtime,
                "kyorux:plugin/response@0.1.0": kyorux_plugin::bindings::kyorux::plugin::response,
                "kyorux:plugin/consumers@0.1.0": kyorux_plugin::bindings::kyorux::plugin::consumers,
                "kyorux:plugin/counters@0.1.0": kyorux_plugin::bindings::kyorux::plugin::counters,
                "kyorux:plugin/http@0.1.0": kyorux_plugin::bindings::kyorux::plugin::http,
            },
        });
        export!(Component);
    }

    use abi::{Batch, Guest, Info, Outcome, Snapshot};

    struct Component;
    struct Fixture(Config, std::cell::Cell<bool>);

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Config {
        key: String,
        #[serde(default)]
        encrypted: String,
    }

    std::thread_local! {
        static INSTANCE: Instance<Fixture> = Instance::default();
        // The answer to access-outcome, and the one of the previous request.
        static ANSWER: std::cell::RefCell<Option<Outcome>> = const { std::cell::RefCell::new(None) };
        static PREVIOUS: std::cell::RefCell<Option<Outcome>> = const { std::cell::RefCell::new(None) };
    }

    const OUTCOME: u64 = 1 << 63;

    impl Guest for Component {
        fn describe() -> Info {
            Info {
                contract: "0.1.0".into(),
                name: "phase-fixture".into(),
                version: "1.0.0".into(),
                priority: 1000,
                schema: concat!(
                    r#"{"name":"phase-fixture","fields":[{"config":{"type":"record","fields":["#,
                    r#"{"key":{"type":"string","default":"default-value","referenceable":true}}"#,
                    r#",{"encrypted":{"type":"string","encrypted":true}},{"reject":{"type":"boolean"}}]}}]}"#,
                )
                .into(),
                plan: INSTANCE.with(Instance::plan),
            }
        }

        fn configure(json: String) -> Result<(), Vec<ConfigError>> {
            let mut probe: serde_json::Value = serde_json::from_str(&json).unwrap();
            if probe.as_object_mut().unwrap().remove("reject").is_some() {
                let config: Config = serde_json::from_value(probe).unwrap();
                return Err(vec![ConfigError {
                    path: "key".into(),
                    message: format!("invalid values {:?} and {:?}", config.key, config.encrypted),
                }]);
            }
            if json.contains("invalid-diagnostic") {
                return Err(vec![ConfigError {
                    path: "key".into(),
                    message: diagnostic(),
                }]);
            }
            INSTANCE.with(|instance| instance.configure(&json))
        }

        fn access(data: Snapshot) -> u64 {
            let path = kyorux_plugin::bindings::kyorux::plugin::request::path();
            let word = INSTANCE.with(|instance| instance.access(data));
            let mut outcome = INSTANCE.with(Instance::access_outcome);
            let previous = PREVIOUS.replace(outcome.clone());
            let batch = outcome
                .as_mut()
                .and_then(|outcome| outcome.result.as_mut().ok());
            let word = match path.as_str() {
                "/bad-mask" => {
                    batch.unwrap().0.mask |= 1 << 63;
                    word
                }
                "/bad-word" => 1 << 62,
                "/outcome-missing" => {
                    outcome = None;
                    word
                }
                "/outcome-other-id" => {
                    outcome.as_mut().unwrap().id += 1;
                    word
                }
                "/outcome-left-over" => {
                    outcome = previous;
                    word
                }
                "/outcome-repeated" => {
                    outcome = previous;
                    OUTCOME | outcome.as_ref().unwrap().id
                }
                "/outcome-empty" => {
                    batch.unwrap().0.changes.clear();
                    word
                }
                _ => word,
            };
            ANSWER.replace(outcome);
            word
        }

        fn access_outcome() -> Option<Outcome> {
            ANSWER.take()
        }

        fn header_filter() -> Result<Batch, String> {
            INSTANCE.with(Instance::header_filter)
        }

        fn body_filter(chunk: Vec<u8>, eof: bool) -> Result<(Batch, Option<Vec<u8>>), String> {
            INSTANCE.with(|instance| instance.body_filter(&chunk, eof))
        }

        fn log(details: LogInfo) {
            INSTANCE.with(|instance| instance.log(&details));
        }
    }

    fn diagnostic() -> String {
        format!("start\n\t\u{0085}{}tail", "é".repeat(600))
    }

    impl Plugin for Fixture {
        type Config = Config;

        fn new(config: Config) -> Result<Self, ConfigError> {
            Ok(Self(config, std::cell::Cell::new(false)))
        }

        fn plan() -> Plan {
            Plan {
                reads: vec![
                    Read::Header("Authorization".into()),
                    Read::Path,
                    Read::RawPath,
                ],
                rules: vec![
                    Change::header(Target::Response, "x-wasm", Action::Set("first".into())),
                    Change::header(Target::Response, "x-wasm", Action::Add("second".into())),
                ],
            }
        }

        fn access(&self, ctx: &mut Ctx) -> Result<Flow> {
            assert!(!self.1.get(), "a failed store was reused");
            let path = ctx.request().path().into_owned();
            ctx.upstream().set_header("x-checked", &self.0.key);
            let raw = ctx.request().raw_path().into_owned();
            assert_eq!(
                path,
                kyorux_plugin::bindings::kyorux::plugin::request::path()
            );
            assert_eq!(
                raw,
                kyorux_plugin::bindings::kyorux::plugin::request::raw_path()
            );
            if path != raw {
                ctx.upstream().set_header("x-raw", &raw);
                ctx.upstream().set_header("x-normal", &path);
            }
            match path.as_str() {
                "/state" => {
                    assert!(ctx.state().is_empty());
                    ctx.upstream().set_header("x-state", "empty");
                    ctx.set_state(b"access")?;
                    assert!(ctx.set_state(&vec![0; 1048577]).is_err());
                }
                "/trap" => {
                    assert!(ctx.request().header("Authorization").unwrap().is_some());
                    self.1.set(true);
                    panic!("guest trap");
                }
                "/loop" => {
                    self.1.set(true);
                    loop {
                        std::hint::spin_loop();
                    }
                }
                "/memory-limit" => {
                    self.1.set(true);
                    std::hint::black_box(vec![0_u8; 17 * 1024 * 1024]);
                }
                "/opaque-write" => {
                    ctx.upstream().set_header("x-opaque", [0xff]);
                    ctx.upstream().add_header("x-opaque", [0xfe]);
                    ctx.response().set_header("x-opaque", [0xfd]);
                }
                "/opaque-exit" => {
                    return Ok(Flow::respond(Response {
                        status: 401,
                        headers: vec![("x-opaque".into(), vec![0xfc])],
                        body: Vec::new(),
                    }));
                }
                "/bad-header" => ctx.upstream().set_header("bad header", "value"),
                "/bad-value" => ctx.upstream().set_header("x-good", "bad\r\nvalue"),
                "/too-much-text" => ctx.response().set_header("x-good", "x".repeat(64 * 1024)),
                "/too-much-body" => ctx.upstream().set_body(&vec![0; 1024 * 1024 + 1]),
                "/bad-framing" => ctx.response().set_header("Transfer_Encoding", "chunked"),
                "/guest-diagnostic" => return Err(diagnostic().into()),
                "/set-aliases" => ctx.upstream().set_header("X-Identity", "guest"),
                "/add-aliases" => ctx.upstream().add_header("X-Identity", "guest"),
                "/clear-aliases" => ctx.upstream().clear_header("X-Identity"),
                "/secret-error" => return Err(format!("rejected {}", self.0.key).into()),
                "/large-secret-error" => {
                    return Err(format!("{}{}", self.0.key, "x".repeat(4096)).into());
                }
                "/secret-header-name" => ctx.upstream().set_header(&self.0.key, "value"),
                "/guest-error" => return Err("guest rejected the request".into()),
                "/too-many" => {
                    for _ in 0..64 {
                        ctx.response().add_header("x-test", "1");
                    }
                }
                "/vault" => assert_eq!(self.0.key, "kyorux-proxy"),
                "/replace-body" => {
                    assert!(ctx.request().body().is_some());
                    ctx.upstream().set_body(b"replacement");
                    ctx.upstream().set_path("/changed");
                    ctx.upstream().set_query("");
                }
                "/modify" => {
                    assert_eq!(ctx.request().route_name().as_deref(), Some("test"));
                    assert_eq!(ctx.request().service_name().as_deref(), Some("upstream"));
                    assert_eq!(ctx.request().request_id().len(), 32);
                    ctx.response().set_status(202);
                    ctx.response().set_header("x-wasm", "first");
                    ctx.response().add_header("x-wasm", "second");
                    ctx.response().add_header("x-wasm", "third");
                }
                "/exit" => {
                    ctx.response().set_status(499);
                    ctx.response().clear_header("x-remove");
                    ctx.response().set_header("x-wasm-exit", "applied");
                    return Ok(Flow::respond(Response {
                        status: 401,
                        headers: vec![("x-remove".into(), "remove".into())],
                        body: b"exit".to_vec(),
                    }));
                }
                _ => {
                    if let Some(header) = path.strip_prefix("/framing/") {
                        ctx.response().set_header(header, "value");
                    }
                }
            }
            Ok(Flow::Continue)
        }

        fn header_filter(&self, ctx: &mut Ctx) -> Result<()> {
            let path = ctx.request().path();
            if let Some(status) = path.strip_prefix("/status/") {
                ctx.response().set_status(status.parse().unwrap());
            }
            match path.as_ref() {
                "/state" => {
                    assert_eq!(ctx.state(), b"access");
                    ctx.set_state(b"header")?;
                }
                "/informational" => {
                    assert_ne!(ctx.response().status(), 103);
                    let status = ctx.response().status().to_string();
                    ctx.response().set_header("x-wasm-status", status);
                }
                "/trap" | "/bad-header" => ctx.response().set_status(200),
                "/modify" => {
                    assert_eq!(ctx.response().status(), 202);
                    ctx.response().set_status(203);
                }
                "/secret-error" => return Err(format!("rejected {}", self.0.key).into()),
                "/header-trap" => panic!("guest header trap"),
                "/bad-header-filter" => ctx.upstream().set_method("GET"),
                _ => {}
            }
            Ok(())
        }

        fn body_filter(&self, ctx: &mut Ctx, chunk: &[u8], _: bool) -> Result<Option<Vec<u8>>> {
            match ctx.request().path().as_ref() {
                "/state" => {
                    assert_eq!(
                        ctx.state(),
                        if chunk == b"a" {
                            b"header".as_slice()
                        } else {
                            b"a"
                        }
                    );
                    ctx.set_state(chunk)?;
                }
                "/secret-error" => return Err(format!("rejected {}", self.0.key).into()),
                "/body-trap" => panic!("guest body trap"),
                "/bad-body-change" => ctx.response().set_header("x-test", "1"),
                "/large-body-chunk" => return Ok(Some(vec![0; 1024 * 1024 + 1])),
                "/modify" => {
                    assert_eq!(ctx.response().status(), 203);
                    assert_eq!(
                        ctx.response().headers("X-Wasm").unwrap(),
                        ["first", "second", "third"]
                    );
                    return Ok(Some(chunk.to_ascii_uppercase()));
                }
                _ => {}
            }
            Ok(None)
        }

        fn log(&self, ctx: &Ctx, info: &LogInfo) {
            assert_eq!(ctx.response().status(), info.status);
            match ctx.request().path().as_ref() {
                "/log-trap" => {
                    self.1.set(true);
                    panic!("guest log trap");
                }
                "/log-loop" => {
                    self.1.set(true);
                    loop {
                        std::hint::spin_loop();
                    }
                }
                _ => {}
            }
        }
    }
}
