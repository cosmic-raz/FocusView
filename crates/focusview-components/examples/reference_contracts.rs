//! Machine-readable projection for the unchanged pinned C# source oracle.
use focusview_components::{actions as a, catalog, registry::Registry, *};
use serde_json::json;
use std::collections::BTreeMap;

fn main() {
    let ids = [
        "",
        "xx",
        "name",
        " x.y",
        "x.y ",
        "X.y",
        ".abc",
        "abc.",
        "a..b",
        "a/b",
        "a.é",
        "a.b",
        "a.-_b",
        "foo.bar-1",
    ];
    let identifiers: Vec<_> = ids
        .iter()
        .map(|v| json!({"value":v,"valid":Id::new(*v).is_ok()}))
        .collect();
    let descriptors: Vec<_> = catalog::official().iter().map(|d| json!({
        "id":d.id.as_str(),"name":d.name,"publisher":d.publisher,"version":d.version,
        "enabled":d.default_enabled,"external":d.load_policy==LoadPolicy::OnDemandOutOfProcess,
        "capabilities":d.capabilities.iter().map(Id::as_str).collect::<Vec<_>>(),
        "required":d.required.iter().map(Id::as_str).collect::<Vec<_>>(),
        "optional":d.optional.iter().map(Id::as_str).collect::<Vec<_>>()
    })).collect();
    let states = [
        RuntimeState::Unloaded,
        RuntimeState::Loading,
        RuntimeState::Active,
        RuntimeState::RunningExternal,
        RuntimeState::Faulted("test-fault".into()),
    ];
    let mut transitions = Vec::new();
    for external in [false, true] {
        for (from, state) in states.iter().enumerate() {
            for (to, target) in states.iter().enumerate() {
                let r = Registry::default();
                let mut d = catalog::official()[0].clone();
                d.load_policy = if external {
                    LoadPolicy::OnDemandOutOfProcess
                } else {
                    LoadPolicy::LazyInProcess
                };
                let id = d.id.clone();
                let _lease = r
                    .register(
                        d,
                        State {
                            installed: true,
                            enabled: true,
                            runtime: state.clone(),
                        },
                    )
                    .unwrap();
                transitions.push(json!({"external":external,"from":from,"to":to,"allowed":r.set_runtime(&id,target.clone()).is_ok()}));
            }
        }
    }
    let invocation = a::Invocation {
        id: Id::new("viewer.test").unwrap(),
        source: a::Source::Agent,
        arguments: BTreeMap::new(),
    };
    let mut risks = Vec::new();
    for (index, risk) in [
        a::Risk::Safe,
        a::Risk::Reversible,
        a::Risk::FilesystemChange,
        a::Risk::DestructiveRecoverable,
        a::Risk::Destructive,
        a::Risk::ExternalSideEffect,
    ]
    .iter()
    .enumerate()
    {
        let d = a::Descriptor {
            id: invocation.id.clone(),
            name: "Test".into(),
            category: "Test".into(),
            owner: Id::new("focusview.core").unwrap(),
            risk: *risk,
            parameters: vec![],
        };
        risks.push(json!({"risk":index,"allowed":a::Policy::authorize(&a::DefaultPolicy,&d,&invocation,&Cancellation::default())}));
    }
    println!(
        "{}",
        json!({"identifiers":identifiers,"descriptors":descriptors,"transitions":transitions,"risks":risks})
    );
}
