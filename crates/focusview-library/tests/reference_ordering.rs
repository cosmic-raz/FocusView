use focusview_library::{Catalog, Entry, MediaKind, Query, SortField};
use std::{path::PathBuf, sync::atomic::AtomicBool};
#[test]
fn original_query_orders_all_fields_directions_and_ties() {
    let golden: serde_json::Value = serde_json::from_str(include_str!(
        "../../../tools/reference/library-query/query-golden.json"
    ))
    .unwrap();
    let root = PathBuf::from(golden["root"].as_str().unwrap());
    let entries: Vec<_> = golden["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| Entry {
            path: PathBuf::from(v["path"].as_str().unwrap()),
            root: root.clone(),
            bytes: v["bytes"].as_u64().unwrap(),
            created_ms: v["created_ms"].as_u64().unwrap(),
            modified_ms: v["modified_ms"].as_u64().unwrap(),
            modified_subsec_ns: 0,
            metadata: Default::default(),
            identity: None,
            rating: 0,
            tags: vec![],
            kind: MediaKind::Photo,
        })
        .collect();
    let catalog = Catalog {
        roots: vec![root],
        entries,
        ..Default::default()
    };
    for row in golden["queries"].as_array().unwrap() {
        let field = match row["field"].as_str().unwrap() {
            "Name" => SortField::Name,
            "DateModified" => SortField::Modified,
            "DateCreated" => SortField::Created,
            "FileSize" => SortField::Size,
            "DateTaken" => SortField::Captured,
            _ => panic!("Unknown field"),
        };
        let query = Query {
            sort: field,
            descending: row["descending"].as_bool().unwrap(),
            ..Default::default()
        };
        let actual = query.run(&catalog, &AtomicBool::new(false)).unwrap();
        let ids: Vec<_> = actual
            .entries
            .iter()
            .map(|e| {
                catalog
                    .entries
                    .iter()
                    .position(|x| x.path == e.path)
                    .unwrap()
            })
            .collect();
        let expected: Vec<_> = row["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_u64().unwrap() as usize)
            .collect();
        assert_eq!(
            ids, expected,
            "{:?} descending{}",
            query.sort, query.descending
        );
    }
}
