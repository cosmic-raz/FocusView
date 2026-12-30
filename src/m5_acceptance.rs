//! Explicit local acceptance/measurement against disposable known fixtures.
//! These ignored helpers are not part of the regular passing-test total.
use focusview_media::{InitialMediaSettings, MediaEngine, MediaKind};
use std::{
    path::Path,
    time::{Duration, Instant},
};
use windows::Win32::System::{
    ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
    Threading::{GetCurrentProcess, GetProcessHandleCount},
};

pub(crate) fn resources() -> (usize, u32) {
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    memory.cb = std::mem::size_of_val(&memory) as u32;
    let mut handles = 0;
    // SAFETY: the pseudo-handle names this test process; initialized buffers
    // have the exact SDK size and live through these read-only queries.
    unsafe {
        let process = GetCurrentProcess();
        GetProcessMemoryInfo(
            process,
            (&mut memory as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
            memory.cb,
        )
        .unwrap();
        GetProcessHandleCount(process, &mut handles).unwrap();
    }
    (memory.PrivateUsage, handles)
}

#[test]
#[ignore = "manual codec-only resource isolation against local fixtures"]
fn native_still_resource_isolation() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("artifacts/m5-native-acceptance-20261023/format-fixtures");
    let mut baseline = 0;
    for n in 0..64 {
        let frame = crate::windows_imaging::decode_preview(
            &root.join("avif-patches.avif"),
            256,
            100_000_000,
            || false,
        )
        .unwrap()
        .unwrap();
        assert_eq!(frame.width, 240);
        if n == 15 {
            baseline = resources().1;
        }
        if n % 8 == 7 {
            println!("STILL_RESOURCE {} {:?}", n + 1, resources());
        }
    }
    assert!(resources().1 <= baseline + 8, "AVIF codec handle growth");
}

#[test]
#[ignore = "manual libmpv worker shutdown; requires local libmpv-2.dll and fixture"]
fn native_pool_shutdown_drains_owned_threads() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("artifacts/m5-video-native-1792743997784/motion-tone-12s.mp4");
    let init = InitialMediaSettings {
        muted: true,
        ..Default::default()
    };
    for _ in 0..3 {
        let mut engine = MediaEngine::start(source.clone(), MediaKind::Video, None, init, || {})
            .expect("libmpv engine started");
        let deadline = Instant::now() + Duration::from_secs(15);
        while !engine.status().opened {
            assert!(engine.status().error.is_none());
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        engine.shutdown();
    }
    println!("LIBMPV_SHUTDOWN_ACCEPTED=all engine workers joined cleanly");
}

#[test]
#[ignore = "manual mixed real-codec replacement/resource acceptance; local fixtures required"]
fn native_mixed_media_replacement_soak() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = repo.join("artifacts/m5-video-native-1792743997784");
    let formats = repo.join("artifacts/m5-native-acceptance-20261023/format-fixtures");
    let animations = repo.join("artifacts/m5-native-acceptance-20261023/animation-fixtures");
    let result = repo.join("artifacts/m5-continue-20261023");
    std::fs::create_dir_all(&result).unwrap();
    let mut report = String::from("cycle,first_open_ms,private_bytes,handles\n");
    let mut baseline = None;
    let started = Instant::now();
    let init = InitialMediaSettings {
        muted: true,
        ..Default::default()
    };
    for cycle in 0..64 {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(15);
        let mut engine = MediaEngine::start(
            root.join("motion-tone-12s.mp4"),
            MediaKind::Video,
            None,
            init,
            || {},
        )
        .unwrap();
        let mut first = 0.0;
        if cycle % 4 == 0 {
            while !engine.status().opened {
                let status = engine.status();
                assert!(status.error.is_none(), "{status:?}");
                assert!(Instant::now() < deadline, "media did not open");
                std::thread::sleep(Duration::from_millis(10));
            }
            first = start.elapsed().as_secs_f64() * 1000.0;
            let png = crate::windows_imaging::decode_preview(
                &formats.join("linear-icc.png"),
                256,
                100_000_000,
                || false,
            )
            .unwrap()
            .unwrap();
            assert!((i16::from(png.rgba[0]) - 188).abs() <= 2);
            let avif = crate::windows_imaging::decode_preview(
                &formats.join("avif-patches.avif"),
                256,
                100_000_000,
                || false,
            )
            .unwrap()
            .unwrap();
            assert!((i16::from(avif.rgba[0]) - 128).abs() <= 2);
            let animation =
                crate::m5_animation::decode(&animations.join("infinite.webp"), || false)
                    .unwrap()
                    .unwrap();
            assert_eq!(animation.frames.len(), 3);
            engine.seek(Duration::from_secs(2));
            engine.set_rate(2.0);
            std::thread::sleep(Duration::from_millis(250));
            assert!(engine.status().error.is_none());
        } else {
            std::thread::sleep(Duration::from_millis(15));
        }
        engine.shutdown();
        if cycle % 8 == 7 {
            let (private, handles) = resources();
            if cycle == 15 {
                baseline = Some((private, handles));
            }
            report.push_str(&format!("{cycle},{first:.3},{private},{handles}\n"));
        } else {
            report.push_str(&format!("{cycle},{first:.3},0,0\n"));
        }
    }
    let (private, handles) = resources();
    let (warm_private, warm_handles) = baseline.unwrap();
    std::fs::write(result.join("native-mixed-soak.csv"), report).unwrap();
    assert!(
        handles <= warm_handles + 32,
        "post-warmup handle growth: {warm_handles}->{handles}"
    );
    assert!(
        private <= warm_private + 64 * 1024 * 1024,
        "post-warmup private memory growth: {warm_private}->{private}"
    );
    println!(
        "MIXED_SOAK_ACCEPTED=64 replacements; elapsed={:.2}s; private={warm_private}->{private}; handles={warm_handles}->{handles}",
        started.elapsed().as_secs_f64()
    );
}
