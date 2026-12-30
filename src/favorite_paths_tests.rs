use super::*;
#[test]
fn weak_cache_identity_expires_without_retaining_or_deep_cloning_old_paths() {
    let root = std::env::temp_dir().join("favorite-weak-cache");
    let mut paths: Paths = (0..3).map(|i| root.join(format!("{i}.png"))).collect();
    let token = paths.snapshot();
    let data = paths.0.paths.as_ptr();
    assert!(token.matches(&paths) && token.alive());
    assert_eq!(Arc::strong_count(&paths.0), 1);
    paths.toggle(root.join("1.png")).unwrap();
    assert!(!token.matches(&paths) && !token.alive());
    assert_eq!(
        data,
        paths.0.paths.as_ptr(),
        "weak cache must not deep-clone the vector or its paths"
    );
}
#[cfg(windows)]
#[test]
fn actual_original_normalization_matches_valid_paths_and_capacity_with_explicit_admission_policy() {
    let oracle: serde_json::Value =
        serde_json::from_str(include_str!("../tests/fixtures/favorites-original.json")).unwrap();
    for case in oracle["cases"].as_array().unwrap() {
        let input: Vec<PathBuf> = case["input"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| PathBuf::from(v.as_str().unwrap()))
            .collect();
        let actual = Paths::from(input);
        if case["id"] == "reference-broader-path-admission" {
            assert!(actual.is_empty());
            continue;
        }
        let expected: Vec<PathBuf> = case["output"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| PathBuf::from(v.as_str().unwrap()))
            .collect();
        assert_eq!(actual, expected, "{}", case["id"]);
    }
    let capacity: Paths = std::iter::repeat_n(PathBuf::from(r"C:\Favorites\duplicate.png"), 1000)
        .chain((0..250_001).map(|i| PathBuf::from(format!(r"C:\Favorites\{i}.png"))))
        .collect();
    assert_eq!(
        capacity.len(),
        oracle["capacity"]["count"].as_u64().unwrap() as usize
    );
    for (index, field) in [(0, "first"), (1, "second"), (249_999, "last")] {
        assert_eq!(
            capacity[index],
            PathBuf::from(oracle["capacity"][field].as_str().unwrap())
        );
    }
    let boundary: Paths = vec![
        PathBuf::from(format!(r"C:\{}", "x".repeat(32764))),
        PathBuf::from(format!(r"C:\{}", "x".repeat(32765))),
        PathBuf::from(format!(r"C:\{}", "😀".repeat(16382))),
    ]
    .into();
    assert_eq!(boundary.len(), 2);
}
#[test]
fn deduplication_precedes_capacity_and_snapshot_mutation_is_isolated() {
    let root = std::env::temp_dir().join("fv-favorite-capacity");
    let duplicate = root.join("duplicate.png");
    let mut paths: Paths = std::iter::repeat_n(duplicate.clone(), 1000)
        .chain((0..LIMIT).map(|i| root.join(format!("{i}.png"))))
        .collect();
    assert_eq!(paths.len(), LIMIT);
    assert_eq!(paths[1], root.join("0.png"));
    assert_eq!(paths[LIMIT - 1], root.join(format!("{}.png", LIMIT - 2)));
    let snapshot = paths.clone();
    assert!(paths.same_snapshot(&snapshot));
    assert!(paths.toggle(root.join("extra.png")).is_err());
    assert!(paths.same_snapshot(&snapshot));
    assert!(!paths.toggle(duplicate.clone()).unwrap());
    assert!(snapshot.contains(&duplicate));
    assert!(!paths.contains(&duplicate));
    assert!(paths.toggle(root.join("extra.png")).unwrap());
    assert_eq!(paths.len(), LIMIT);
    let roundtrip: Paths = ron::from_str(&ron::to_string(&paths).unwrap()).unwrap();
    assert_eq!(roundtrip, paths);
}
#[test]
fn valid_utf16_paths_ordinal_aliases_and_case_insensitive_relocation_preserve_order() {
    let root = std::env::temp_dir().join("fv-favorite-identities");
    let old = root.join("Old");
    let new = root.join("New");
    let image = old.join("বাংলা-Σ.png");
    let sibling = root.join("Old-neighbor").join("other.png");
    let padded = PathBuf::from(format!("  {}  ", image.display()));
    let mut paths: Paths = vec![
        PathBuf::from("relative"),
        PathBuf::from(format!("{}\0bad", root.display())),
        PathBuf::from(format!("{}{}", root.display(), "😀".repeat(17000))),
        padded,
        image.clone(),
        sibling.clone(),
    ]
    .into();
    assert_eq!(paths.len(), 2);
    assert_eq!(paths[0], image);
    assert!(paths.contains(&image));
    #[cfg(windows)]
    {
        let alias = PathBuf::from(format!(r"\\?\{}", image.display()).to_uppercase());
        assert!(paths.contains(&alias));
        assert!(!paths.toggle(alias).unwrap());
        assert_eq!(paths.len(), 1);
        assert!(paths.toggle(image.clone()).unwrap());
        paths.relocate(&PathBuf::from(old.to_string_lossy().to_uppercase()), &new);
    }
    #[cfg(not(windows))]
    paths.relocate(&old, &new);
    assert!(paths.contains(&new.join("বাংলা-Σ.png")));
    assert!(paths.contains(&sibling));
    assert!(!paths.contains(&image));
}
#[test]
fn early_changes_merge_indexed_sets_preserving_loaded_order_and_unrelated_saved_entries() {
    let root = std::env::temp_dir().join("fv-favorite-merge");
    let base: Paths = (0..20_000).map(|i| root.join(format!("{i}.png"))).collect();
    let mut active = base.clone();
    active.toggle(root.join("0.png")).unwrap();
    active.toggle(root.join("new.png")).unwrap();
    let mut loaded: Paths = base
        .iter()
        .cloned()
        .chain(std::iter::once(root.join("saved.png")))
        .collect();
    Paths::merge_changes(&base, &active, &mut loaded);
    assert_eq!(loaded.len(), 20_001);
    assert!(!loaded.contains(&root.join("0.png")));
    assert_eq!(loaded[0], root.join("1.png"));
    assert_eq!(loaded[19_999], root.join("saved.png"));
    assert_eq!(loaded[20_000], root.join("new.png"));
}
#[test]
fn captured_favorite_removal_is_idempotent_and_keeps_collection_kind_separate() {
    let a = std::env::temp_dir().join("favorite-remove-a.png");
    let b = std::env::temp_dir().join("favorite-remove-b.png");
    let mut folders: Paths = vec![a.clone(), b.clone()].into();
    let images: Paths = vec![a.clone()].into();
    let old = folders.clone();
    assert!(folders.remove(&a));
    assert!(!folders.remove(&a));
    assert!(!folders.remove(std::path::Path::new("relative")));
    assert_eq!(folders, vec![b]);
    assert!(old.contains(&a));
    assert!(images.contains(&a));
}
