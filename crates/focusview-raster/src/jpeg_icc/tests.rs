use super::*;
fn segment(sequence: u8, count: u8, data: &[u8]) -> Vec<u8> {
    let payload = [b"ICC_PROFILE\0".as_slice(), &[sequence, count], data].concat();
    [
        b"\xff\xe2".as_slice(),
        &((payload.len() + 2) as u16).to_be_bytes(),
        &payload,
    ]
    .concat()
}
fn jpeg(parts: &[Vec<u8>]) -> Vec<u8> {
    [vec![0xff, 0xd8], parts.concat(), vec![0xff, 0xda, 0, 2]].concat()
}
#[test]
fn icc_parts_are_ordered_and_entropy_is_not_metadata() {
    let b = jpeg(&[segment(2, 2, b"second"), segment(1, 2, b"first")]);
    assert_eq!(
        extract(&b, &AtomicBool::new(false)).unwrap().unwrap(),
        b"firstsecond"
    );
    let b = [jpeg(&[]), segment(1, 1, b"not header metadata")].concat();
    assert!(extract(&b, &AtomicBool::new(false)).unwrap().is_none());
    assert!(extract(&b, &AtomicBool::new(true)).is_err());
}
#[test]
fn incomplete_duplicate_and_invalid_icc_never_fall_back_to_unmanaged_pixels() {
    for parts in [
        vec![segment(1, 2, b"missing")],
        vec![segment(1, 1, b"a"), segment(1, 1, b"b")],
        vec![segment(0, 1, b"a")],
        vec![segment(2, 1, b"a")],
        vec![segment(1, 0, b"a")],
        vec![segment(1, 1, b"")],
        vec![segment(1, 2, b"a"), segment(2, 3, b"b")],
    ] {
        assert!(extract(&jpeg(&parts), &AtomicBool::new(false)).is_err());
    }
    let complete = jpeg(&[segment(1, 1, b"profile")]);
    for end in 0..complete.len() - 4 {
        assert!(extract(&complete[..end], &AtomicBool::new(false)).is_err());
    }
}
#[test]
fn assembled_icc_is_bounded_before_allocation() {
    let payload = vec![0; 65500];
    let parts: Vec<_> = (1..=65).map(|n| segment(n, 65, &payload)).collect();
    let error = extract(&jpeg(&parts), &AtomicBool::new(false))
        .err()
        .unwrap();
    assert!(error.contains("4 MiB"), "{error}");
}
