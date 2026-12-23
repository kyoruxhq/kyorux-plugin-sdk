use kyorux_plugin::prelude::*;

pub struct Filters;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Empty {}

#[plugin(name = "filters", version = "1.0.0", priority = -1, schema = "tests/fixtures/filters.json")]
impl Plugin for Filters {
    type Config = Empty;

    fn new(_: Empty) -> Result<Self, ConfigError> {
        Ok(Self)
    }

    fn header_filter(&self, ctx: &mut Ctx) -> Result<()> {
        if ctx.response().status() == 200 {
            ctx.response().set_status(202);
        }
        ctx.response().clear_header("etag");
        Ok(())
    }

    fn body_filter(&self, ctx: &mut Ctx, chunk: &[u8], _: bool) -> Result<Option<Vec<u8>>> {
        let content_type = ctx
            .response()
            .header("content-type")
            .map_err(|e| e.to_string())?;
        Ok((content_type.as_deref() == Some("text/plain")).then(|| chunk.to_ascii_uppercase()))
    }

    fn log(&self, ctx: &Ctx, info: &LogInfo) {
        assert_eq!(ctx.response().status(), info.status);
        let _ = ctx.response().headers("set-cookie");
    }
}
