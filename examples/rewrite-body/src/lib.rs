use kyorux_plugin::prelude::*;

pub struct Rewrite;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {}

#[plugin(
    name = "rewrite-body",
    version = "1.0.0",
    priority = 0,
    schema = "schema.json"
)]
impl Plugin for Rewrite {
    type Config = Config;

    fn new(_: Config) -> Result<Self, ConfigError> {
        Ok(Self)
    }

    // The gateway handles Content-Length when a body filter runs.
    fn header_filter(&self, ctx: &mut Ctx) -> Result<()> {
        if is_unencoded(ctx) {
            ctx.response().clear_header("etag");
        }
        Ok(())
    }

    fn body_filter(&self, ctx: &mut Ctx, chunk: &[u8], eof: bool) -> Result<Option<Vec<u8>>> {
        if !is_unencoded(ctx) {
            return Ok(None);
        }
        let mut body = ctx.state();
        if body.len() + chunk.len() > 1024 * 1024 {
            return Err("rewrite-body exceeds 1 MiB".into());
        }
        body.extend_from_slice(chunk);
        if !eof {
            ctx.set_state(&body)?;
            return Ok(Some(Vec::new()));
        }
        ctx.set_state(&[])?;
        body.make_ascii_uppercase();
        Ok(Some(body))
    }
}

fn is_unencoded(ctx: &Ctx) -> bool {
    ctx.response()
        .headers_bytes("content-encoding")
        .iter()
        .all(|value| {
            value
                .split(|&byte| byte == b',')
                .all(|coding| coding.trim_ascii().eq_ignore_ascii_case(b"identity"))
        })
}

#[test]
fn rewrites_across_chunks_with_a_hard_limit() {
    let mut ctx = kyorux_plugin::TestCtx::new([]);
    ctx.set_phase(Phase::BodyFilter);
    assert_eq!(
        Rewrite.body_filter(&mut ctx, b"abc", false).unwrap(),
        Some(vec![])
    );
    assert_eq!(
        Rewrite.body_filter(&mut ctx, b"def", true).unwrap(),
        Some(b"ABCDEF".to_vec())
    );
    Rewrite
        .body_filter(&mut ctx, &vec![0; 1 << 20], false)
        .unwrap();
    assert!(Rewrite.body_filter(&mut ctx, b"x", true).is_err());
}

#[test]
fn leaves_encoded_responses_untouched() {
    for values in [
        vec![b"gzip".as_slice()],
        vec![b"identity", b"br"],
        vec![&[0xff]],
    ] {
        let mut ctx = kyorux_plugin::TestCtx::new([]);
        ctx.set_phase(Phase::HeaderFilter);
        for value in values {
            ctx.add_response_header("Content-Encoding", value);
        }
        Rewrite.header_filter(&mut ctx).unwrap();
        assert!(ctx.changes().is_empty());
        ctx.set_phase(Phase::BodyFilter);
        assert_eq!(Rewrite.body_filter(&mut ctx, b"abc", true).unwrap(), None);
    }
}
