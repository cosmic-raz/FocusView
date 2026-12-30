use crate::{
    catalog,
    registry::{Registration, Registry},
    *,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Management {
    Embedded,
    LifecycleManaged,
}

/// Session-owned catalog. Keeping the registry private prevents callers from
/// bypassing the embedded/managed boundary or advertising a live fake runtime.
pub struct Host {
    registry: Registry,
    registrations: Vec<Registration>,
    managed: BTreeSet<Id>,
    pub diagnostics: Vec<Error>,
}
impl Host {
    pub fn official(
        preferences: &BTreeMap<String, bool>,
        installed: &BTreeSet<Id>,
        managed: BTreeSet<Id>,
    ) -> Result<Self> {
        let registry = Registry::default();
        let mut registrations = Vec::new();
        let descriptors = catalog::official();
        for descriptor in &descriptors {
            let state = if installed.contains(&descriptor.id) {
                State::installed(false)
            } else {
                State::absent()
            };
            registrations.push(registry.register(descriptor.clone(), state)?);
        }
        let mut diagnostics = Vec::new();
        for d in descriptors {
            if installed.contains(&d.id)
                && *preferences.get(d.id.as_str()).unwrap_or(&d.default_enabled)
                && let Err(e) = registry.set_enabled(&d.id, true)
            {
                diagnostics.push(e);
            }
        }
        Ok(Self {
            registry,
            registrations,
            managed,
            diagnostics,
        })
    }
    pub fn snapshots(&self) -> Vec<Snapshot> {
        self.registry.snapshots()
    }
    pub fn get(&self, id: &Id) -> Option<Snapshot> {
        self.registry.get(id)
    }
    pub fn management(&self, id: &Id) -> Result<Management> {
        self.get(id).ok_or(Error::NotFound)?;
        Ok(if self.managed.contains(id) {
            Management::LifecycleManaged
        } else {
            Management::Embedded
        })
    }
    pub fn require_managed(&self, id: &Id) -> Result<()> {
        if self.management(id)? == Management::LifecycleManaged {
            Ok(())
        } else {
            Err(Error::Embedded)
        }
    }
    pub fn set_installed(&self, id: &Id, value: bool) -> Result<()> {
        self.require_managed(id)?;
        self.registry.set_installed(id, value)
    }
    pub fn set_enabled(&self, id: &Id, value: bool) -> Result<()> {
        self.require_managed(id)?;
        self.registry.set_enabled(id, value)
    }
    pub(crate) fn set_runtime(&self, id: &Id, value: RuntimeState) -> Result<()> {
        self.require_managed(id)?;
        self.registry.set_runtime(id, value)
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        while self.registrations.pop().is_some() {}
    }
}
