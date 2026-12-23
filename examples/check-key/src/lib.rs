use kyorux_plugin::prelude::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    header: String,
    keys: Vec<String>,
}

pub struct CheckKey(Config);

#[plugin(
    name = "check-key",
    version = "0.1.0",
    priority = 1000,
    schema = "schema.json"
)]
impl Plugin for CheckKey {
    type Config = Config;

    fn new(config: Config) -> Result<Self, ConfigError> {
        if config.keys.is_empty() {
            return Err(ConfigError {
                path: "keys".into(),
                message: "add at least one key".into(),
            });
        }
        Ok(Self(config))
    }

    fn access(&self, ctx: &mut Ctx) -> Result<Flow> {
        let keys = ctx.request().headers(&self.0.header);
        let Ok([key]) = keys.as_deref() else {
            return Ok(Flow::exit(401, "Unauthorized"));
        };
        // Compare with every key, so that the time does not show which one matched.
        let mut valid = false;
        for candidate in &self.0.keys {
            valid |= constant_time_eq(candidate.as_bytes(), key.as_bytes());
        }
        if !valid {
            return Ok(Flow::exit(401, "Unauthorized"));
        }
        // The upstream does not need the key.
        ctx.upstream().clear_header(&self.0.header);
        Ok(Flow::Continue)
    }
}

#[test]
fn only_a_listed_key_passes() {
    let plugin = CheckKey::new(Config {
        header: "x-api-key".into(),
        keys: vec!["good".into()],
    })
    .unwrap();
    for (key, expected) in [
        ("good", Flow::Continue),
        ("wrong", Flow::exit(401, "Unauthorized")),
    ] {
        let mut ctx = kyorux_plugin::TestCtx::new([("x-api-key", key)]);
        assert_eq!(plugin.access(&mut ctx).unwrap(), expected);
        if key == "good" {
            assert_eq!(
                ctx.changes(),
                [Change::header(Target::Upstream, "x-api-key", Action::Clear)]
            );
        }
        ctx.add_header("X-Api-Key", "good");
        assert_eq!(
            plugin.access(&mut ctx).unwrap(),
            Flow::exit(401, "Unauthorized")
        );
    }
}
