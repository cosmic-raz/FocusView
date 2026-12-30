use super::*;
#[test]
#[cfg(windows)]
fn synced_sources_match_linked_original_policy_cases() {
    let cases: serde_json::Value = serde_json::from_str(include_str!(
        "../../../tools/reference/synced-sources/golden.json"
    ))
    .unwrap();
    let path = |v: &serde_json::Value| v.as_str().map(PathBuf::from);
    for case in cases.as_array().unwrap() {
        let present: std::collections::BTreeSet<_> = case["existing"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| ordinal_key(v.as_str().unwrap()))
            .collect();
        let roots = case["roots"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(path)
            .collect();
        let result = discover_with(
            Inputs {
                profile: path(&case["profile"]),
                pictures: path(&case["pictures"]),
                one_drive: roots,
                limited: false,
            },
            &AtomicBool::new(false),
            |p| present.contains(&key(p)),
        )
        .unwrap();
        let actual:Vec<_>=result.sources.iter().map(|s| serde_json::json!({"provider":if s.provider==Provider::OneDrive {0} else {1},"name":s.name,"path":s.path})).collect();
        assert_eq!(
            actual,
            case["sources"].as_array().unwrap().to_vec(),
            "{}",
            case["name"]
        );
        assert!(!result.limited);
    }
}
#[test]
fn synced_discovery_is_bounded_cancellable_and_does_not_enumerate_media() {
    let root = std::env::temp_dir().join("synced-policy-owned-no-io");
    let roots = (0..MAX_ROOTS + 5)
        .map(|i| root.join(format!("OneDrive-{i}")))
        .collect();
    let mut calls = 0;
    let result = discover_with(
        Inputs {
            one_drive: roots,
            ..Default::default()
        },
        &AtomicBool::new(false),
        |_| {
            calls += 1;
            true
        },
    )
    .unwrap();
    assert!(result.limited);
    assert_eq!(calls, 3 * MAX_ROOTS);
    assert_eq!(result.sources.len(), 3 * MAX_ROOTS);
    assert!(
        discover_with(Inputs::default(), &AtomicBool::new(true), |_| panic!(
            "cancelled before attributes"
        ))
        .is_err()
    );
    let flag = AtomicBool::new(false);
    assert!(
        discover_with(
            Inputs {
                one_drive: vec![root],
                ..Default::default()
            },
            &flag,
            |_| {
                flag.store(true, std::sync::atomic::Ordering::Release);
                true
            }
        )
        .is_err()
    );
}
