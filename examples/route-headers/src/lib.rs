use kyorux_plugin::prelude::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {}

pub struct RouteHeaders;

#[plugin(
    name = "route-headers",
    version = "0.1.0",
    priority = 800,
    schema = "schema.json"
)]
impl Plugin for RouteHeaders {
    type Config = Config;

    fn new(_: Config) -> Result<Self, ConfigError> {
        Ok(Self)
    }

    fn access(&self, ctx: &mut Ctx) -> Result<Flow> {
        let route = ctx.request().route_name().map(|name| name.into_owned());
        let service = ctx.request().service_name().map(|name| name.into_owned());
        for (header, name) in [("x-route-name", route), ("x-service-name", service)] {
            match name {
                Some(name) => ctx.upstream().set_header(header, name.as_bytes()),
                // Without a name, remove what the client may have sent.
                None => ctx.upstream().clear_header(header),
            }
        }
        Ok(Flow::Continue)
    }
}

#[test]
fn sets_known_names_and_clears_the_others() {
    let mut ctx = kyorux_plugin::TestCtx::new([("x-service-name", "from the client")]);
    ctx.set_route_name(Some("orders"));
    ctx.set_service_name(None);
    assert_eq!(RouteHeaders.access(&mut ctx).unwrap(), Flow::Continue);
    assert_eq!(
        ctx.changes(),
        [
            Change::header(
                Target::Upstream,
                "x-route-name",
                Action::Set("orders".into())
            ),
            Change::header(Target::Upstream, "x-service-name", Action::Clear),
        ]
    );
}
