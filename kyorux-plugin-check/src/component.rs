//! Typed contract checks. The caller supplies the linker and a fresh, limited store.
use crate::{
    CONTRACT, LoadError,
    rules::{self, StaticRules},
    valid_name, validate_schema,
};
use http::HeaderName;
use serde_json::Value;
use std::{
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};
use wasmtime::{
    Config, Engine, Inlining, ResourceLimiter, Store, Trap,
    component::{
        Component, ComponentNamedList, Instance, InstancePre, Lift, Lower, TypedFunc,
        types::ComponentItem,
    },
};

pub mod bindings {
    wasmtime::component::bindgen!({
        path: "../wit",
        world: "plugin",
        imports: { default: trappable },
    });
}

pub use bindings::kyorux::plugin::{
    consumers, counters, http as outbound_http, request, response, runtime, types,
};
use types::{Batch, ConfigError, Info, LogInfo, Outcome, Plan, Read, Snapshot};

// Each tick wakes a thread, which on a small virtual machine costs far more
// than the tick itself. 5 ms took 1.3% of a saturated CPU.
const EPOCH_PERIOD: Duration = Duration::from_millis(10);
static EPOCH: AtomicU64 = AtomicU64::new(0);

pub fn epoch() -> u64 {
    EPOCH.load(Ordering::Relaxed)
}

pub fn cpu_ticks(cpu: Duration) -> u64 {
    let ticks = cpu.as_nanos().div_ceil(EPOCH_PERIOD.as_nanos());
    ticks.min(u128::from(u64::MAX / 2)) as u64 + 1
}

pub use crate::validation::{MAX_BODY_BYTES, MAX_CHANGE_STRINGS, MAX_CHANGES};
/// Static rules share the word that access returns with the outcome flag.
pub const MAX_RULES: usize = 63;

/// Per-instance guest memory and phase time budgets, and the per-plugin pool size.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub memory: usize,
    pub cpu: Duration,
    pub instances: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            memory: 16 * 1024 * 1024,
            cpu: Duration::from_millis(50),
            instances: 128,
        }
    }
}

impl LoadError {
    pub fn wasmtime(operation: &str, error: wasmtime::Error) -> Self {
        if error.downcast_ref::<Trap>() == Some(&Trap::Interrupt) {
            return Self::new(format!("{operation} timed out"));
        }
        let detail = error
            .chain()
            .map(|cause| {
                cause
                    .to_string()
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .trim_end_matches(':')
                    .to_owned()
            })
            .collect::<Vec<_>>()
            .join(": ");
        Self::new(format!("{operation}: {detail}"))
    }
}

pub type BodyFilterResult = Result<(Batch, Option<Vec<u8>>), String>;

pub struct Description {
    pub info: Info,
    pub schema: Value,
    pub phases: Phases,
    pub reads: Vec<DeclaredRead>,
    pub rules: StaticRules,
    pub request_body: bool,
    pub response_headers: bool,
    pub entity_names: bool,
    pub counter_import: bool,
    pub consumer_import: bool,
    pub state_import: bool,
    pub capture_import: bool,
    pub outbound_http: bool,
}

pub fn describe<T: 'static>(
    pre: &InstancePre<T>,
    mut store: Store<T>,
    limits: &Limits,
) -> Result<Description, LoadError> {
    let component = pre.component();
    let engine = component.engine();
    start_phase(&mut store, limits);
    let instance = finish_phase("component instantiation", pre.instantiate(&mut store))?;
    let describe = typed::<(), (Info,)>(&instance, &mut store, "describe")?;
    start_phase(&mut store, limits);
    let (mut info,) = finish_phase("describe", describe.call(&mut store, ()))?;
    check_contract(&info.contract)?;
    typed::<(&str,), (Result<(), Vec<ConfigError>>,)>(&instance, &mut store, "configure")?;
    let mut phases = Phases::default();
    let mut outcome = false;
    let kind = component.component_type();
    for (name, _) in kind.exports(engine) {
        match name {
            "describe" | "configure" => {}
            "access" => {
                phases.access = true;
                typed::<(Snapshot,), (u64,)>(&instance, &mut store, name)?;
            }
            "access-outcome" => {
                outcome = true;
                typed::<(), (Option<Outcome>,)>(&instance, &mut store, name)?;
            }
            "header-filter" => {
                phases.header_filter = true;
                typed::<(), (Result<Batch, String>,)>(&instance, &mut store, name)?;
            }
            "body-filter" => {
                phases.body_filter = true;
                typed::<(&[u8], bool), (BodyFilterResult,)>(&instance, &mut store, name)?;
            }
            "log" => {
                phases.log = true;
                typed::<(LogInfo,), ()>(&instance, &mut store, name)?;
            }
            _ => {
                return Err(LoadError::new(format!(
                    "unsupported component export {name:?}"
                )));
            }
        }
    }

    if phases.access != outcome {
        return Err(LoadError::new(
            "access and access-outcome must be exported together",
        ));
    }

    if !valid_name(&info.name) {
        return Err(LoadError::new(format!(
            "invalid plugin name {:?}",
            info.name
        )));
    }
    let mut parts = info.version.split('.');
    if !(0..3).all(|_| {
        parts
            .next()
            .is_some_and(|s| s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u32>().is_ok())
    }) || parts.next().is_some()
    {
        return Err(LoadError::new(format!(
            "invalid plugin version {:?}, expected x.y.z",
            info.version
        )));
    }
    let schema = validate_schema(&info.name, &info.schema)?;
    let Plan { reads, rules } = std::mem::replace(
        &mut info.plan,
        Plan {
            reads: Vec::new(),
            rules: Vec::new(),
        },
    );
    let import = |interface: &str, function: &str| {
        let interface = format!("kyorux:plugin/{interface}");
        let versioned = format!("{interface}@{CONTRACT}");
        kind.imports(engine).any(|(name, item)| {
            (name.split('@').next() == Some(interface.as_str()) || item.is_implements(&versioned))
                && matches!(item.ty, ComponentItem::ComponentInstance(instance)
                        if instance.get_export(engine, function).is_some())
        })
    };
    let request_body = reads.iter().any(|r| matches!(r, Read::Body)) || import("request", "body");
    let entity_names = reads
        .iter()
        .any(|r| matches!(r, Read::RouteName | Read::ServiceName))
        || import("request", "route-name")
        || import("request", "service-name");
    let response_headers = import("response", "header")
        || import("response", "headers")
        || import("response", "all-headers");
    let counter_import = import("counters", "incr") || import("counters", "get");

    Ok(Description {
        outbound_http: import("http", "send"),
        counter_import,
        state_import: import("runtime", "state") || import("runtime", "set-state"),
        capture_import: import("request", "uri-captures"),
        consumer_import: import("consumers", "current")
            || import("consumers", "lookup")
            || import("consumers", "authenticate"),
        info,
        schema,
        phases,
        reads: reads
            .into_iter()
            .map(DeclaredRead::new)
            .collect::<Result<_, _>>()?,
        rules: rules::parse_rules(rules)?,
        request_body,
        response_headers,
        entity_names,
    })
}

pub fn typed<P, R>(
    instance: &Instance,
    store: &mut Store<impl Sized>,
    name: &str,
) -> Result<TypedFunc<P, R>, LoadError>
where
    P: ComponentNamedList + Lower,
    R: ComponentNamedList + Lift,
{
    instance
        .get_typed_func(store, name)
        .map_err(|error| LoadError::wasmtime(&format!("invalid {name:?} export"), error))
}

pub fn engine() -> Result<Engine, LoadError> {
    static ENGINE: OnceLock<Result<Engine, LoadError>> = OnceLock::new();
    ENGINE
        .get_or_init(|| {
            let engine = Engine::new(
                Config::new()
                    .wasm_component_model(true)
                    .epoch_interruption(true)
                    .compiler_inlining(Inlining::No),
            )
            .map_err(|error| LoadError::wasmtime("could not initialize Wasmtime", error))?;
            let clock = engine.clone();
            thread::Builder::new()
                .name("wasm-epoch".into())
                .spawn(move || {
                    loop {
                        thread::sleep(EPOCH_PERIOD);
                        EPOCH.fetch_add(1, Ordering::Relaxed);
                        clock.increment_epoch();
                    }
                })
                .map_err(|error| {
                    LoadError::new(format!("could not start the epoch clock: {error}"))
                })?;

            Ok(engine)
        })
        .clone()
}

pub fn compile(engine: &Engine, bytes: &[u8]) -> Result<Component, LoadError> {
    let component = thread::scope(|scope| {
        thread::Builder::new()
            .name("wasm-compile".into())
            .spawn_scoped(scope, || Component::new(engine, bytes))
            .map_err(|error| {
                LoadError::new(format!("could not start component compiler: {error}"))
            })?
            .join()
            .map_err(|_| LoadError::new("component compiler thread panicked"))?
            .map_err(|error| LoadError::wasmtime("invalid WebAssembly component", error))
    })?;
    let kind = component.component_type();
    for (name, item) in kind.imports(engine).chain(kind.exports(engine)) {
        for name in [Some(name), item.implements].into_iter().flatten() {
            if let Some((_, version)) = name
                .strip_prefix("kyorux:plugin/")
                .and_then(|interface| interface.rsplit_once('@'))
            {
                check_contract(version)?;
            }
        }
    }

    for (name, _) in kind.imports(engine) {
        if !matches!(
            name,
            "kyorux:plugin/request@0.1.0"
                | "kyorux:plugin/response@0.1.0"
                | "kyorux:plugin/types@0.1.0"
                | "kyorux:plugin/consumers@0.1.0"
                | "kyorux:plugin/counters@0.1.0"
                | "kyorux:plugin/http@0.1.0"
                | "kyorux:plugin/runtime@0.1.0"
        ) {
            return Err(LoadError::new(format!(
                "unsupported component import {name:?}"
            )));
        }
    }

    Ok(component)
}

fn check_contract(built: &str) -> Result<(), LoadError> {
    if built == CONTRACT {
        return Ok(());
    }
    let built: String = built
        .chars()
        .flat_map(char::escape_debug)
        .take(128)
        .collect();
    Err(LoadError::new(format!(
        "built for contract {built}, this gateway supports {CONTRACT}, rebuild the plugin"
    )))
}

#[derive(Default)]
pub struct Phases {
    pub access: bool,
    pub header_filter: bool,
    pub body_filter: bool,
    pub log: bool,
}

pub enum DeclaredRead {
    Header(HeaderName),
    Field(Read),
}

impl DeclaredRead {
    fn new(read: Read) -> Result<Self, LoadError> {
        match read {
            Read::Header(name) => HeaderName::from_bytes(name.as_bytes())
                .map(Self::Header)
                .map_err(|_| LoadError::new(format!("invalid declared header name {name:?}"))),
            read => Ok(Self::Field(read)),
        }
    }
}

impl Limits {
    pub fn validate(&self) -> Result<(), LoadError> {
        for (limit, zero) in [
            ("memory", self.memory == 0),
            ("cpu", self.cpu.is_zero()),
            ("instances", self.instances == 0),
        ] {
            if zero {
                return Err(LoadError::new(format!(
                    "{limit} limit must be greater than zero"
                )));
            }
        }
        Ok(())
    }
}

pub fn limited_store<T: 'static>(
    engine: &Engine,
    limits: &Limits,
    init: impl FnOnce(MemoryBudget) -> T,
    budget: fn(&mut T) -> &mut MemoryBudget,
) -> Store<T> {
    let mut store = Store::new(
        engine,
        init(MemoryBudget {
            remaining: limits.memory,
        }),
    );
    store.limiter(move |state| budget(state));
    // Bound canonical ABI lifting even when many return values alias the same
    // guest allocation. This is separate from Wasm execution fuel.
    store.set_hostcall_fuel(4 * MAX_BODY_BYTES);
    store
}

pub fn start_phase(store: &mut Store<impl Sized>, limits: &Limits) {
    set_cpu_deadline(store, limits.cpu);
}

pub fn set_cpu_deadline(mut store: impl wasmtime::AsContextMut, cpu: Duration) {
    // A tick can arrive immediately after the deadline is set. Round up
    // and leave one tick of slack.
    store.as_context_mut().set_epoch_deadline(cpu_ticks(cpu));
}

pub fn finish_phase<T>(phase: &str, result: wasmtime::Result<T>) -> Result<T, LoadError> {
    result.map_err(|error| LoadError::wasmtime(phase, error))
}

pub struct MemoryBudget {
    remaining: usize,
}

impl ResourceLimiter for MemoryBudget {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        self.charge("memory", current, desired, maximum, 1)
    }

    fn table_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        self.charge(
            "table memory",
            current,
            desired,
            maximum,
            size_of::<usize>(),
        )
    }

    fn memory_grow_failed(&mut self, error: wasmtime::Error) -> wasmtime::Result<()> {
        Err(error.context("guest memory growth failed"))
    }

    fn table_grow_failed(&mut self, error: wasmtime::Error) -> wasmtime::Result<()> {
        Err(error.context("guest table growth failed"))
    }
}

impl MemoryBudget {
    fn charge(
        &mut self,
        item: &str,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
        element_size: usize,
    ) -> wasmtime::Result<bool> {
        let bytes = desired.saturating_sub(current).saturating_mul(element_size);
        let Some(remaining) = self.remaining.checked_sub(bytes) else {
            return Err(wasmtime::format_err!("guest {item} limit exceeded"));
        };
        if maximum.is_some_and(|maximum| desired > maximum) {
            return Ok(false);
        }
        self.remaining = remaining;
        Ok(true)
    }
}
