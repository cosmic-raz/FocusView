use crate::{actions, catalog, host::Host, lock, *};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, Ordering},
};

/// Approved public service contract, independent of any concrete viewer type.
pub trait FilmstripHost: Send + Sync {
    fn available(&self) -> bool;
    fn toggle(&self, cancel: &Cancellation) -> actions::ActionResult;
    fn release(&self, cancel: &Cancellation) -> Result<()>;
}
#[derive(Default)]
pub struct Services {
    pub filmstrip: Option<Arc<dyn FilmstripHost>>,
}

struct ScopeInner {
    id: Id,
    alive: Arc<AtomicBool>,
    actions: actions::Registry,
    registrations: Mutex<Vec<Weak<Mutex<Option<actions::Registration>>>>>,
    services: Services,
}
#[derive(Clone)]
pub struct Context(Arc<ScopeInner>);
pub struct ContextLease(Context);
impl ContextLease {
    pub fn new(id: Id, actions: actions::Registry, services: Services) -> Self {
        Self(Context(Arc::new(ScopeInner {
            id,
            alive: Arc::new(AtomicBool::new(true)),
            actions,
            registrations: Mutex::new(Vec::new()),
            services,
        })))
    }
    pub fn context(&self) -> &Context {
        &self.0
    }
}
impl Drop for ContextLease {
    fn drop(&mut self) {
        self.0.0.alive.store(false, Ordering::Release);
        for registration in lock(&self.0.0.registrations).drain(..) {
            if let Some(registration) = registration.upgrade() {
                lock(&registration).take();
            }
        }
    }
}
impl Context {
    pub fn id(&self) -> &Id {
        &self.0.id
    }
    pub fn check(&self) -> Result<()> {
        if self.0.alive.load(Ordering::Acquire) {
            Ok(())
        } else {
            Err(Error::ScopeClosed)
        }
    }
    pub fn register(&self, action: Arc<dyn actions::Action>) -> Result<ActionLease> {
        self.check()?;
        if action.descriptor().owner != self.0.id {
            return Err(Error::IdentityMismatch);
        }
        let mut registrations = lock(&self.0.registrations);
        // Scope closure may have won the race after the first fast check.
        // The same lock serializes publication with the lease's revocation.
        self.check()?;
        registrations.retain(|v| v.strong_count() > 0);
        if registrations.len() >= 128 {
            return Err(Error::Limit);
        }
        let guarded = Arc::new(ScopedAction {
            alive: self.0.alive.clone(),
            action,
        });
        let registration = Arc::new(Mutex::new(Some(self.0.actions.register(guarded)?)));
        registrations.push(Arc::downgrade(&registration));
        Ok(ActionLease(registration))
    }
    pub fn filmstrip(&self) -> Result<Arc<dyn FilmstripHost>> {
        self.check()?;
        if self.id().as_str() != catalog::FILMSTRIP {
            return Err(Error::ServiceUnavailable);
        }
        Ok(Arc::new(ScopedFilmstrip {
            alive: self.0.alive.clone(),
            service: self
                .0
                .services
                .filmstrip
                .clone()
                .ok_or(Error::ServiceUnavailable)?,
        }))
    }
}
pub struct ActionLease(Arc<Mutex<Option<actions::Registration>>>);
impl Drop for ActionLease {
    fn drop(&mut self) {
        lock(&self.0).take();
    }
}
struct ScopedAction {
    alive: Arc<AtomicBool>,
    action: Arc<dyn actions::Action>,
}
impl actions::Action for ScopedAction {
    fn descriptor(&self) -> &actions::Descriptor {
        self.action.descriptor()
    }
    fn available(&self) -> bool {
        self.alive.load(Ordering::Acquire) && self.action.available()
    }
    fn execute(
        &self,
        invocation: &actions::Invocation,
        cancel: &Cancellation,
    ) -> actions::ActionResult {
        if !self.alive.load(Ordering::Acquire) {
            return actions::ActionResult::new(actions::Outcome::Unavailable, "scope-closed");
        }
        self.action.execute(invocation, cancel)
    }
}
struct ScopedFilmstrip {
    alive: Arc<AtomicBool>,
    service: Arc<dyn FilmstripHost>,
}
impl FilmstripHost for ScopedFilmstrip {
    fn available(&self) -> bool {
        self.alive.load(Ordering::Acquire) && self.service.available()
    }
    fn toggle(&self, cancel: &Cancellation) -> actions::ActionResult {
        if !self.alive.load(Ordering::Acquire) {
            return actions::ActionResult::new(actions::Outcome::Unavailable, "scope-closed");
        }
        self.service.toggle(cancel)
    }
    fn release(&self, cancel: &Cancellation) -> Result<()> {
        if !self.alive.load(Ordering::Acquire) {
            return Err(Error::ScopeClosed);
        }
        self.service.release(cancel)
    }
}

pub trait Component: Send {
    fn id(&self) -> &Id;
    fn activate(&mut self, context: &Context, cancel: &Cancellation) -> Result<()>;
    fn deactivate(&mut self, cancel: &Cancellation) -> Result<()>;
    fn dispose(&mut self) -> Result<()>;
}
type Factory = Arc<dyn Fn() -> Result<Box<dyn Component>> + Send + Sync>;
type ContextFactory = Box<dyn Fn(&Id) -> Result<ContextLease> + Send>;
#[derive(Default)]
struct Factories {
    entries: BTreeMap<Id, (u64, Factory)>,
    next: u64,
}
pub struct FactoryLease {
    owner: Weak<Mutex<Factories>>,
    id: Id,
    token: u64,
}
impl Drop for FactoryLease {
    fn drop(&mut self) {
        if let Some(owner) = self.owner.upgrade() {
            let mut owner = lock(&owner);
            if owner
                .entries
                .get(&self.id)
                .is_some_and(|(t, _)| *t == self.token)
            {
                owner.entries.remove(&self.id);
            }
        }
    }
}
struct Active {
    component: Box<dyn Component>,
    _context: ContextLease,
}

/// A unique mutable owner serializes lifecycle operations by construction.
/// Factories, callbacks and teardown run without holding registry/factory locks.
pub struct Runtime {
    host: Arc<Host>,
    factories: Arc<Mutex<Factories>>,
    context_factory: ContextFactory,
    active: BTreeMap<Id, Active>,
    closed: bool,
}
impl Runtime {
    pub fn new(
        host: Arc<Host>,
        context_factory: impl Fn(&Id) -> Result<ContextLease> + Send + 'static,
    ) -> Self {
        Self {
            host,
            factories: Arc::default(),
            context_factory: Box::new(context_factory),
            active: BTreeMap::new(),
            closed: false,
        }
    }
    pub fn host(&self) -> &Host {
        &self.host
    }
    pub fn is_active(&self, id: &Id) -> bool {
        self.active.contains_key(id)
    }
    pub fn register_factory(&self, id: Id, factory: Factory) -> Result<FactoryLease> {
        if self.closed {
            return Err(Error::ScopeClosed);
        }
        let mut factories = lock(&self.factories);
        if factories.entries.contains_key(&id) {
            return Err(Error::Duplicate);
        }
        if factories.entries.len() >= 512 {
            return Err(Error::Limit);
        }
        factories.next += 1;
        let token = factories.next;
        factories.entries.insert(id.clone(), (token, factory));
        Ok(FactoryLease {
            owner: Arc::downgrade(&self.factories),
            id,
            token,
        })
    }
    pub fn activate(&mut self, id: &Id, cancel: &Cancellation) -> Result<()> {
        if self.closed {
            return Err(Error::ScopeClosed);
        }
        cancel.check()?;
        if self.is_active(id) {
            return Ok(());
        }
        self.host.require_managed(id)?;
        let snapshot = self.host.get(id).ok_or(Error::NotFound)?;
        if !snapshot.state.installed || !snapshot.state.enabled {
            return Err(Error::Disabled);
        }
        if snapshot.descriptor.load_policy != LoadPolicy::LazyInProcess {
            return Err(Error::UnsupportedLoadPolicy);
        }
        let factory = lock(&self.factories)
            .entries
            .get(id)
            .map(|(_, f)| f.clone())
            .ok_or(Error::FactoryMissing)?;
        self.host.set_runtime(id, RuntimeState::Loading)?;
        let mut component = None;
        let mut lease = None;
        let result = guarded(Error::ActivationFailed, || {
            cancel.check()?;
            let created = factory()?;
            let correct_identity = created.id() == id;
            component = Some(created);
            if !correct_identity {
                return Err(Error::IdentityMismatch);
            }
            let scope = (self.context_factory)(id)?;
            let correct_scope = scope.context().id() == id;
            lease = Some(scope);
            if !correct_scope {
                return Err(Error::IdentityMismatch);
            }
            component
                .as_mut()
                .ok_or(Error::ActivationFailed)?
                .activate(
                    lease.as_ref().ok_or(Error::ActivationFailed)?.context(),
                    cancel,
                )?;
            cancel.check()?;
            self.host.set_runtime(id, RuntimeState::Active)
        });
        if let Err(error) = result {
            if let Some(mut component) = component {
                cleanup(component.as_mut());
            }
            drop(lease);
            let state = if error == Error::Cancelled {
                RuntimeState::Unloaded
            } else {
                RuntimeState::Faulted("activation-failed".into())
            };
            let _ = self.host.set_runtime(id, state);
            return Err(error);
        }
        self.active.insert(
            id.clone(),
            Active {
                component: component.ok_or(Error::ActivationFailed)?,
                _context: lease.ok_or(Error::ActivationFailed)?,
            },
        );
        Ok(())
    }
    pub fn deactivate(&mut self, id: &Id, cancel: &Cancellation) -> Result<()> {
        if self.closed {
            return Err(Error::ScopeClosed);
        }
        cancel.check()?;
        self.host.require_managed(id)?;
        if let Some(active) = self.active.get_mut(id) {
            if let Err(error) = guarded(Error::DeactivationFailed, || {
                active.component.deactivate(cancel)
            }) {
                if error != Error::Cancelled {
                    let _ = self
                        .host
                        .set_runtime(id, RuntimeState::Faulted("deactivation-failed".into()));
                }
                return Err(error);
            }
            if let Err(error) = guarded(Error::DisposalFailed, || active.component.dispose()) {
                let _ = self
                    .host
                    .set_runtime(id, RuntimeState::Faulted("dispose-failed".into()));
                return Err(error);
            }
            self.active.remove(id);
        }
        self.host.set_runtime(id, RuntimeState::Unloaded)
    }
    pub fn shutdown(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        for (id, mut active) in std::mem::take(&mut self.active) {
            cleanup(active.component.as_mut());
            drop(active);
            let _ = self.host.set_runtime(&id, RuntimeState::Unloaded);
        }
        lock(&self.factories).entries.clear();
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        self.shutdown();
    }
}
fn guarded<T>(failure: Error, f: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(Err(failure))
}
fn cleanup(component: &mut dyn Component) {
    let _ = guarded(Error::DeactivationFailed, || {
        component.deactivate(&Cancellation::default())
    });
    let _ = guarded(Error::DisposalFailed, || component.dispose());
}
