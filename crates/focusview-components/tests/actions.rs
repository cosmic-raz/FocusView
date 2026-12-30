use focusview_components::{Cancellation, Error, Id, actions::*};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

fn id(v: &str) -> Id {
    Id::new(v).unwrap()
}
struct Handler {
    descriptor: Descriptor,
    count: Arc<AtomicUsize>,
    available: Arc<AtomicBool>,
    panics: bool,
}
impl Action for Handler {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }
    fn available(&self) -> bool {
        self.available.load(Ordering::SeqCst)
    }
    fn execute(&self, _: &Invocation, _: &Cancellation) -> ActionResult {
        assert!(!self.panics, "test handler panic");
        self.count.fetch_add(1, Ordering::SeqCst);
        ActionResult::success()
    }
}
fn handler(risk: Risk) -> Handler {
    Handler {
        descriptor: Descriptor {
            id: id("viewer.test"),
            name: "Test".into(),
            category: "Viewer".into(),
            owner: id("focusview.viewer"),
            risk,
            parameters: vec![],
        },
        count: Arc::default(),
        available: Arc::new(AtomicBool::new(true)),
        panics: false,
    }
}
fn invocation(arguments: BTreeMap<String, Value>) -> Invocation {
    Invocation {
        id: id("viewer.test"),
        source: Source::Agent,
        arguments,
    }
}
#[test]
fn default_policy_never_executes_filesystem_destructive_or_external_actions() {
    for risk in [
        Risk::Safe,
        Risk::Reversible,
        Risk::FilesystemChange,
        Risk::DestructiveRecoverable,
        Risk::Destructive,
        Risk::ExternalSideEffect,
    ] {
        let handler = Arc::new(handler(risk));
        let registry = Registry::default();
        let _lease = registry.register(handler.clone()).unwrap();
        let outcome = registry
            .execute(
                &invocation(BTreeMap::new()),
                &DefaultPolicy,
                &Cancellation::default(),
            )
            .outcome;
        if matches!(risk, Risk::Safe | Risk::Reversible) {
            assert_eq!(outcome, Outcome::Succeeded);
            assert_eq!(handler.count.load(Ordering::SeqCst), 1);
        } else {
            assert_eq!(outcome, Outcome::Denied);
            assert_eq!(handler.count.load(Ordering::SeqCst), 0);
        }
    }
}
#[test]
fn argument_policy_covers_types_bounds_unknown_and_required_parameters() {
    let mut d = handler(Risk::Safe).descriptor;
    let cases = [
        (ParameterType::String, json!("text"), json!(false)),
        (ParameterType::Path, json!("C:\\test.png"), json!(1)),
        (ParameterType::Boolean, json!(true), json!("true")),
        (ParameterType::Integer, json!(-12), json!(1.25)),
        (ParameterType::Integer, json!(i64::MAX), json!(u64::MAX)),
        (ParameterType::Number, json!(1.25), json!(null)),
        (
            ParameterType::Enum(vec!["One".into(), "Two".into()]),
            json!("One"),
            json!("one"),
        ),
        (ParameterType::NormalizedCoordinate, json!(0), json!(-0.01)),
        (ParameterType::NormalizedCoordinate, json!(1), json!(1.01)),
    ];
    for (kind, valid, invalid) in cases {
        d.parameters = vec![Parameter {
            name: "value".into(),
            kind,
            required: true,
        }];
        assert_eq!(
            validate_arguments(&d, &invocation(BTreeMap::from([("value".into(), valid)]))),
            Ok(())
        );
        assert_eq!(
            validate_arguments(&d, &invocation(BTreeMap::from([("value".into(), invalid)]))),
            Err("invalid-argument")
        );
        assert_eq!(
            validate_arguments(&d, &invocation(BTreeMap::new())),
            Err("missing-required-argument")
        );
        assert_eq!(
            validate_arguments(
                &d,
                &invocation(BTreeMap::from([("other".into(), json!(1))]))
            ),
            Err("unknown-argument")
        );
    }
    d.parameters[0].kind = ParameterType::Json;
    assert!(
        validate_arguments(
            &d,
            &invocation(BTreeMap::from([("value".into(), json!(null))]))
        )
        .is_ok()
    );
    let huge = invocation(BTreeMap::from([("value".into(), json!("x".repeat(65536)))]));
    assert_eq!(validate_arguments(&d, &huge), Err("argument-limit"));
}
#[test]
fn unavailable_duplicate_and_removed_actions_cannot_execute() {
    let registry = Registry::default();
    let handler = Arc::new(handler(Risk::Safe));
    let lease = registry.register(handler.clone()).unwrap();
    assert_eq!(
        registry.register(handler.clone()).err(),
        Some(Error::Duplicate)
    );
    handler.available.store(false, Ordering::SeqCst);
    assert_eq!(
        registry
            .execute(
                &invocation(BTreeMap::new()),
                &DefaultPolicy,
                &Cancellation::default()
            )
            .outcome,
        Outcome::Unavailable
    );
    handler.available.store(true, Ordering::SeqCst);
    drop(lease);
    assert!(registry.descriptors().is_empty());
    assert_eq!(
        registry
            .execute(
                &invocation(BTreeMap::new()),
                &DefaultPolicy,
                &Cancellation::default()
            )
            .code,
        "action-not-registered"
    );
    assert_eq!(handler.count.load(Ordering::SeqCst), 0);
}
#[test]
fn cancellation_before_or_during_authorization_prevents_handler() {
    struct CancelPolicy;
    impl Policy for CancelPolicy {
        fn authorize(&self, _: &Descriptor, _: &Invocation, cancel: &Cancellation) -> bool {
            cancel.cancel();
            true
        }
    }
    let registry = Registry::default();
    let handler = Arc::new(handler(Risk::Safe));
    let _lease = registry.register(handler.clone()).unwrap();
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert_eq!(
        registry
            .execute(&invocation(BTreeMap::new()), &DefaultPolicy, &cancelled)
            .outcome,
        Outcome::Cancelled
    );
    assert_eq!(
        registry
            .execute(
                &invocation(BTreeMap::new()),
                &CancelPolicy,
                &Cancellation::default()
            )
            .outcome,
        Outcome::Cancelled
    );
    assert_eq!(handler.count.load(Ordering::SeqCst), 0);
}
#[test]
fn action_panics_are_contained_and_registry_stays_usable() {
    let registry = Registry::default();
    let mut broken = handler(Risk::Safe);
    broken.panics = true;
    let lease = registry.register(Arc::new(broken)).unwrap();
    assert_eq!(
        registry
            .execute(
                &invocation(BTreeMap::new()),
                &DefaultPolicy,
                &Cancellation::default()
            )
            .code,
        "action-execution-failed"
    );
    drop(lease);
    let _lease = registry.register(Arc::new(handler(Risk::Safe))).unwrap();
    assert_eq!(
        registry
            .execute(
                &invocation(BTreeMap::new()),
                &DefaultPolicy,
                &Cancellation::default()
            )
            .outcome,
        Outcome::Succeeded
    );
}
#[test]
fn callback_executes_without_holding_registry_lock() {
    struct Reentrant {
        descriptor: Descriptor,
        registry: Registry,
    }
    impl Action for Reentrant {
        fn descriptor(&self) -> &Descriptor {
            &self.descriptor
        }
        fn available(&self) -> bool {
            self.registry.descriptors().len() == 1
        }
        fn execute(&self, _: &Invocation, _: &Cancellation) -> ActionResult {
            assert_eq!(self.registry.descriptors().len(), 1);
            ActionResult::success()
        }
    }
    let registry = Registry::default();
    let _lease = registry
        .register(Arc::new(Reentrant {
            descriptor: handler(Risk::Safe).descriptor,
            registry: registry.clone(),
        }))
        .unwrap();
    assert_eq!(
        registry
            .execute(
                &invocation(BTreeMap::new()),
                &DefaultPolicy,
                &Cancellation::default()
            )
            .outcome,
        Outcome::Succeeded
    );
}
