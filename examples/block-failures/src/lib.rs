use kyorux_plugin::prelude::*;
use std::{
    net::{IpAddr, Ipv6Addr},
    time::Duration,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    failures: i64,
    window_seconds: u64,
}

pub struct BlockFailures(Config);

// Higher than the bundled authentication plugins, so that access runs first.
#[plugin(
    name = "block-failures",
    version = "0.1.0",
    priority = 3000,
    schema = "schema.json"
)]
impl Plugin for BlockFailures {
    type Config = Config;

    fn new(config: Config) -> Result<Self, ConfigError> {
        Ok(Self(config))
    }

    fn access(&self, ctx: &mut Ctx) -> Result<Flow> {
        let client = client_key(&ctx.request().client_ip());
        let failures = ctx.counter("failures").get(&client)?.unwrap_or(0);
        if failures >= self.0.failures {
            return Ok(Flow::exit(429, "Too many failed attempts"));
        }
        Ok(Flow::Continue)
    }

    fn log(&self, ctx: &Ctx, info: &LogInfo) {
        if info.status == 401 {
            let client = client_key(&ctx.request().client_ip());
            let window = Duration::from_secs(self.0.window_seconds);
            // Log is best effort. A full counter store can miss failures.
            let _ = ctx.counter("failures").incr(&client, 1, window);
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
fn blocks_after_repeated_failures() {
    let plugin = BlockFailures::new(Config {
        failures: 2,
        window_seconds: 60,
    })
    .unwrap();
    let mut ctx = kyorux_plugin::TestCtx::new([]);
    ctx.set_client_ip("192.0.2.1");
    let failed = LogInfo {
        status: 401,
        elapsed_ms: 1,
    };
    for _ in 0..2 {
        assert_eq!(plugin.access(&mut ctx).unwrap(), Flow::Continue);
        ctx.set_phase(Phase::Log);
        plugin.log(&ctx, &failed);
        ctx.set_phase(Phase::Access);
    }
    assert_eq!(
        plugin.access(&mut ctx).unwrap(),
        Flow::exit(429, "Too many failed attempts")
    );
}

#[test]
fn groups_ipv6_prefixes_and_mapped_ipv4() {
    let plugin = BlockFailures(Config {
        failures: 1,
        window_seconds: 60,
    });
    let mut ctx = kyorux_plugin::TestCtx::new([]);
    for (failed, client, blocked) in [
        ("2001:db8:0:1::1", "2001:db8:0:1:ffff::2", true),
        ("2001:db8:0:1::1", "2001:db8:0:2::1", false),
        ("::ffff:192.0.2.1", "192.0.2.1", true),
    ] {
        ctx.set_client_ip(failed);
        ctx.set_phase(Phase::Log);
        plugin.log(
            &ctx,
            &LogInfo {
                status: 401,
                elapsed_ms: 0,
            },
        );
        ctx.set_client_ip(client);
        ctx.set_phase(Phase::Access);
        assert_eq!(
            plugin.access(&mut ctx).unwrap() != Flow::Continue,
            blocked,
            "{client}"
        );
    }
}

#[test]
fn accepts_window_seconds() {
    use serde::de::value::{Error, MapDeserializer};
    let read = |field| {
        Config::deserialize(MapDeserializer::<_, Error>::new(
            [("failures", 2_u64), (field, 60)].into_iter(),
        ))
    };
    assert!(read("window_seconds").is_ok());
    assert!(read("block_seconds").is_err());
}
