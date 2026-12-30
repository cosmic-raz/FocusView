use crate::{Cancellation, Error, Id, Result, lock};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, Weak};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk {
    Safe,
    Reversible,
    FilesystemChange,
    DestructiveRecoverable,
    Destructive,
    ExternalSideEffect,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParameterType {
    String,
    Boolean,
    Integer,
    Number,
    Enum(Vec<String>),
    Path,
    NormalizedCoordinate,
    Json,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parameter {
    pub name: String,
    pub kind: ParameterType,
    pub required: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Descriptor {
    pub id: Id,
    pub name: String,
    pub category: String,
    pub owner: Id,
    pub risk: Risk,
    pub parameters: Vec<Parameter>,
}
impl Descriptor {
    pub fn validate(&self) -> Result<()> {
        if [&self.name, &self.category]
            .iter()
            .any(|v| v.is_empty() || v.trim() != v.as_str() || v.len() > 1024)
            || self.parameters.len() > 32
        {
            return Err(Error::InvalidDescriptor);
        }
        let mut seen = BTreeSet::new();
        for p in &self.parameters {
            if p.name.is_empty()
                || p.name.trim() != p.name
                || p.name.len() > 64
                || !seen.insert(&p.name)
            {
                return Err(Error::InvalidDescriptor);
            }
            if let ParameterType::Enum(values) = &p.kind
                && (values.is_empty()
                    || values.len() > 128
                    || values
                        .iter()
                        .any(|v| v.is_empty() || v.trim() != v || v.len() > 1024))
            {
                return Err(Error::InvalidDescriptor);
            }
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Internal,
    UserInterface,
    Keyboard,
    CommandPalette,
    Agent,
    Plugin,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Invocation {
    pub id: Id,
    pub source: Source,
    pub arguments: BTreeMap<String, Value>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Succeeded,
    Unavailable,
    InvalidArguments,
    Denied,
    Cancelled,
    Failed,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ActionResult {
    pub outcome: Outcome,
    pub code: &'static str,
    pub output: Option<Value>,
}
impl ActionResult {
    pub fn success() -> Self {
        Self::new(Outcome::Succeeded, "succeeded")
    }
    pub fn new(outcome: Outcome, code: &'static str) -> Self {
        Self {
            outcome,
            code,
            output: None,
        }
    }
}
pub trait Action: Send + Sync {
    fn descriptor(&self) -> &Descriptor;
    fn available(&self) -> bool;
    fn execute(&self, invocation: &Invocation, cancel: &Cancellation) -> ActionResult;
}
pub trait Policy {
    fn authorize(
        &self,
        descriptor: &Descriptor,
        invocation: &Invocation,
        cancel: &Cancellation,
    ) -> bool;
}
pub struct DefaultPolicy;
impl Policy for DefaultPolicy {
    fn authorize(&self, d: &Descriptor, _: &Invocation, _: &Cancellation) -> bool {
        matches!(d.risk, Risk::Safe | Risk::Reversible)
    }
}
struct Entry {
    token: u64,
    descriptor: Descriptor,
    action: Arc<dyn Action>,
}
#[derive(Default)]
struct Inner {
    entries: BTreeMap<Id, Entry>,
    next: u64,
}
#[derive(Clone, Default)]
pub struct Registry(Arc<Mutex<Inner>>);
impl Registry {
    pub fn register(&self, action: Arc<dyn Action>) -> Result<Registration> {
        let descriptor = action.descriptor().clone();
        descriptor.validate()?;
        let mut inner = lock(&self.0);
        if inner.entries.contains_key(&descriptor.id) {
            return Err(Error::Duplicate);
        }
        if inner.entries.len() >= 2048 {
            return Err(Error::Limit);
        }
        inner.next += 1;
        let token = inner.next;
        let id = descriptor.id.clone();
        inner.entries.insert(
            id.clone(),
            Entry {
                token,
                descriptor,
                action,
            },
        );
        Ok(Registration {
            owner: Arc::downgrade(&self.0),
            id,
            token,
        })
    }
    pub fn descriptors(&self) -> Vec<Descriptor> {
        lock(&self.0)
            .entries
            .values()
            .map(|v| v.descriptor.clone())
            .collect()
    }
    pub fn execute(
        &self,
        invocation: &Invocation,
        policy: &dyn Policy,
        cancel: &Cancellation,
    ) -> ActionResult {
        use Outcome::*;
        let cancelled = || ActionResult::new(Cancelled, "action-cancelled");
        if cancel.is_cancelled() {
            return cancelled();
        }
        let entry = lock(&self.0)
            .entries
            .get(&invocation.id)
            .map(|e| (e.descriptor.clone(), e.action.clone()));
        let Some((descriptor, action)) = entry else {
            return ActionResult::new(Unavailable, "action-not-registered");
        };
        let attempt = catch_unwind(AssertUnwindSafe(|| {
            if action.descriptor() != &descriptor {
                return ActionResult::new(Failed, "action-identity-mismatch");
            }
            if !action.available() {
                return ActionResult::new(Unavailable, "action-unavailable");
            }
            if let Err(code) = validate_arguments(&descriptor, invocation) {
                return ActionResult::new(InvalidArguments, code);
            }
            if !policy.authorize(&descriptor, invocation, cancel) {
                return if cancel.is_cancelled() {
                    cancelled()
                } else {
                    ActionResult::new(Denied, "authorization-required")
                };
            }
            if cancel.is_cancelled() {
                return cancelled();
            }
            action.execute(invocation, cancel)
        }));
        attempt.unwrap_or_else(|_| ActionResult::new(Failed, "action-execution-failed"))
    }
}
pub fn validate_arguments(
    descriptor: &Descriptor,
    invocation: &Invocation,
) -> std::result::Result<(), &'static str> {
    if invocation.arguments.len() > 32
        || serde_json::to_vec(&invocation.arguments).map_or(true, |b| b.len() > 64 * 1024)
    {
        return Err("argument-limit");
    }
    for (name, value) in &invocation.arguments {
        let Some(p) = descriptor.parameters.iter().find(|p| &p.name == name) else {
            return Err("unknown-argument");
        };
        let valid = match &p.kind {
            ParameterType::String | ParameterType::Path => value.is_string(),
            ParameterType::Boolean => value.is_boolean(),
            ParameterType::Integer => value.as_i64().is_some(),
            ParameterType::Number => value.as_f64().is_some_and(f64::is_finite),
            ParameterType::NormalizedCoordinate => value
                .as_f64()
                .is_some_and(|v| v.is_finite() && (0.0..=1.0).contains(&v)),
            ParameterType::Enum(values) => value
                .as_str()
                .is_some_and(|v| values.iter().any(|s| s == v)),
            ParameterType::Json => true,
        };
        if !valid {
            return Err("invalid-argument");
        }
    }
    if descriptor
        .parameters
        .iter()
        .any(|p| p.required && !invocation.arguments.contains_key(&p.name))
    {
        return Err("missing-required-argument");
    }
    Ok(())
}
pub struct Registration {
    owner: Weak<Mutex<Inner>>,
    id: Id,
    token: u64,
}
impl Drop for Registration {
    fn drop(&mut self) {
        if let Some(owner) = self.owner.upgrade() {
            let mut inner = lock(&owner);
            if inner
                .entries
                .get(&self.id)
                .is_some_and(|e| e.token == self.token)
            {
                inner.entries.remove(&self.id);
            }
        }
    }
}
