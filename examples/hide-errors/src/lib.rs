use kyorux_plugin::prelude::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    message: String,
}

pub struct HideErrors {
    body: Vec<u8>,
}

#[plugin(
    name = "hide-errors",
    version = "0.1.0",
    priority = 700,
    schema = "schema.json"
)]
impl Plugin for HideErrors {
    type Config = Config;

    fn new(config: Config) -> Result<Self, ConfigError> {
        // Build the body once, not on every request.
        let body = serde_json::json!({ "message": config.message });
        Ok(Self {
            body: body.to_string().into_bytes(),
        })
    }

    fn header_filter(&self, ctx: &mut Ctx) -> Result<()> {
        let hide = ctx.response().status() >= 500;
        ctx.set_state(if hide { b"hide" } else { b"" })?;
        if hide {
            ctx.response()
                .set_header("content-type", "application/json; charset=utf-8");
            // These describe the old body.
            ctx.response().clear_header("content-encoding");
            ctx.response().clear_header("etag");
        }
        Ok(())
    }

    fn body_filter(&self, ctx: &mut Ctx, _chunk: &[u8], eof: bool) -> Result<Option<Vec<u8>>> {
        if ctx.state() != b"hide" {
            return Ok(None);
        }
        // Send nothing for each chunk, and the new body with the last call.
        Ok(Some(if eof { self.body.clone() } else { Vec::new() }))
    }
}

#[test]
fn replaces_only_server_errors() {
    let plugin = HideErrors::new(Config {
        message: "Sorry".into(),
    })
    .unwrap();
    let mut ctx = kyorux_plugin::TestCtx::new([]);

    ctx.set_phase(Phase::BodyFilter);
    ctx.set_response_status(200);
    assert_eq!(plugin.body_filter(&mut ctx, b"fine", true).unwrap(), None);

    ctx.set_phase(Phase::HeaderFilter);
    ctx.set_response_status(502);
    plugin.header_filter(&mut ctx).unwrap();
    assert!(ctx.changes().contains(&Change::header(
        Target::Response,
        "content-encoding",
        Action::Clear
    )));
    ctx.set_phase(Phase::BodyFilter);
    assert_eq!(
        plugin.body_filter(&mut ctx, b"stack trace", false).unwrap(),
        Some(Vec::new())
    );
    assert_eq!(
        plugin.body_filter(&mut ctx, b"", true).unwrap(),
        Some(br#"{"message":"Sorry"}"#.to_vec())
    );
}

#[test]
fn body_uses_the_header_filter_decision_even_if_status_changes() {
    let plugin = HideErrors::new(Config {
        message: "Sorry".into(),
    })
    .unwrap();
    for (before, after) in [(200, 502), (502, 200)] {
        let mut ctx = kyorux_plugin::TestCtx::new([]);
        ctx.set_phase(Phase::HeaderFilter);
        ctx.set_response_status(before);
        plugin.header_filter(&mut ctx).unwrap();
        ctx.set_phase(Phase::BodyFilter);
        ctx.set_response_status(after);
        assert_eq!(
            plugin
                .body_filter(&mut ctx, b"original", true)
                .unwrap()
                .is_some(),
            before == 502
        );
    }
}
