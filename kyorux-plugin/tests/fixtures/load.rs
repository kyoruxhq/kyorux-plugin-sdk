#[cfg(target_arch = "wasm32")]
mod fixture {
    use kyorux_plugin::{
        guest::Instance,
        prelude::{Change, ConfigError, Ctx, Flow, Plan, Plugin, Result},
    };
    use std::hint::black_box;

    #[allow(unsafe_code, clippy::too_many_arguments)]
    mod abi {
        use super::Component;

        wit_bindgen::generate!({
            path: "../wit",
            world: "plugin",
            features: ["access", "header-filter"],
            with: {
                "kyorux:plugin/types@0.1.0": kyorux_plugin::bindings::kyorux::plugin::types,
                "kyorux:plugin/request@0.1.0": kyorux_plugin::bindings::kyorux::plugin::request,
                "kyorux:plugin/runtime@0.1.0": kyorux_plugin::bindings::kyorux::plugin::runtime,
                "kyorux:plugin/response@0.1.0": kyorux_plugin::bindings::kyorux::plugin::response,
                "kyorux:plugin/consumers@0.1.0": kyorux_plugin::bindings::kyorux::plugin::consumers,
                "kyorux:plugin/counters@0.1.0": kyorux_plugin::bindings::kyorux::plugin::counters,
                "kyorux:plugin/http@0.1.0": kyorux_plugin::bindings::kyorux::plugin::http,
            },
        });
        export!(Component);
    }

    use abi::{Batch, Guest, Info, Outcome, Snapshot};

    struct Component;
    struct Fixture;
    std::thread_local! {
        static INSTANCE: Instance<Fixture> = Instance::default();
    }

    impl Guest for Component {
        fn describe() -> Info {
            Info {
                contract: black_box("test-contract:0.1.0")["test-contract:".len()..].into(),
                name: "load-fixture".into(),
                version: "1.0.0".into(),
                priority: 0,
                schema:
                    r#"{"name":"load-fixture","fields":[{"config":{"type":"record","fields":[]}}]}"#
                        .into(),
                plan: INSTANCE.with(Instance::plan),
            }
        }

        fn configure(json: String) -> Result<(), Vec<ConfigError>> {
            INSTANCE.with(|instance| instance.configure(&json))
        }

        fn access(data: Snapshot) -> u64 {
            INSTANCE.with(|instance| instance.access(data))
        }

        fn access_outcome() -> Option<Outcome> {
            INSTANCE.with(Instance::access_outcome)
        }

        fn header_filter() -> Result<Batch, String> {
            INSTANCE.with(Instance::header_filter)
        }
    }

    impl Plugin for Fixture {
        type Config = serde::de::IgnoredAny;

        fn new(_: Self::Config) -> Result<Self, ConfigError> {
            Ok(Self)
        }

        fn plan() -> Plan {
            let rules = match black_box("load-mode:normal") {
                "load-mode:loop__" => loop {
                    std::hint::spin_loop();
                },
                "load-mode:grow__" => {
                    black_box(vec![1_u8; 17 * 1024 * 1024]);
                    Vec::new()
                }
                "load-mode:count_" => vec![Change::ResponseStatus(202); 64],
                "load-mode:text__" => vec![Change::UpstreamPath("a".repeat(64 * 1024 + 1))],
                "load-mode:body__" => vec![Change::UpstreamBody(vec![0; 1024 * 1024 + 1])],
                _ => Vec::new(),
            };
            Plan {
                reads: Vec::new(),
                rules,
            }
        }

        fn access(&self, ctx: &mut Ctx) -> Result<Flow> {
            assert_eq!(ctx.request().method(), "GET");
            Ok(Flow::Continue)
        }

        fn header_filter(&self, ctx: &mut Ctx) -> Result<()> {
            assert_eq!(ctx.response().status(), 200);
            Ok(())
        }
    }
}
