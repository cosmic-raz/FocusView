use focusview_components::{
    actions as a, catalog,
    host::{Host, Management},
    registry::Registry,
    runtime::*,
    *,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

fn id(v: &str) -> Id {
    Id::new(v).unwrap()
}
fn descriptor(name: &str) -> Descriptor {
    Descriptor {
        id: id(name),
        name: name.into(),
        publisher: "test".into(),
        version: "1".into(),
        kind: Kind::Official,
        load_policy: LoadPolicy::LazyInProcess,
        default_enabled: false,
        capabilities: vec![id("test.capability")],
        required: vec![],
        optional: vec![],
    }
}
fn host() -> Arc<Host> {
    let installed: BTreeSet<_> = catalog::official().into_iter().map(|d| d.id).collect();
    Arc::new(
        Host::official(
            &BTreeMap::new(),
            &installed,
            [id(catalog::FILMSTRIP), id(catalog::LOCAL_INTELLIGENCE)].into(),
        )
        .unwrap(),
    )
}
#[test]
fn identifiers_and_descriptors_reject_ambiguous_input() {
    for value in [
        "", "xx", "name", " x.y", "x.y ", "X.y", ".abc", "abc.", "a..b", "a/b", "a.é", "a\0.b",
    ] {
        assert!(Id::new(value).is_err(), "{value:?}");
    }
    for value in [
        "a.b",
        "a.-_b",
        "foo.bar-1",
        &format!("a.{}", "b".repeat(126)),
    ] {
        assert!(Id::new(value).is_ok());
    }
    assert!(Id::new(format!("a.{}", "b".repeat(127))).is_err());
    assert!(serde_json::from_str::<Id>("\"Invalid.id\"").is_err());
    let mut d = descriptor("test.one");
    d.required.push(d.id.clone());
    assert_eq!(d.validate(), Err(Error::InvalidDescriptor));
    d.required = vec![id("test.other")];
    d.optional = d.required.clone();
    assert_eq!(d.validate(), Err(Error::InvalidDescriptor));
    d.optional.clear();
    d.capabilities.push(d.capabilities[0].clone());
    assert_eq!(d.validate(), Err(Error::InvalidDescriptor));
}
#[test]
fn dependency_graph_enablement_and_registration_lifetime() {
    let r = Registry::default();
    let mut child = descriptor("test.child");
    child.required.push(id("test.parent"));
    assert_eq!(
        r.register(child.clone(), State::installed(true)).err(),
        Some(Error::MissingDependency)
    );
    let parent = r
        .register(descriptor("test.parent"), State::installed(true))
        .unwrap();
    let child_lease = r.register(child.clone(), State::installed(true)).unwrap();
    assert_eq!(
        r.register(child, State::installed(false)).err(),
        Some(Error::Duplicate)
    );
    assert_eq!(
        r.set_enabled(&id("test.parent"), false),
        Err(Error::RequiredByEnabledComponent)
    );
    assert_eq!(r.providers(&id("test.capability")).len(), 2);
    let revision = r.revision();
    r.set_enabled(&id("test.parent"), true).unwrap();
    assert_eq!(r.revision(), revision);
    drop(child_lease);
    r.set_enabled(&id("test.parent"), false).unwrap();
    r.set_installed(&id("test.parent"), false).unwrap();
    assert_eq!(
        r.set_enabled(&id("test.parent"), true),
        Err(Error::InvalidState)
    );
    drop(parent);
    assert!(r.snapshots().is_empty());
}
#[test]
fn mutually_required_components_cannot_bootstrap_enabled() {
    let r = Registry::default();
    let mut one = descriptor("test.one");
    one.required.push(id("test.two"));
    let mut two = descriptor("test.two");
    two.required.push(id("test.one"));
    let _one = r.register(one, State::installed(false)).unwrap();
    let _two = r.register(two, State::installed(false)).unwrap();
    for name in ["test.one", "test.two"] {
        assert_eq!(
            r.set_enabled(&id(name), true),
            Err(Error::MissingDependency)
        );
    }
}
#[test]
fn registry_runtime_states_enforce_load_policy_and_fault_shape() {
    let r = Registry::default();
    let component = id("test.one");
    let _lease = r
        .register(descriptor("test.one"), State::installed(true))
        .unwrap();
    assert_eq!(
        r.set_runtime(&component, RuntimeState::Active),
        Err(Error::InvalidState)
    );
    r.set_runtime(&component, RuntimeState::Loading).unwrap();
    assert_eq!(
        r.set_runtime(&component, RuntimeState::RunningExternal),
        Err(Error::InvalidState)
    );
    r.set_runtime(&component, RuntimeState::Active).unwrap();
    assert_eq!(r.set_enabled(&component, false), Err(Error::InvalidState));
    assert_eq!(r.set_installed(&component, false), Err(Error::InvalidState));
    assert_eq!(
        r.set_runtime(&component, RuntimeState::Faulted(" ".into())),
        Err(Error::InvalidState)
    );
    r.set_runtime(&component, RuntimeState::Faulted("recoverable".into()))
        .unwrap();
    r.set_runtime(&component, RuntimeState::Loading).unwrap();
    r.set_runtime(&component, RuntimeState::Unloaded).unwrap();
    r.set_enabled(&component, false).unwrap();
    assert_eq!(
        r.set_runtime(&component, RuntimeState::Loading),
        Err(Error::InvalidState)
    );
}
#[test]
fn host_preferences_never_imply_installation_or_management() {
    let preferences = BTreeMap::from([
        (catalog::FILMSTRIP.into(), true),
        (catalog::AGENT.into(), true),
    ]);
    let h = Host::official(
        &preferences,
        &BTreeSet::new(),
        [id(catalog::FILMSTRIP)].into(),
    )
    .unwrap();
    assert!(h.snapshots().iter().all(|s| s.state == State::absent()));
    assert_eq!(h.management(&id(catalog::AGENT)), Ok(Management::Embedded));
    assert_eq!(
        h.set_enabled(&id(catalog::AGENT), true),
        Err(Error::Embedded)
    );
    h.set_installed(&id(catalog::FILMSTRIP), true).unwrap();
    assert!(!h.get(&id(catalog::FILMSTRIP)).unwrap().state.enabled);
    h.set_enabled(&id(catalog::FILMSTRIP), true).unwrap();
    let source: BTreeMap<_, _> = (0..600)
        .map(|v| (format!("test.item{v:03}"), true))
        .chain([(" Invalid ".into(), true)])
        .collect();
    let normalized = catalog::normalize_preferences(&source);
    assert_eq!(normalized.len(), 512);
    assert!(!normalized.contains_key("Invalid"));
}

struct TestAction {
    descriptor: a::Descriptor,
    count: Arc<AtomicUsize>,
    panic: bool,
}
impl a::Action for TestAction {
    fn descriptor(&self) -> &a::Descriptor {
        &self.descriptor
    }
    fn available(&self) -> bool {
        true
    }
    fn execute(&self, _: &a::Invocation, _: &Cancellation) -> a::ActionResult {
        assert!(!self.panic, "test action failure");
        self.count.fetch_add(1, Ordering::SeqCst);
        a::ActionResult::success()
    }
}
fn action(owner: &str, name: &str, risk: a::Risk, count: &Arc<AtomicUsize>) -> Arc<TestAction> {
    Arc::new(TestAction {
        descriptor: a::Descriptor {
            id: id(name),
            name: "Test".into(),
            category: "Test".into(),
            owner: id(owner),
            risk,
            parameters: vec![],
        },
        count: count.clone(),
        panic: false,
    })
}
fn invocation(name: &str) -> a::Invocation {
    a::Invocation {
        id: id(name),
        source: a::Source::Agent,
        arguments: BTreeMap::new(),
    }
}
#[test]
fn scoped_action_and_service_handles_are_revoked_even_if_retained() {
    let registry = a::Registry::default();
    let count = Arc::new(AtomicUsize::new(0));
    let service = Arc::new(Strip(count.clone()));
    let lease = ContextLease::new(
        id(catalog::FILMSTRIP),
        registry.clone(),
        Services {
            filmstrip: Some(service),
        },
    );
    let context = lease.context().clone();
    let retained_service = context.filmstrip().unwrap();
    let retained_action = context
        .register(action(
            catalog::FILMSTRIP,
            "test.toggle",
            a::Risk::Safe,
            &count,
        ))
        .unwrap();
    assert_eq!(
        context
            .register(action("test.other", "test.bad", a::Risk::Safe, &count))
            .err()
            .map(|_| ()),
        Some(())
    );
    assert_eq!(
        registry
            .execute(
                &invocation("test.toggle"),
                &a::DefaultPolicy,
                &Cancellation::default()
            )
            .outcome,
        a::Outcome::Succeeded
    );
    drop(lease);
    assert!(registry.descriptors().is_empty());
    assert_eq!(context.check(), Err(Error::ScopeClosed));
    assert!(!retained_service.available());
    assert_eq!(
        retained_service.toggle(&Cancellation::default()).outcome,
        a::Outcome::Unavailable
    );
    assert_eq!(
        retained_service.release(&Cancellation::default()),
        Err(Error::ScopeClosed)
    );
    drop(retained_action);
    assert_eq!(count.load(Ordering::SeqCst), 1);
    let other = ContextLease::new(
        id(catalog::AGENT),
        registry,
        Services {
            filmstrip: Some(Arc::new(Strip(count))),
        },
    );
    assert_eq!(
        other.context().filmstrip().err(),
        Some(Error::ServiceUnavailable)
    );
}
struct Strip(Arc<AtomicUsize>);
impl FilmstripHost for Strip {
    fn available(&self) -> bool {
        true
    }
    fn toggle(&self, cancel: &Cancellation) -> a::ActionResult {
        if cancel.is_cancelled() {
            return a::ActionResult::new(a::Outcome::Cancelled, "cancelled");
        }
        self.0.fetch_add(1, Ordering::SeqCst);
        a::ActionResult::success()
    }
    fn release(&self, cancel: &Cancellation) -> Result<()> {
        cancel.check()
    }
}

#[derive(Clone, Default)]
struct Counters {
    created: Arc<AtomicUsize>,
    scopes: Arc<AtomicUsize>,
    disposed: Arc<AtomicUsize>,
    activated: Arc<AtomicUsize>,
    deactivated: Arc<AtomicUsize>,
}
struct TestComponent {
    id: Id,
    counts: Counters,
    fail: Arc<AtomicUsize>,
    registration: Option<ActionLease>,
}
impl Component for TestComponent {
    fn id(&self) -> &Id {
        &self.id
    }
    fn activate(&mut self, context: &Context, cancel: &Cancellation) -> Result<()> {
        self.counts.activated.fetch_add(1, Ordering::SeqCst);
        self.registration = Some(context.register(action(
            catalog::FILMSTRIP,
            "filmstrip.toggle",
            a::Risk::Safe,
            &self.counts.created,
        ))?);
        match self.fail.load(Ordering::SeqCst) {
            1 => Err(Error::ActivationFailed),
            2 => {
                cancel.cancel();
                Err(Error::Cancelled)
            }
            3 => panic!("test activation"),
            _ => cancel.check(),
        }
    }
    fn deactivate(&mut self, cancel: &Cancellation) -> Result<()> {
        cancel.check()?;
        self.counts.deactivated.fetch_add(1, Ordering::SeqCst);
        match self.fail.load(Ordering::SeqCst) {
            4 => Err(Error::DeactivationFailed),
            5 => Err(Error::Cancelled),
            _ => {
                self.registration.take();
                Ok(())
            }
        }
    }
    fn dispose(&mut self) -> Result<()> {
        if self.fail.load(Ordering::SeqCst) == 6 {
            return Err(Error::DisposalFailed);
        }
        self.counts.disposed.fetch_add(1, Ordering::SeqCst);
        self.registration.take();
        Ok(())
    }
}
fn runtime(counts: &Counters) -> (Runtime, a::Registry) {
    let registry = a::Registry::default();
    let r = registry.clone();
    let c = counts.clone();
    (
        Runtime::new(host(), move |id| {
            c.scopes.fetch_add(1, Ordering::SeqCst);
            Ok(ContextLease::new(
                id.clone(),
                r.clone(),
                Services::default(),
            ))
        }),
        registry,
    )
}
fn factory(
    runtime: &Runtime,
    counts: &Counters,
    fail: Arc<AtomicUsize>,
    identity: Id,
) -> FactoryLease {
    let c = counts.clone();
    runtime
        .register_factory(
            id(catalog::FILMSTRIP),
            Arc::new(move || {
                c.created.fetch_add(1, Ordering::SeqCst);
                Ok(Box::new(TestComponent {
                    id: identity.clone(),
                    counts: c.clone(),
                    fail: fail.clone(),
                    registration: None,
                }))
            }),
        )
        .unwrap()
}
#[test]
fn runtime_is_lazy_idempotent_and_releases_actions_on_deactivation() {
    let counts = Counters::default();
    let (mut runtime, registry) = runtime(&counts);
    let _factory = factory(&runtime, &counts, Arc::default(), id(catalog::FILMSTRIP));
    assert_eq!(counts.created.load(Ordering::SeqCst), 0);
    let component = id(catalog::FILMSTRIP);
    for _ in 0..2 {
        runtime
            .activate(&component, &Cancellation::default())
            .unwrap();
    }
    assert_eq!(counts.created.load(Ordering::SeqCst), 1);
    assert_eq!(counts.scopes.load(Ordering::SeqCst), 1);
    assert_eq!(
        runtime.host().get(&component).unwrap().state.runtime,
        RuntimeState::Active
    );
    assert_eq!(
        runtime.host().set_enabled(&component, false),
        Err(Error::InvalidState)
    );
    assert_eq!(registry.descriptors().len(), 1);
    runtime
        .deactivate(&component, &Cancellation::default())
        .unwrap();
    assert!(registry.descriptors().is_empty());
    assert!(!runtime.is_active(&component));
    runtime.host().set_enabled(&component, false).unwrap();
    assert_eq!(
        runtime.activate(&component, &Cancellation::default()),
        Err(Error::Disabled)
    );
    assert_eq!(counts.disposed.load(Ordering::SeqCst), 1);
}
#[test]
fn unavailable_factories_policies_and_cancel_do_not_create_scopes() {
    let counts = Counters::default();
    let (mut runtime, _) = runtime(&counts);
    assert_eq!(
        runtime.activate(&id(catalog::FILMSTRIP), &Cancellation::default()),
        Err(Error::FactoryMissing)
    );
    assert_eq!(
        runtime.activate(&id(catalog::EDITOR), &Cancellation::default()),
        Err(Error::Embedded)
    );
    runtime
        .host()
        .set_enabled(&id(catalog::LOCAL_INTELLIGENCE), true)
        .unwrap();
    assert_eq!(
        runtime.activate(&id(catalog::LOCAL_INTELLIGENCE), &Cancellation::default()),
        Err(Error::UnsupportedLoadPolicy)
    );
    let cancelled = Cancellation::default();
    cancelled.cancel();
    let factory = factory(&runtime, &counts, Arc::default(), id(catalog::FILMSTRIP));
    assert_eq!(
        runtime.activate(&id(catalog::FILMSTRIP), &cancelled),
        Err(Error::Cancelled)
    );
    drop(factory);
    assert_eq!(
        runtime.activate(&id(catalog::FILMSTRIP), &Cancellation::default()),
        Err(Error::FactoryMissing)
    );
    assert_eq!(counts.created.load(Ordering::SeqCst), 0);
    assert_eq!(counts.scopes.load(Ordering::SeqCst), 0);
}
#[test]
fn component_and_scope_identity_mismatches_release_without_leaking_actions() {
    let counts = Counters::default();
    let (mut runtime, registry) = runtime(&counts);
    let _factory = factory(&runtime, &counts, Arc::default(), id(catalog::EDITOR));
    assert_eq!(
        runtime.activate(&id(catalog::FILMSTRIP), &Cancellation::default()),
        Err(Error::IdentityMismatch)
    );
    assert_eq!(counts.scopes.load(Ordering::SeqCst), 0);
    assert_eq!(counts.disposed.load(Ordering::SeqCst), 1);
    let r = registry.clone();
    let mut runtime = Runtime::new(host(), move |_| {
        Ok(ContextLease::new(
            id(catalog::EDITOR),
            r.clone(),
            Services::default(),
        ))
    });
    let _factory = factory(&runtime, &counts, Arc::default(), id(catalog::FILMSTRIP));
    assert_eq!(
        runtime.activate(&id(catalog::FILMSTRIP), &Cancellation::default()),
        Err(Error::IdentityMismatch)
    );
    assert_eq!(counts.disposed.load(Ordering::SeqCst), 2);
    assert!(registry.descriptors().is_empty());
}
#[test]
fn activation_failure_panic_and_cancellation_cleanup_then_retry() {
    for mode in [1, 2, 3] {
        let counts = Counters::default();
        let (mut runtime, registry) = runtime(&counts);
        let fail = Arc::new(AtomicUsize::new(mode));
        let _factory = factory(&runtime, &counts, fail.clone(), id(catalog::FILMSTRIP));
        let result = runtime.activate(&id(catalog::FILMSTRIP), &Cancellation::default());
        assert_eq!(
            result,
            Err(if mode == 2 {
                Error::Cancelled
            } else {
                Error::ActivationFailed
            })
        );
        assert!(registry.descriptors().is_empty());
        assert!(!runtime.is_active(&id(catalog::FILMSTRIP)));
        let state = runtime
            .host()
            .get(&id(catalog::FILMSTRIP))
            .unwrap()
            .state
            .runtime;
        if mode == 2 {
            assert_eq!(state, RuntimeState::Unloaded);
        } else {
            assert!(matches!(state, RuntimeState::Faulted(_)));
        }
        fail.store(0, Ordering::SeqCst);
        runtime
            .activate(&id(catalog::FILMSTRIP), &Cancellation::default())
            .unwrap();
        runtime.shutdown();
        assert!(registry.descriptors().is_empty());
        assert_eq!(
            runtime.activate(&id(catalog::FILMSTRIP), &Cancellation::default()),
            Err(Error::ScopeClosed)
        );
        assert_eq!(counts.disposed.load(Ordering::SeqCst), 2);
    }
}
#[test]
fn failed_or_cancelled_deactivation_retains_ownership_until_retry_or_shutdown() {
    for mode in [4, 5, 6] {
        let counts = Counters::default();
        let (mut runtime, registry) = runtime(&counts);
        let fail = Arc::new(AtomicUsize::new(0));
        let _factory = factory(&runtime, &counts, fail.clone(), id(catalog::FILMSTRIP));
        runtime
            .activate(&id(catalog::FILMSTRIP), &Cancellation::default())
            .unwrap();
        fail.store(mode, Ordering::SeqCst);
        assert!(
            runtime
                .deactivate(&id(catalog::FILMSTRIP), &Cancellation::default())
                .is_err()
        );
        assert!(runtime.is_active(&id(catalog::FILMSTRIP)));
        assert_eq!(
            runtime.host().set_enabled(&id(catalog::FILMSTRIP), false),
            Err(Error::InvalidState)
        );
        fail.store(0, Ordering::SeqCst);
        runtime
            .deactivate(&id(catalog::FILMSTRIP), &Cancellation::default())
            .unwrap();
        assert!(!runtime.is_active(&id(catalog::FILMSTRIP)));
        assert!(registry.descriptors().is_empty());
    }
}
#[test]
fn retained_scope_from_failed_activation_is_closed() {
    let retained = Arc::new(Mutex::new(None));
    let saved = retained.clone();
    let mut runtime = Runtime::new(host(), move |component| {
        let scope = ContextLease::new(
            component.clone(),
            a::Registry::default(),
            Services::default(),
        );
        *saved.lock().unwrap() = Some(scope.context().clone());
        Ok(scope)
    });
    let _factory = factory(
        &runtime,
        &Counters::default(),
        Arc::new(AtomicUsize::new(1)),
        id(catalog::FILMSTRIP),
    );
    assert!(
        runtime
            .activate(&id(catalog::FILMSTRIP), &Cancellation::default())
            .is_err()
    );
    assert_eq!(
        retained.lock().unwrap().as_ref().unwrap().check(),
        Err(Error::ScopeClosed)
    );
}
