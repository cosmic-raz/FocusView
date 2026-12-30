//! Original linked C# snapshot/codec/search outputs; no filesystem activation.
#![cfg(windows)]
use focusview_semantic::{
    index::{Entry, FileIdentity, Snapshot, path_key},
    index_codec,
};
use serde_json::Value;
use std::{collections::BTreeSet, sync::atomic::AtomicBool};
fn oracle() -> Value {
    serde_json::from_str(include_str!("data/index-golden.json")).unwrap()
}
fn bytes(value: &str) -> Vec<u8> {
    assert!(value.len().is_multiple_of(2));
    value
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
        .collect()
}
fn entry(row: &Value) -> Entry {
    let vector: Vec<_> = bytes(row["embedding"].as_str().unwrap())
        .into_iter()
        .map(|b| b as i8)
        .collect();
    Entry::new(
        row["path"].as_str().unwrap(),
        row["size"].as_i64().unwrap(),
        row["modified_ticks"].as_i64().unwrap(),
        &vector,
    )
    .unwrap()
}
fn snapshot(state: &Value) -> Snapshot {
    Snapshot::new(
        state["revision"].as_str().unwrap(),
        state["generation"].as_u64().unwrap(),
        state["updated_ticks"].as_i64().unwrap(),
        state["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(entry)
            .collect(),
    )
    .unwrap()
}
#[test]
fn original_binary_bytes_normalization_and_updates_match() {
    let data = oracle();
    let cancel = AtomicBool::new(false);
    for state in data["states"].as_array().unwrap() {
        let expected = bytes(state["bytes_hex"].as_str().unwrap());
        let value = snapshot(state);
        assert_eq!(index_codec::encode(&value, &cancel).unwrap(), expected);
        let decoded = index_codec::decode(&expected, value.revision(), &cancel).unwrap();
        assert_eq!(index_codec::encode(&decoded, &cancel).unwrap(), expected);
    }
    let states = data["states"].as_array().unwrap();
    let initial = Snapshot::new(
        states[0]["revision"].as_str().unwrap(),
        4,
        states[0]["updated_ticks"].as_i64().unwrap(),
        data["initial"]
            .as_array()
            .unwrap()
            .iter()
            .map(entry)
            .collect(),
    )
    .unwrap();
    assert_eq!(
        index_codec::encode(&initial, &cancel).unwrap(),
        bytes(states[0]["bytes_hex"].as_str().unwrap())
    );
    let updated = initial
        .with_updates(
            states[1]["entries"]
                .as_array()
                .unwrap()
                .iter()
                .map(entry)
                .collect(),
            states[1]["updated_ticks"].as_i64().unwrap(),
        )
        .unwrap();
    assert_eq!(
        index_codec::encode(&updated, &cancel).unwrap(),
        bytes(states[1]["bytes_hex"].as_str().unwrap())
    );
    let mut current: Vec<_> = updated
        .entries()
        .iter()
        .map(|e| e.file().clone())
        .rev()
        .collect();
    let duplicate = current[0].clone();
    current.push(FileIdentity::new(&duplicate.path, 999, duplicate.modified_ticks).unwrap());
    current.push(duplicate);
    let unchanged = updated.reconcile(&current, 0).unwrap();
    assert_eq!(updated.entries().as_ptr(), unchanged.entries().as_ptr());
    assert_eq!(updated.generation(), unchanged.generation());
    let current: Vec<_> = states[2]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| entry(r).file().clone())
        .collect();
    let reconciled = updated
        .reconcile(&current, states[2]["updated_ticks"].as_i64().unwrap())
        .unwrap();
    assert_eq!(
        index_codec::encode(&reconciled, &cancel).unwrap(),
        bytes(states[2]["bytes_hex"].as_str().unwrap())
    );
}
#[test]
fn original_30_rankings_match_paths_and_all_score_bits() {
    let data = oracle();
    let value = snapshot(&data["states"][0]);
    let rows = data["searches"].as_array().unwrap();
    assert_eq!(rows.len(), 30);
    for row in rows {
        let query: Vec<f32> = serde_json::from_value(row["query"].clone()).unwrap();
        let eligible: Option<BTreeSet<_>> = row["eligible"]
            .as_array()
            .map(|a| a.iter().map(|s| path_key(s.as_str().unwrap())).collect());
        let actual = value
            .search(
                &query,
                eligible.as_ref(),
                row["maximum"].as_u64().unwrap() as usize,
                &AtomicBool::new(false),
            )
            .unwrap();
        let expected = row["hits"].as_array().unwrap();
        assert_eq!(actual.len(), expected.len());
        for (a, b) in actual.iter().zip(expected) {
            assert_eq!(a.path, b["path"].as_str().unwrap());
            assert_eq!(
                a.score.to_bits(),
                u64::from_le_bytes(bytes(b["score_bits"].as_str().unwrap()).try_into().unwrap()),
                "{}",
                a.path
            );
        }
    }
}
#[test]
fn filtered_merge_handles_empty_exhausted_and_absent_keys_like_full_rank_filtering() {
    let data = oracle();
    let value = snapshot(&data["states"][0]);
    let mut query = [0.; 512];
    query[0] = 1.;
    query[16] = 0.125;
    let cancel = AtomicBool::new(false);
    let all = value.search(&query, None, 250000, &cancel).unwrap();
    let paths: Vec<_> = value
        .entries()
        .iter()
        .map(|e| e.file().path.clone())
        .collect();
    assert!(paths.len() > 4);
    for selected in [
        vec![],
        vec![r"C:\000-before-all.png".to_owned()],
        vec![r"Z:\zzz-after-all.png".to_owned()],
        vec![paths[0].clone()],
        vec![paths.last().unwrap().clone()],
        vec![
            r"C:\000-before-all.png".to_owned(),
            paths[1].clone(),
            format!("{}-not-indexed", paths[1]),
            paths[paths.len() - 2].clone(),
            r"Z:\zzz-after-all.png".to_owned(),
        ],
    ] {
        let eligible: BTreeSet<_> = selected.iter().map(|p| path_key(p)).collect();
        for limit in [1, 3, 500] {
            let expected: Vec<_> = all
                .iter()
                .filter(|h| eligible.contains(&path_key(&h.path)))
                .take(limit)
                .cloned()
                .collect();
            let actual = value
                .search(&query, Some(&eligible), limit, &cancel)
                .unwrap();
            assert_eq!(actual, expected);
        }
    }
}
#[test]
fn malformed_cancelled_and_wrong_revision_inputs_fail_closed() {
    let data = oracle();
    let raw = bytes(data["states"][0]["bytes_hex"].as_str().unwrap());
    let revision = data["states"][0]["revision"].as_str().unwrap();
    let cancel = AtomicBool::new(false);
    for length in 0..raw.len() {
        assert!(
            index_codec::decode(&raw[..length], revision, &cancel).is_err(),
            "prefix {length}"
        );
    }
    assert!(index_codec::decode(&raw, "wrong-revision", &cancel).is_err());
    let mut trailing = raw.clone();
    trailing.push(0);
    assert!(index_codec::decode(&trailing, revision, &cancel).is_err());
    let mut invalid = raw.clone();
    invalid[12..16].copy_from_slice(&511i32.to_le_bytes());
    assert!(index_codec::decode(&invalid, revision, &cancel).is_err());
    assert!(Entry::new(r"C:\synthetic\zero.png", 1, 0, &[0; 512]).is_err());
    let mut vector = [0; 512];
    vector[0] = -128;
    assert!(Entry::new(r"C:\synthetic\negative.png", 1, 0, &vector).is_ok());
    let value = snapshot(&data["states"][0]);
    let cancelled = AtomicBool::new(true);
    assert!(index_codec::decode(&raw, revision, &cancelled).is_err());
    assert!(index_codec::encode(&value, &cancelled).is_err());
    let mut query = [0.; 512];
    query[0] = 1.;
    assert!(value.search(&query, None, 5, &cancelled).is_err());
    assert!(value.search(&query, None, 0, &cancel).is_err());
    assert!(value.search(&[0.; 512], None, 5, &cancel).is_err());
    let mut enormous = raw[..16].to_vec();
    enormous.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0x07]);
    assert!(index_codec::decode(&enormous, revision, &cancel).is_err());
}
