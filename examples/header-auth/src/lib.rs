use kyorux_plugin::prelude::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    keys: Vec<String>,
}

pub struct HeaderAuth(Config);

const HEADER: &str = "apikey";

#[plugin(
    name = "header-auth",
    version = "1.0.0",
    priority = 1000,
    schema = "schema.json"
)]
impl Plugin for HeaderAuth {
    type Config = Config;

    fn new(config: Config) -> Result<Self, ConfigError> {
        Ok(Self(config))
    }

    // plan() is optional. It only makes frequent reads and changes faster.
    fn plan() -> Plan {
        Plan {
            reads: vec![Read::Header(HEADER.into())],
            rules: vec![Change::header(Target::Upstream, HEADER, Action::Clear)],
        }
    }

    fn access(&self, ctx: &mut Ctx) -> Result<Flow> {
        match ctx.request().header_bytes(HEADER) {
            Some(key)
                if self.0.keys.iter().fold(false, |matched, candidate| {
                    matched | constant_time_eq(candidate.as_bytes(), &key)
                }) =>
            {
                ctx.upstream().clear_header(HEADER);
                Ok(Flow::Continue)
            }
            _ => Ok(Flow::exit(401, "Unauthorized")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kyorux_plugin::TestCtx;

    fn auth() -> HeaderAuth {
        HeaderAuth::new(Config {
            keys: vec!["good".into()],
        })
        .unwrap()
    }

    #[test]
    fn missing_key() {
        let mut ctx = TestCtx::new([]);
        assert_eq!(
            auth().access(&mut ctx).unwrap(),
            Flow::exit(401, "Unauthorized")
        );
    }

    #[test]
    fn wrong_key() {
        let mut ctx = TestCtx::new([("apikey", "wrong")]);
        assert_eq!(
            auth().access(&mut ctx).unwrap(),
            Flow::exit(401, "Unauthorized")
        );
    }

    #[test]
    fn good_key() {
        let mut ctx = TestCtx::new([("apikey", "good")]);
        assert_eq!(auth().access(&mut ctx).unwrap(), Flow::Continue);
    }

    #[test]
    fn opaque_key_is_unauthorized() {
        let mut ctx = TestCtx::new([]);
        ctx.set_header("apikey", [0xff]);
        assert_eq!(
            auth().access(&mut ctx).unwrap(),
            Flow::exit(401, "Unauthorized")
        );
    }

    #[test]
    fn credential_removed() {
        let mut ctx = TestCtx::new([("apikey", "good")]);
        auth().access(&mut ctx).unwrap();
        assert_eq!(
            ctx.changes(),
            [Change::header(Target::Upstream, "apikey", Action::Clear)]
        );
    }
}
