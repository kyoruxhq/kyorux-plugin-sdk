use kyorux_plugin::prelude::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    methods: Vec<String>,
    paths: Vec<String>,
}

pub struct BlockRequests(Config);

/// False for a path that an upstream can read in another way than this plugin.
fn is_plain(path: &str) -> bool {
    !path.chars().any(char::is_control)
        && !path.contains(['%', '\\', ';'])
        && !path.contains("//")
        && path.split('/').all(|part| part != "." && part != "..")
}

/// "/admin" covers "/admin" and "/admin/users", but not "/administrator".
fn covers(blocked: &str, path: &str) -> bool {
    path.strip_prefix(blocked.trim_end_matches('/'))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

#[plugin(
    name = "block-requests",
    version = "0.1.0",
    priority = 2000,
    schema = "schema.json"
)]
impl Plugin for BlockRequests {
    type Config = Config;

    fn new(config: Config) -> Result<Self, ConfigError> {
        if !config
            .paths
            .iter()
            .all(|path| path.starts_with('/') && is_plain(path))
        {
            return Err(ConfigError {
                path: "paths".into(),
                message: "use plain absolute paths".into(),
            });
        }
        Ok(Self(config))
    }

    fn plan() -> Plan {
        Plan {
            reads: vec![Read::Method, Read::Path],
            rules: vec![],
        }
    }

    fn access(&self, ctx: &mut Ctx) -> Result<Flow> {
        let method = ctx.request().method();
        if self.0.methods.iter().any(|blocked| *blocked == *method) {
            return Ok(Flow::exit(405, "Method not allowed"));
        }
        if self.0.paths.is_empty() {
            return Ok(Flow::Continue);
        }
        let path = ctx.request().path();
        if !is_plain(&path) {
            return Ok(Flow::exit(400, "Bad path"));
        }
        if self.0.paths.iter().any(|blocked| covers(blocked, &path)) {
            return Ok(Flow::exit(403, "Forbidden"));
        }
        Ok(Flow::Continue)
    }
}

#[test]
fn blocks_methods_paths_and_unclear_paths() {
    let plugin = BlockRequests::new(Config {
        methods: vec!["DELETE".into()],
        paths: vec!["/admin".into()],
    })
    .unwrap();
    for (method, path, expected) in [
        ("GET", "/orders", None),
        ("GET", "/administrator", None),
        ("DELETE", "/orders", Some(405)),
        ("GET", "/admin", Some(403)),
        ("GET", "/admin/users", Some(403)),
        ("GET", "/%61dmin", Some(403)),
        ("GET", "/orders/../admin", Some(403)),
        ("GET", "//admin", Some(403)),
        ("GET", "/admin%2ftest", Some(400)),
        ("GET", "/caf%C3%A9", None),
        ("GET", "/users/a%40b.com", Some(400)),
    ] {
        let mut ctx = kyorux_plugin::TestCtx::new([]);
        ctx.set_method(method);
        ctx.set_path(path);
        let status = match plugin.access(&mut ctx).unwrap() {
            Flow::Continue => None,
            Flow::Exit(response) => Some(response.status),
        };
        assert_eq!(status, expected, "{method} {path}");
    }
}
