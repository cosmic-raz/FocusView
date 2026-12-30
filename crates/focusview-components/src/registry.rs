use crate::{lock, *};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};

const MAX_COMPONENTS: usize = 512;
#[derive(Default)]
struct Inner {
    entries: BTreeMap<Id, (u64, Snapshot)>,
    revision: u64,
    next: u64,
}
#[derive(Clone, Default)]
pub struct Registry(Arc<Mutex<Inner>>);

impl Registry {
    pub fn revision(&self) -> u64 {
        lock(&self.0).revision
    }
    pub fn snapshots(&self) -> Vec<Snapshot> {
        lock(&self.0)
            .entries
            .values()
            .map(|(_, s)| s.clone())
            .collect()
    }
    pub fn get(&self, id: &Id) -> Option<Snapshot> {
        lock(&self.0).entries.get(id).map(|(_, s)| s.clone())
    }
    pub fn providers(&self, capability: &Id) -> Vec<Snapshot> {
        self.snapshots()
            .into_iter()
            .filter(|s| s.descriptor.capabilities.contains(capability))
            .collect()
    }
    pub fn register(&self, descriptor: Descriptor, state: State) -> Result<Registration> {
        descriptor.validate()?;
        state.validate()?;
        let mut inner = lock(&self.0);
        if inner.entries.contains_key(&descriptor.id) {
            return Err(Error::Duplicate);
        }
        if inner.entries.len() >= MAX_COMPONENTS {
            return Err(Error::Limit);
        }
        if state.enabled {
            dependencies(&inner, &descriptor)?;
        }
        inner.next += 1;
        let token = inner.next;
        let id = descriptor.id.clone();
        inner
            .entries
            .insert(id.clone(), (token, Snapshot { descriptor, state }));
        inner.revision += 1;
        Ok(Registration {
            owner: Arc::downgrade(&self.0),
            id,
            token,
        })
    }
    fn update(
        &self,
        id: &Id,
        change: impl FnOnce(&Inner, &Snapshot) -> Result<State>,
    ) -> Result<()> {
        let mut inner = lock(&self.0);
        let old = &inner.entries.get(id).ok_or(Error::NotFound)?.1;
        let next = change(&inner, old)?;
        next.validate()?;
        if next != old.state {
            inner.entries.get_mut(id).ok_or(Error::NotFound)?.1.state = next;
            inner.revision += 1;
        }
        Ok(())
    }
    pub fn set_installed(&self, id: &Id, installed: bool) -> Result<()> {
        self.update(id, |inner, old| {
            if old.state.installed == installed {
                return Ok(old.state.clone());
            }
            if installed {
                return Ok(State::installed(false));
            }
            if old.state.enabled || old.state.runtime != RuntimeState::Unloaded {
                return Err(Error::InvalidState);
            }
            no_dependents(inner, id)?;
            Ok(State::absent())
        })
    }
    pub fn set_enabled(&self, id: &Id, enabled: bool) -> Result<()> {
        self.update(id, |inner, old| {
            if old.state.enabled == enabled {
                return Ok(old.state.clone());
            }
            if enabled {
                if !old.state.installed {
                    return Err(Error::InvalidState);
                }
                dependencies(inner, &old.descriptor)?;
            } else {
                if old.state.runtime != RuntimeState::Unloaded {
                    return Err(Error::InvalidState);
                }
                no_dependents(inner, id)?;
            }
            Ok(State::installed(enabled))
        })
    }
    pub fn set_runtime(&self, id: &Id, runtime: RuntimeState) -> Result<()> {
        self.update(id, |_, old| {
            let mut next = old.state.clone();
            next.runtime = runtime.clone();
            next.validate()?;
            if runtime == old.state.runtime || runtime == RuntimeState::Unloaded {
                return Ok(next);
            }
            let allowed = match runtime {
                RuntimeState::Faulted(_) => true,
                RuntimeState::Loading => matches!(
                    old.state.runtime,
                    RuntimeState::Unloaded | RuntimeState::Faulted(_)
                ),
                RuntimeState::Active => {
                    old.descriptor.load_policy == LoadPolicy::LazyInProcess
                        && old.state.runtime == RuntimeState::Loading
                }
                RuntimeState::RunningExternal => {
                    old.descriptor.load_policy == LoadPolicy::OnDemandOutOfProcess
                        && old.state.runtime == RuntimeState::Loading
                }
                RuntimeState::Unloaded => true,
            };
            if allowed {
                Ok(next)
            } else {
                Err(Error::InvalidState)
            }
        })
    }
}
fn dependencies(inner: &Inner, descriptor: &Descriptor) -> Result<()> {
    if descriptor.required.iter().all(|id| {
        inner
            .entries
            .get(id)
            .is_some_and(|(_, s)| s.state.installed && s.state.enabled)
    }) {
        Ok(())
    } else {
        Err(Error::MissingDependency)
    }
}
fn no_dependents(inner: &Inner, id: &Id) -> Result<()> {
    if inner
        .entries
        .values()
        .any(|(_, s)| s.state.enabled && s.descriptor.required.contains(id))
    {
        Err(Error::RequiredByEnabledComponent)
    } else {
        Ok(())
    }
}

/// Identity-bound registration. Dropping an old lease cannot remove a later
/// registration with the same ID. This matches reference disposable ownership.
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
                .is_some_and(|(token, _)| *token == self.token)
            {
                inner.entries.remove(&self.id);
                inner.revision += 1;
            }
        }
    }
}
