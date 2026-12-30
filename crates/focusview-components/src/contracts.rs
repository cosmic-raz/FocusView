use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Id(String);

impl Id {
    pub fn new(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        let edge = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
        if !(3..=128).contains(&value.len())
            || !value.bytes().next().is_some_and(edge)
            || !value.bytes().last().is_some_and(edge)
            || !value.bytes().all(|c| edge(c) || b".-_".contains(&c))
            || !value.contains('.')
            || value.contains("..")
        {
            return Err(Error::InvalidIdentifier);
        }
        Ok(Self(value))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for Id {
    type Error = Error;
    fn try_from(v: String) -> Result<Self> {
        Self::new(v)
    }
}
impl From<Id> for String {
    fn from(v: Id) -> Self {
        v.0
    }
}
impl std::fmt::Display for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidIdentifier,
    InvalidDescriptor,
    InvalidState,
    Duplicate,
    NotFound,
    MissingDependency,
    RequiredByEnabledComponent,
    Embedded,
    Disabled,
    UnsupportedLoadPolicy,
    FactoryMissing,
    IdentityMismatch,
    Cancelled,
    ActivationFailed,
    DeactivationFailed,
    DisposalFailed,
    ScopeClosed,
    ServiceUnavailable,
    Limit,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Official,
    External,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadPolicy {
    LazyInProcess,
    OnDemandOutOfProcess,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Descriptor {
    pub id: Id,
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub kind: Kind,
    pub load_policy: LoadPolicy,
    pub default_enabled: bool,
    pub capabilities: Vec<Id>,
    pub required: Vec<Id>,
    pub optional: Vec<Id>,
}
impl Descriptor {
    pub fn validate(&self) -> Result<()> {
        let text = |v: &str| !v.is_empty() && v.trim() == v && v.len() <= 1024;
        if !text(&self.name)
            || !text(&self.publisher)
            || !text(&self.version)
            || self.capabilities.len() > 128
            || self.required.len() > 128
            || self.optional.len() > 128
        {
            return Err(Error::InvalidDescriptor);
        }
        for values in [&self.capabilities, &self.required, &self.optional] {
            if values.iter().collect::<BTreeSet<_>>().len() != values.len() {
                return Err(Error::InvalidDescriptor);
            }
        }
        if self.required.contains(&self.id)
            || self.optional.contains(&self.id)
            || self.required.iter().any(|id| self.optional.contains(id))
        {
            return Err(Error::InvalidDescriptor);
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeState {
    Unloaded,
    Loading,
    Active,
    RunningExternal,
    Faulted(String),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub installed: bool,
    pub enabled: bool,
    pub runtime: RuntimeState,
}
impl State {
    pub fn installed(enabled: bool) -> Self {
        Self {
            installed: true,
            enabled,
            runtime: RuntimeState::Unloaded,
        }
    }
    pub fn absent() -> Self {
        Self {
            installed: false,
            enabled: false,
            runtime: RuntimeState::Unloaded,
        }
    }
    pub fn validate(&self) -> Result<()> {
        if (!self.installed && self.enabled)
            || ((!self.installed || !self.enabled) && self.runtime != RuntimeState::Unloaded)
            || matches!(&self.runtime, RuntimeState::Faulted(v) if v.trim() != v || v.is_empty() || v.len() > 128)
        {
            return Err(Error::InvalidState);
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub descriptor: Descriptor,
    pub state: State,
}

/// Cooperative token shared by runtime adapters and explicit jobs. Cloning does
/// not spawn anything. Cancellation is sticky for one operation only.
#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);
impl Cancellation {
    /// Borrowed read flag for existing bounded raster/codec adapters. Consumers
    /// must only load this flag; operation owners cancel through `cancel`.
    pub fn flag(&self) -> &AtomicBool {
        &self.0
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }
}
