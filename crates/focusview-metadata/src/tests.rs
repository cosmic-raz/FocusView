use super::*;
fn tiff(le: bool, zone: bool) -> Vec<u8> {
    let fields: Vec<(u16, u16, Vec<u8>)> = vec![
        (
            0x100,
            4,
            if le {
                1600u32.to_le_bytes()
            } else {
                1600u32.to_be_bytes()
            }
            .to_vec(),
        ),
        (
            0x101,
            4,
            if le {
                1000u32.to_le_bytes()
            } else {
                1000u32.to_be_bytes()
            }
            .to_vec(),
        ),
        (
            0x112,
            3,
            if le {
                6u16.to_le_bytes()
            } else {
                6u16.to_be_bytes()
            }
            .to_vec(),
        ),
        (0x10f, 2, b"Nikon\0".to_vec()),
        (0x110, 2, b"Z8\0".to_vec()),
        (0xa434, 2, b"50mm\0".to_vec()),
        (0x10e, 2, b"Golden hour\0".to_vec()),
        (0x9003, 2, b"2026:08:20 06:30:00\0".to_vec()),
        // An invalid GPS pointer must never be dereferenced.
        (0x8825, 4, vec![255; 4]),
    ]
    .into_iter()
    .chain(zone.then_some((0x9011, 2, b"+06:00\0".to_vec())))
    .collect();
    let u16b = |v: u16| if le { v.to_le_bytes() } else { v.to_be_bytes() };
    let u32b = |v: u32| if le { v.to_le_bytes() } else { v.to_be_bytes() };
    let start = 8 + 2 + fields.len() * 12 + 4;
    let mut b = vec![0; start];
    b[..2].copy_from_slice(if le { b"II" } else { b"MM" });
    b[2..4].copy_from_slice(&u16b(42));
    b[4..8].copy_from_slice(&u32b(8));
    b[8..10].copy_from_slice(&u16b(fields.len() as u16));
    for (i, (tag, kind, raw)) in fields.into_iter().enumerate() {
        let p = 10 + i * 12;
        b[p..p + 2].copy_from_slice(&u16b(tag));
        b[p + 2..p + 4].copy_from_slice(&u16b(kind));
        b[p + 4..p + 8].copy_from_slice(&u32b(if kind == 2 { raw.len() as u32 } else { 1 }));
        if raw.len() <= 4 {
            b[p + 8..p + 8 + raw.len()].copy_from_slice(&raw);
        } else {
            let at = b.len();
            b[p + 8..p + 12].copy_from_slice(&u32b(at as u32));
            b.extend(raw);
        }
    }
    b
}
#[test]
fn both_endian_tiff_extract_exact_fields_and_never_follow_gps() {
    for le in [false, true] {
        let m = inspect(&tiff(le, true));
        assert_eq!(m.state, State::Read);
        assert!(m.valid());
        assert_eq!(
            (m.width, m.height, m.orientation),
            (Some(1600), Some(1000), Some(6))
        );
        assert_eq!((&*m.make, &*m.model, &*m.lens), ("Nikon", "Z8", "50mm"));
        let d = m.captured.unwrap();
        assert_eq!(d.local, "2026-08-20 06:30:00");
        assert_eq!(d.offset_minutes, Some(360));
        // Independent .NET DateTimeOffset oracle, not this parser's calendar code.
        assert_eq!(d.utc_ms, Some(1787185800000));
    }
}
#[test]
fn jpeg_container_size_wins_and_unknown_zone_stays_unknown() {
    let t = tiff(true, false);
    let mut j = vec![255, 216, 255, 192, 0, 7, 8, 0, 20, 0, 30, 255, 225];
    j.extend(((t.len() + 8) as u16).to_be_bytes());
    j.extend(b"Exif\0\0");
    j.extend(t);
    j.extend([255, 218]);
    let m = inspect(&j);
    assert_eq!(m.state, State::Read);
    assert_eq!((m.width, m.height), (Some(30), Some(20)));
    let d = m.captured.unwrap();
    assert_eq!(d.offset_minutes, None);
    assert_eq!(d.utc_ms, None);
}
#[test]
fn dates_validate_calendar_offsets_and_do_not_assume_host_zone() {
    let mut malformed = tiff(true, true);
    let at = malformed
        .windows(19)
        .position(|w| w == b"2026:08:20 06:30:00")
        .unwrap();
    malformed[at + 4] = b'X';
    assert!(inspect(&malformed).captured.is_none());
    assert_eq!(
        capture("1970-01-01 00:00:00", Some(0)).unwrap().utc_ms,
        Some(0)
    );
    assert_eq!(
        capture("1969-12-31 23:59:59", Some(0)).unwrap().utc_ms,
        Some(-1000)
    );
    assert!(capture("2024-02-29 00:00:00", None).is_some());
    for s in [
        "2023-02-29 00:00:00",
        "2026-00-01 00:00:00",
        "2026-01-01 24:00:00",
        "xxxx-01-01 00:00:00",
    ] {
        assert!(capture(s, None).is_none());
    }
    assert!(capture("2026-01-01 00:00:00", Some(841)).is_none());
}
#[test]
fn truncated_cyclic_and_hostile_headers_are_bounded_and_never_panic() {
    let t = tiff(true, true);
    for n in 0..t.len() {
        let _ = inspect(&t[..n]);
    }
    let mut cyc = b"II*\0\x08\0\0\0\x01\0\x69\x87\x04\0\x01\0\0\0\x08\0\0\0\0\0\0\0".to_vec();
    assert_eq!(inspect(&cyc).state, State::Invalid);
    for i in 0..cyc.len() {
        let old = cyc[i];
        for v in [0, 1, 127, 255] {
            cyc[i] = v;
            let _ = inspect(&cyc);
        }
        cyc[i] = old;
    }
    let mut huge = b"II*\0".to_vec();
    huge.extend([255; 4]);
    assert_eq!(inspect(&huge).state, State::Invalid);
    assert_eq!(
        inspect(b"not a supported photo header").state,
        State::Unsupported
    );
}
#[test]
fn read_is_cancellable_and_never_changes_source() {
    let p = std::env::temp_dir().join(format!(
        "focusview-metadata-{}-{}.tif",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let bytes = tiff(true, true);
    std::fs::write(&p, &bytes).unwrap();
    assert!(read_photo(&p, &AtomicBool::new(true)).is_err());
    assert_eq!(
        read_photo(&p, &AtomicBool::new(false)).unwrap().make,
        "Nikon"
    );
    assert_eq!(std::fs::read(&p).unwrap(), bytes);
    std::fs::remove_file(p).unwrap();
}
#[test]
fn independent_png_ihdr_crc_and_malformed_order_are_checked() {
    // Python struct/zlib-generated IHDR, independent of the metadata reader.
    let h = "89504e470d0a1a0a0000000d4948445200000640000003e808020000000919a5d40000000049444154";
    let b: Vec<_> = (0..h.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap())
        .collect();
    let m = inspect(&b);
    assert_eq!(m.state, State::Read);
    assert_eq!((m.width, m.height), (Some(1600), Some(1000)));
    let mut bad = b.clone();
    bad[20] ^= 1;
    assert_eq!(inspect(&bad).state, State::Invalid);
    assert_eq!(
        inspect(b"\x89PNG\r\n\x1a\n\0\0\0\0IDAT").state,
        State::Invalid
    );
}
#[test]
fn declared_offsets_past_the_header_budget_are_refused_even_with_more_input() {
    let mut b = vec![0u8; HEADER_BYTES + 100];
    b[..10].copy_from_slice(b"II*\0\x08\0\0\0\x01\0");
    b[10..12].copy_from_slice(&0x10fu16.to_le_bytes());
    b[12..14].copy_from_slice(&2u16.to_le_bytes());
    b[14..18].copy_from_slice(&6u32.to_le_bytes());
    b[18..22].copy_from_slice(&((HEADER_BYTES + 20) as u32).to_le_bytes());
    assert_eq!(inspect(&b).state, State::Invalid);
}
#[test]
fn short_reads_obey_the_exact_byte_cap_and_inflight_cancellation() {
    struct Short<'a> {
        count: usize,
        cancel: &'a AtomicBool,
        stop_after: usize,
    }
    impl Read for Short<'_> {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            let n = b.len().min(13);
            b[..n].fill(0);
            self.count += n;
            if self.count >= self.stop_after {
                self.cancel.store(true, Ordering::Release);
            }
            Ok(n)
        }
    }
    let cancel = AtomicBool::new(false);
    let mut stream = Short {
        count: 0,
        cancel: &cancel,
        stop_after: usize::MAX,
    };
    assert_eq!(
        read_prefix(&mut stream, &cancel).unwrap().len(),
        HEADER_BYTES
    );
    assert_eq!(stream.count, HEADER_BYTES);
    let mut stream = Short {
        count: 0,
        cancel: &cancel,
        stop_after: 26,
    };
    assert!(read_prefix(&mut stream, &cancel).is_err());
    assert_eq!(stream.count, 26);
}
