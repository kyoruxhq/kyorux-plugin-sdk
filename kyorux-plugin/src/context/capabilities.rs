use std::time::Duration;

use super::{Ctx, Input};
use crate::bindings::kyorux::plugin::{consumers, counters, http, runtime};
use crate::{Consumer, ConsumerKey, HttpError, HttpRequest, HttpResponse, Result};

impl Ctx {
    /// Identity committed by an earlier access handler, without credentials.
    pub fn consumer(&self) -> Option<Consumer> {
        match &self.request.input {
            Input::Test(fields) => fields.consumer.clone(),
            _ => consumers::current(),
        }
    }

    /// Unix time in milliseconds from the gateway.
    pub fn now(&self) -> u64 {
        match &self.request.input {
            Input::Test(fields) => fields.now,
            _ => runtime::now(),
        }
    }

    /// Private bytes for this configured plugin and request, initially empty.
    pub fn state(&self) -> Vec<u8> {
        match &self.request.input {
            Input::Test(fields) => fields.state.clone(),
            _ => runtime::state(),
        }
    }

    /// Replace the bytes, or leave them unchanged on error. Maximum 1 MiB.
    pub fn set_state(&mut self, data: &[u8]) -> Result<()> {
        match &mut self.request.input {
            Input::Test(fields) => {
                if fields.phase == crate::Phase::Log {
                    return Err("log is read-only".into());
                }
                if data.len() > 1024 * 1024 {
                    return Err("state exceeds 1 MiB".into());
                }
                fields.state = data.to_vec();
                Ok(())
            }
            _ => runtime::set_state(data).map_err(Into::into),
        }
    }

    pub fn consumer_by(&self, key: ConsumerKey) -> Option<Consumer> {
        match &self.request.input {
            Input::Test(fields) => fields
                .consumers
                .iter()
                .find(|consumer| match &key {
                    ConsumerKey::Id(id) => &consumer.id == id,
                    ConsumerKey::Username(name) => consumer.username.as_ref() == Some(name),
                    ConsumerKey::CustomId(id) => consumer.custom_id.as_ref() == Some(id),
                })
                .cloned(),
            _ => consumers::lookup(&key),
        }
    }

    /// Stage authentication for a successful access phase.
    pub fn authenticate(&self, consumer: &Consumer) -> Result<()> {
        match &self.request.input {
            Input::Test(fields) => {
                if fields.phase != crate::Phase::Access {
                    return Err("authenticate is available only in access".into());
                }
                if !fields.consumers.iter().any(|c| c.id == consumer.id) {
                    return Err("consumer does not exist".into());
                }
                *fields.authenticated.borrow_mut() = Some(consumer.id.clone());
                Ok(())
            }
            _ => consumers::authenticate(&consumer.id).map_err(Into::into),
        }
    }

    /// Stage removal of incoming identity headers on successful access.
    pub fn clear_identity_headers(&self) -> Result<()> {
        match &self.request.input {
            Input::Test(fields) => {
                if fields.phase != crate::Phase::Access {
                    return Err("clear-identity-headers is available only in access".into());
                }
                fields.clear_identity.set(true);
                Ok(())
            }
            _ => consumers::clear_identity_headers().map_err(Into::into),
        }
    }

    /// Counters are per node and lost on restart. They are shared by all
    /// requests to this configured plugin, with a bounded entry quota.
    /// Give the plugin an explicit id in DB-less kong.yml. Generated IDs
    /// depend on the plugin scope, which can depend on the position of an
    /// unnamed parent. Reordering it can reset or reassign counters.
    pub fn counter<'a>(&'a self, name: &'a str) -> Counter<'a> {
        Counter { ctx: self, name }
    }

    pub fn http(&self) -> Http<'_> {
        Http(self)
    }
}

pub struct Counter<'a> {
    ctx: &'a Ctx,
    name: &'a str,
}

impl Counter<'_> {
    /// Existing entries retain their expiry. A zero TTL means no expiry.
    pub fn incr(&self, key: &str, by: i64, ttl: Duration) -> Result<i64> {
        if self.name.len() + key.len() > 256 {
            return Err("counter name and key exceed 256 bytes".into());
        }
        let ttl_ms = u64::try_from(ttl.as_nanos().div_ceil(1_000_000))
            .map_err(|_| "counter TTL too large")?;
        match &self.ctx.request.input {
            Input::Test(fields) => {
                let mut counters = fields.counters.borrow_mut();
                let now = std::time::Instant::now();
                let entry = counters.entry((self.name.into(), key.into()));
                let expiry = if ttl_ms == 0 {
                    None
                } else {
                    Some(
                        now.checked_add(Duration::from_millis(ttl_ms))
                            .ok_or("counter TTL too large")?,
                    )
                };
                let entry = entry.or_insert((0, expiry));
                if entry.1.is_some_and(|expires| expires <= now) {
                    *entry = (0, expiry);
                }
                entry.0 = entry.0.checked_add(by).ok_or("counter overflow")?;
                Ok(entry.0)
            }
            _ => counters::incr(self.name, key, by, ttl_ms).map_err(Into::into),
        }
    }
    pub fn get(&self, key: &str) -> Result<Option<i64>> {
        if self.name.len() + key.len() > 256 {
            return Err("counter name and key exceed 256 bytes".into());
        }
        match &self.ctx.request.input {
            Input::Test(fields) => Ok(fields
                .counters
                .borrow()
                .get(&(self.name.into(), key.into()))
                .filter(|(_, expiry)| expiry.is_none_or(|t| t > std::time::Instant::now()))
                .map(|(value, _)| *value)),
            _ => counters::get(self.name, key).map_err(Into::into),
        }
    }
}

pub struct Http<'a>(&'a Ctx);
impl Http<'_> {
    /// Access only. Returns redirect responses without following them.
    pub fn send(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
        match &self.0.request.input {
            Input::Test(fields) => {
                if fields.phase != crate::Phase::Access {
                    return Err(HttpError::Unavailable);
                }
                fields.http_requests.borrow_mut().push(request);
                fields
                    .http_responses
                    .borrow_mut()
                    .pop_front()
                    .unwrap_or(Err(HttpError::Unavailable))
            }
            _ => http::send(&request),
        }
    }
}
