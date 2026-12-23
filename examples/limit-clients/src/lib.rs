use kyorux_plugin::prelude::*;
use std::{
    net::{IpAddr, Ipv6Addr},
    time::Duration,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    limit: i64,
    window_seconds: u64,
}

pub struct LimitClients(Config);

#[plugin(
    name = "limit-clients",
    version = "0.1.0",
    priority = 900,
    schema = "schema.json"
)]
impl Plugin for LimitClients {
    type Config = Config;

    fn new(config: Config) -> Result<Self, ConfigError> {
        Ok(Self(config))
    }

    fn access(&self, ctx: &mut Ctx) -> Result<Flow> {
        let client = client_key(&ctx.request().client_ip());
        let window = Duration::from_secs(self.0.window_seconds);
        match ctx.counter("requests").incr(&client, 1, window) {
            Ok(count) if count <= self.0.limit => Ok(Flow::Continue),
            Ok(_) => {
                ctx.response()
                    .set_header("retry-after", self.0.window_seconds.to_string());
                Ok(Flow::exit(429, "Too many requests"))
            }
            // No room for a new counter. This plugin rejects the request then.
            Err(_) => Ok(Flow::exit(503, "Try again later")),
        }
    }
}

// The host supplies an IP address. Keep a single bucket for each IPv6 /64.
fn client_key(client: &str) -> String {
    match client.parse::<IpAddr>().map(|ip| ip.to_canonical()) {
        Ok(IpAddr::V6(ip)) => {
            let prefix = Ipv6Addr::from_bits(ip.to_bits() & (u128::MAX << 64));
            format!("{prefix}/64")
        }
        Ok(IpAddr::V4(ip)) => ip.to_string(),
        Err(_) => client.to_owned(),
    }
}

#[test]
fn rejects_the_request_over_the_limit() {
    let plugin = LimitClients::new(Config {
        limit: 2,
        window_seconds: 60,
    })
    .unwrap();
    let mut ctx = kyorux_plugin::TestCtx::new([]);
    ctx.set_client_ip("192.0.2.1");
    for expected in [
        Flow::Continue,
        Flow::Continue,
        Flow::exit(429, "Too many requests"),
    ] {
        assert_eq!(plugin.access(&mut ctx).unwrap(), expected);
    }
    ctx.set_client_ip("192.0.2.2");
    assert_eq!(plugin.access(&mut ctx).unwrap(), Flow::Continue);
}

#[test]
fn groups_ipv6_prefixes_and_mapped_ipv4() {
    let plugin = LimitClients(Config {
        limit: 1,
        window_seconds: 60,
    });
    let mut ctx = kyorux_plugin::TestCtx::new([]);
    for (ip, allowed) in [
        ("2001:db8:0:1::1", true),
        ("2001:db8:0:1:ffff::2", false),
        ("2001:db8:0:2::1", true),
        ("192.0.2.1", true),
        ("::ffff:c000:201", false),
        ("192.0.2.2", true),
    ] {
        ctx.set_client_ip(ip);
        assert_eq!(
            plugin.access(&mut ctx).unwrap() == Flow::Continue,
            allowed,
            "{ip}"
        );
    }
}
