//! Implementation support for the attribute macro.
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::bindings::kyorux::plugin::types::{Batch, Outcome, Snapshot};
use crate::{ConfigError, Ctx, Flow, LogInfo, Plan, Plugin, Result};
pub use wit_bindgen;

pub struct Instance<P> {
    plan: Rc<Plan>,
    configured: RefCell<Option<P>>,
    last_id: Cell<u64>,
    outcome: RefCell<Option<Outcome>>,
}

const OUTCOME: u64 = 1 << 63;

impl<P: Plugin> Default for Instance<P> {
    fn default() -> Self {
        Self {
            plan: Rc::new(P::plan()),
            configured: RefCell::new(None),
            last_id: Cell::new(0),
            outcome: RefCell::new(None),
        }
    }
}

impl<P: Plugin> Instance<P> {
    pub fn plan(&self) -> Plan {
        (*self.plan).clone()
    }

    pub fn configure(&self, json: &str) -> Result<(), Vec<ConfigError>> {
        let mut slot = self.configured.borrow_mut();
        *slot = None;
        let config = serde_json::from_str(json).map_err(|error| {
            vec![ConfigError {
                path: "config".into(),
                message: error.to_string(),
            }]
        })?;
        *slot = Some(P::new(config).map_err(|error| vec![error])?);
        Ok(())
    }

    fn run<T>(
        &self,
        snapshot: Option<Snapshot>,
        phase: impl FnOnce(&P, &mut Ctx) -> Result<T>,
    ) -> Result<(Batch, T), String> {
        let plugin = self.configured.borrow();
        let plugin = plugin.as_ref().ok_or("plugin not configured")?;
        let mut ctx = Ctx::new(self.plan.clone(), snapshot);
        let value = phase(plugin, &mut ctx).map_err(|e| e.0)?;
        Ok((ctx.finish(), value))
    }

    pub fn access(&self, data: Snapshot) -> u64 {
        self.outcome.take();
        let result = self.run(Some(data), P::access);
        if let Ok((batch, Flow::Continue)) = &result
            && batch.changes.is_empty()
        {
            return batch.mask;
        }
        let id = self.last_id.get() + 1;
        self.last_id.set(id);
        self.outcome.replace(Some(Outcome { id, result }));
        OUTCOME | id
    }

    pub fn access_outcome(&self) -> Option<Outcome> {
        self.outcome.take()
    }

    pub fn header_filter(&self) -> Result<Batch, String> {
        self.run(None, P::header_filter).map(|(batch, ())| batch)
    }

    pub fn body_filter(&self, chunk: &[u8], eof: bool) -> Result<(Batch, Option<Vec<u8>>), String> {
        self.run(None, |plugin, ctx| plugin.body_filter(ctx, chunk, eof))
    }

    pub fn log(&self, info: &LogInfo) {
        let plugin = self.configured.borrow();
        plugin
            .as_ref()
            .expect("plugin not configured")
            .log(&Ctx::for_log(self.plan.clone()), info);
    }
}
