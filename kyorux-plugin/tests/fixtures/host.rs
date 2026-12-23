#![cfg(target_arch = "wasm32")]
use kyorux_plugin::prelude::*;

#[derive(Deserialize)]
struct Config {
    url: Option<String>,
    secret: Option<String>,
}
struct HostFixture(Config);

#[plugin(
    name = "host-fixture",
    version = "1.0.0",
    priority = 1000,
    schema = "tests/fixtures/host.json"
)]
impl Plugin for HostFixture {
    type Config = Config;
    fn new(config: Config) -> Result<Self, ConfigError> {
        Ok(Self(config))
    }
    fn access(&self, ctx: &mut Ctx) -> Result<Flow> {
        match ctx.request().path().as_ref() {
            "/authenticate" | "/exit" => {
                let consumer = ctx
                    .consumer_by(ConsumerKey::Username("alice".into()))
                    .ok_or("missing consumer")?;
                assert_eq!(consumer.tags, ["test"]);
                assert_eq!(
                    ctx.consumer_by(ConsumerKey::CustomId("external".into())),
                    Some(consumer.clone())
                );
                assert_eq!(
                    ctx.consumer_by(ConsumerKey::Id(consumer.id.clone())),
                    Some(consumer.clone())
                );
                ctx.authenticate(&consumer)?;
                if ctx.request().path() == "/exit" {
                    return Ok(Flow::exit(401, "Unauthorized"));
                }
            }
            "/messages" => {
                for _ in 0..20 {
                    log::warn(&"é".repeat(800));
                }
            }
            "/panic" | "/panic-after-warnings" => {
                for _ in 0..16 {
                    if ctx.request().path() == "/panic" {
                        log::debug("disabled before panic");
                    } else {
                        log::warn("visible before panic");
                    }
                }
                panic!("guest panic\nline");
            }
            "/log-budget" => {
                for _ in 0..16 {
                    log::debug("disabled");
                }
                log::warn("visible after debug");
            }
            "/secret-error" => {
                return Err(format!("async rejected {}", self.0.secret.as_deref().unwrap()).into());
            }
            "/observe" => {
                assert!(ctx.now() > 0);
                assert_eq!(ctx.consumer().unwrap().tags, ["test"]);
                assert_eq!(ctx.request().uri_captures()["name"], "order");
                assert_eq!(ctx.request().all_headers()?.len(), 2);
                assert_eq!(ctx.request().http_version(), "2.0");
                assert_eq!(ctx.request().port(), 8080);
                assert_eq!(
                    ctx.request().query_args()?,
                    [
                        ("a".into(), Some("+".into())),
                        ("a".into(), Some("b c".into()))
                    ]
                );
            }
            "/clear" => ctx.clear_identity_headers()?,
            "/counter" | "/counter-other" => {
                let key = if ctx.request().path() == "/counter" {
                    "key"
                } else {
                    "other"
                };
                let value =
                    ctx.counter("requests")
                        .incr(key, 1, std::time::Duration::from_secs(30))?;
                ctx.upstream().set_header("x-count", value.to_string());
            }
            "/http" | "/http-loop" | "/http-limit" | "/http-header" | "/http-large"
            | "/http-opaque" | "/http-opaque-write" => {
                let path = ctx.request().path().into_owned();
                let send = || {
                    ctx.http().send(HttpRequest {
                        method: "GET".into(),
                        url: self.0.url.clone().unwrap(),
                        headers: if path == "/http-header" {
                            vec![("Host".into(), "wrong.test".into())]
                        } else if path == "/http-opaque-write" {
                            vec![("x-opaque".into(), vec![0xff])]
                        } else {
                            vec![]
                        },
                        body: if path == "/http-large" {
                            vec![0; 1024 * 1024 + 1]
                        } else {
                            vec![]
                        },
                    })
                };
                if path == "/http-limit" {
                    for _ in 0..4 {
                        assert_eq!(send(), Err(HttpError::Refused));
                    }
                }
                let response = send();
                if path == "/http-loop" {
                    loop {
                        std::hint::black_box(1);
                    }
                }
                match response {
                    Ok(response) => {
                        if path == "/http-opaque" {
                            assert!(
                                response
                                    .headers
                                    .iter()
                                    .any(|(name, value)| name == "x-opaque" && value == &[0xff])
                            );
                        }
                        ctx.upstream()
                            .set_header("x-http", response.status.to_string());
                    }
                    Err(error) => ctx.upstream().set_header("x-http", error.name()),
                }
            }
            _ => {}
        }
        Ok(Flow::Continue)
    }
    fn body_filter(&self, ctx: &mut Ctx, _: &[u8], _: bool) -> Result<Option<Vec<u8>>> {
        if ctx.request().path() == "/observe" {
            let consumer = ctx.consumer().unwrap();
            ctx.set_state(consumer.id.as_bytes())?;
        }
        if ctx.request().path() == "/messages" {
            for _ in 0..12 {
                log::warn("chunk");
            }
        }
        Ok(None)
    }
    fn log(&self, ctx: &Ctx, _: &LogInfo) {
        if ctx.request().path() == "/secret-panic" {
            panic!("log panic with {}", self.0.secret.as_deref().unwrap());
        }
        if ctx.request().path() == "/observe" {
            let consumer = ctx.consumer().unwrap();
            assert_eq!(ctx.state(), consumer.id.as_bytes());
            assert!(
                ctx.response()
                    .all_headers()
                    .unwrap()
                    .contains(&("x-observed".into(), "alice".into()))
            );
            ctx.counter("seen")
                .incr(&consumer.username.unwrap(), 1, std::time::Duration::ZERO)
                .unwrap();
        }
    }

    fn header_filter(&self, ctx: &mut Ctx) -> Result<()> {
        if ctx.request().path() == "/observe" {
            ctx.response()
                .set_header("x-observed", ctx.consumer().unwrap().username.unwrap());
        }
        if let Some(url) = &self.0.url {
            assert_eq!(
                ctx.http().send(HttpRequest {
                    method: "GET".into(),
                    url: url.clone(),
                    headers: vec![],
                    body: vec![]
                }),
                Err(HttpError::Unavailable)
            );
        }
        Ok(())
    }
}
