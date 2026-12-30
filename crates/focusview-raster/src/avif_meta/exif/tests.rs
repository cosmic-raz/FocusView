use super::*;
fn atom(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    [
        ((data.len() + 8) as u32).to_be_bytes().as_slice(),
        kind,
        data,
    ]
    .concat()
}
fn payload(little: bool, orientation: Option<u16>) -> Vec<u8> {
    let short = |n: u16| {
        if little {
            n.to_le_bytes()
        } else {
            n.to_be_bytes()
        }
    };
    let word = |n: u32| {
        if little {
            n.to_le_bytes()
        } else {
            n.to_be_bytes()
        }
    };
    let mut data = vec![0; 4];
    data.extend(if little { b"II*\0" } else { b"MM\0*" });
    data.extend(word(8));
    data.extend(short(u16::from(orientation.is_some())));
    if let Some(n) = orientation {
        data.extend(short(274));
        data.extend(short(3));
        data.extend(word(1));
        data.extend(short(n));
        data.extend([0; 2]);
    }
    data.extend(word(0));
    data
}
fn references(target: u16) -> Vec<u8> {
    [
        vec![0; 4],
        atom(
            b"cdsc",
            &[2u16.to_be_bytes(), 1u16.to_be_bytes(), target.to_be_bytes()].concat(),
        ),
    ]
    .concat()
}
fn locations(method: u16, extents: &[(u32, u32)]) -> Vec<u8> {
    let mut data = vec![1, 0, 0, 0, 0x44, 0, 0, 1, 0, 2];
    data.extend(method.to_be_bytes());
    data.extend([0, 0]);
    data.extend((extents.len() as u16).to_be_bytes());
    for &(offset, length) in extents {
        data.extend(offset.to_be_bytes());
        data.extend(length.to_be_bytes());
    }
    data
}
#[test]
fn primary_ifd0_noop_accepts_both_endians_but_never_silently_drops_a_transform() {
    for little in [false, true] {
        for value in [None, Some(1)] {
            no_orientation(&payload(little, value)).unwrap();
        }
        for value in [0, 2, 3, 4, 5, 6, 7, 8, 9, u16::MAX] {
            assert!(no_orientation(&payload(little, Some(value))).is_err());
        }
    }
    let mut offset_payload = vec![0, 0, 0, 6];
    offset_payload.extend(b"Exif\0\0");
    offset_payload.extend(&payload(true, None)[4..]);
    no_orientation(&offset_payload).unwrap();
}
#[test]
fn malformed_exif_offsets_tables_types_counts_and_duplicate_tags_fail_closed() {
    let valid = payload(true, Some(1));
    for length in 0..valid.len() {
        assert!(no_orientation(&valid[..length]).is_err());
    }
    for (at, bytes) in [
        (0, u32::MAX.to_be_bytes().to_vec()),
        (8, 0u32.to_le_bytes().to_vec()),
        (12, 1025u16.to_le_bytes().to_vec()),
        (16, 4u16.to_le_bytes().to_vec()),
        (18, 2u32.to_le_bytes().to_vec()),
    ] {
        let mut bad = valid.clone();
        bad[at..at + bytes.len()].copy_from_slice(&bytes);
        assert!(no_orientation(&bad).is_err());
    }
    let mut duplicate = valid.clone();
    duplicate[12..14].copy_from_slice(&2u16.to_le_bytes());
    duplicate.splice(26..26, valid[14..26].iter().copied());
    assert!(no_orientation(&duplicate).is_err());
}
#[test]
fn primary_association_excludes_thumbnail_exif_and_rejects_ambiguous_or_missing_links() {
    assert!(describes_primary(&references(1), 2, 1).unwrap());
    assert!(!describes_primary(&references(3), 2, 1).unwrap());
    assert!(describes_primary(&references(1), 4, 1).is_err());
    let valid = references(1);
    let mut duplicate = valid.clone();
    duplicate.extend(&valid[4..]);
    assert!(describes_primary(&duplicate, 2, 1).is_err());
    for n in 0..valid.len() {
        assert!(describes_primary(&valid[..n], 2, 1).is_err());
    }
    let mut trailing = valid;
    trailing.push(0);
    assert!(describes_primary(&trailing, 2, 1).is_err());
    let ifd = payload(true, Some(6));
    let loc = locations(1, &[(0, ifd.len() as u32)]);
    let refs = references(3);
    let meta = [
        BoxView {
            kind: *b"iloc",
            data: &loc,
        },
        BoxView {
            kind: *b"iref",
            data: &refs,
        },
        BoxView {
            kind: *b"idat",
            data: &ifd,
        },
    ];
    verify_no_transform(&[], &meta, 2, 1).unwrap();
}
#[test]
fn bounded_file_and_idat_collection_handles_split_extents_and_rejects_invalid_construction() {
    let payload = payload(true, None);
    for method in [0, 1] {
        let mut source = vec![99; 9];
        source.extend(&payload[..8]);
        source.extend([88; 5]);
        source.extend(&payload[8..]);
        let loc = locations(method, &[(9, 8), (22, payload.len() as u32 - 8)]);
        let meta = [
            BoxView {
                kind: *b"iloc",
                data: &loc,
            },
            BoxView {
                kind: *b"idat",
                data: &source,
            },
        ];
        assert_eq!(collect(&source, &meta, 2).unwrap(), payload);
    }
    for loc in [
        locations(2, &[(0, 16)]),
        locations(1, &[]),
        locations(1, &[(0, 0)]),
        locations(1, &[(u32::MAX, 16)]),
        locations(1, &[(0, MAX_EXIF as u32 + 1)]),
        locations(1, &[(0, 16), (0, MAX_EXIF as u32)]),
    ] {
        let source = vec![0; MAX_EXIF];
        let meta = [
            BoxView {
                kind: *b"iloc",
                data: &loc,
            },
            BoxView {
                kind: *b"idat",
                data: &source,
            },
        ];
        assert!(collect(&[], &meta, 2).is_err());
    }
    let loc = locations(1, &[(0, payload.len() as u32)]);
    for n in 0..loc.len() {
        let meta = [
            BoxView {
                kind: *b"iloc",
                data: &loc[..n],
            },
            BoxView {
                kind: *b"idat",
                data: &payload,
            },
        ];
        assert!(collect(&[], &meta, 2).is_err());
    }
}
#[test]
fn complete_primary_mapper_admits_verified_noop_exif_and_preserves_transform_refusal() {
    for little in [false, true] {
        for value in [None, Some(1), Some(6)] {
            let payload = payload(little, value);
            let loc = locations(1, &[(0, payload.len() as u32)]);
            let entry = atom(
                b"infe",
                &[2, 0, 0, 0, 0, 2, 0, 0, b'E', b'x', b'i', b'f', 0],
            );
            let iinf = atom(b"iinf", &[vec![0, 0, 0, 0, 0, 1], entry].concat());
            let iprp = atom(
                b"iprp",
                &[
                    atom(b"ipco", &atom(b"av1C", &[])),
                    atom(b"ipma", &[0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 1, 1]),
                ]
                .concat(),
            );
            let file = atom(
                b"meta",
                &[
                    vec![0; 4],
                    atom(b"pitm", &[0, 0, 0, 0, 0, 1]),
                    atom(b"iloc", &loc),
                    iinf,
                    iprp,
                    atom(b"iref", &references(1)),
                    atom(b"idat", &payload),
                ]
                .concat(),
            );
            assert_eq!(crate::avif_meta::inspect(&file).is_ok(), value != Some(6));
        }
    }
}
