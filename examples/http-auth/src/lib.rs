use kyorux_plugin::prelude::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    url: String,
}

pub struct HttpAuth(Config);

#[derive(Deserialize)]
struct Identity {
    consumer: String,
}

#[plugin(
    name = "http-auth",
    version = "1.0.0",
    priority = 1000,
    schema = "schema.json"
)]
impl Plugin for HttpAuth {
    type Config = Config;

    fn new(config: Config) -> Result<Self, ConfigError> {
        Ok(Self(config))
    }

    fn access(&self, ctx: &mut Ctx) -> Result<Flow> {
        // The Lua gateway rejects duplicate Authorization lines before access.
        let token = match ctx.request().headers("authorization") {
            Ok(tokens) if tokens.len() > 1 => {
                return Ok(Flow::respond(Response {
                    status: 400,
                    headers: vec![("content-type".into(), "text/plain; charset=utf-8".into())],
                    body: format!("Bad request\nrequest_id: {}\n", ctx.request().request_id())
                        .into_bytes(),
                }));
            }
            Ok(mut tokens) if tokens.first().is_some_and(|s| !s.is_empty()) => tokens.remove(0),
            _ => return Ok(Flow::exit(401, "Unauthorized")),
        };
        let unavailable = || Flow::exit(503, "Authentication service unavailable");
        let response = match ctx.http().send(HttpRequest {
            method: "POST".into(),
            url: self.0.url.clone(),
            headers: vec![
                ("authorization".into(), token.into_bytes()),
                ("user-agent".into(), "http-auth/1.0.0".into()),
            ],
            body: Vec::new(),
        }) {
            Ok(response) => response,
            Err(_) => return Ok(unavailable()),
        };
        match response.status {
            200 => {
                let Ok(identity) = serde_json::from_slice::<Identity>(&response.body) else {
                    return Ok(unavailable());
                };
                let Some(consumer) = ctx.consumer_by(ConsumerKey::Username(identity.consumer))
                else {
                    return Ok(unavailable());
                };
                if ctx.authenticate(&consumer).is_err() {
                    return Ok(unavailable());
                }
                ctx.upstream().clear_header("authorization");
                Ok(Flow::Continue)
            }
            401 | 403 => Ok(Flow::exit(response.status, "Unauthorized")),
            _ => Ok(unavailable()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kyorux_plugin::TestCtx;

    fn auth() -> HttpAuth {
        HttpAuth::new(Config {
            url: "https://identity.test/verify".into(),
        })
        .unwrap()
    }
    fn context() -> TestCtx {
        let mut ctx = TestCtx::new([("authorization", "Bearer token")]);
        ctx.add_consumer(Consumer {
            id: "alice-id".into(),
            username: Some("alice".into()),
            custom_id: None,
            tags: vec![],
        });
        ctx
    }
    fn response(status: u16, body: &[u8]) -> HttpResponse {
        HttpResponse {
            status,
            headers: vec![],
            body: body.into(),
        }
    }

    #[test]
    fn authenticated_consumer_and_hidden_token() {
        let mut ctx = context();
        ctx.queue_http_response(Ok(response(200, br#"{"consumer":"alice"}"#)));
        assert_eq!(auth().access(&mut ctx).unwrap(), Flow::Continue);
        assert_eq!(ctx.authenticated_consumer().as_deref(), Some("alice-id"));
        assert_eq!(
            ctx.changes(),
            [Change::header(
                Target::Upstream,
                "authorization",
                Action::Clear
            )]
        );
        let requests = ctx.http_requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].url, "https://identity.test/verify");
        assert_eq!(
            requests[0].headers,
            [
                ("authorization".into(), "Bearer token".into()),
                ("user-agent".into(), "http-auth/1.0.0".into())
            ]
        );
    }
    #[test]
    fn service_rejections_are_propagated() {
        for status in [401, 403] {
            let mut ctx = context();
            ctx.queue_http_response(Ok(response(status, b"")));
            assert_eq!(
                auth().access(&mut ctx).unwrap(),
                Flow::exit(status, "Unauthorized")
            );
            assert!(ctx.authenticated_consumer().is_none());
        }
    }
    #[test]
    fn fails_closed() {
        for reply in [
            Err(HttpError::Timeout),
            Err(HttpError::Refused),
            Ok(response(302, b"")),
            Ok(response(500, b"")),
            Ok(response(200, b"invalid")),
            Ok(response(200, br#"{"consumer":"unknown"}"#)),
        ] {
            let mut ctx = context();
            ctx.queue_http_response(reply);
            assert_eq!(
                auth().access(&mut ctx).unwrap(),
                Flow::exit(503, "Authentication service unavailable")
            );
            assert!(ctx.authenticated_consumer().is_none());
        }
    }
    #[test]
    fn ambiguous_authorization_is_rejected_before_contacting_the_service() {
        let mut ctx = TestCtx::new([("Authorization", "first"), ("authorization", "second")]);
        ctx.set_request_id("example");
        let Flow::Exit(response) = auth().access(&mut ctx).unwrap() else {
            panic!("expected rejection")
        };
        assert_eq!(response.status, 400);
        assert_eq!(response.body, b"Bad request\nrequest_id: example\n");
        assert!(ctx.http_requests().is_empty());
    }
    #[test]
    fn missing_token_does_not_send() {
        let mut ctx = TestCtx::new([]);
        assert_eq!(
            auth().access(&mut ctx).unwrap(),
            Flow::exit(401, "Unauthorized")
        );
        assert!(ctx.http_requests().is_empty());
    }
}
