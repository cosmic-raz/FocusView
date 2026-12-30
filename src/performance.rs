//! Opt-in, bounded diagnostics for folder commits and paint-command submission.
//! Normal launches neither open a log nor change preferences.
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const MAX_EVENTS: usize = 512;

struct Request {
    generation: u64,
    path: PathBuf,
    started: Instant,
    preview: bool,
    fit: bool,
    full: bool,
}

struct Session {
    file: File,
    started: Instant,
    requests: [Option<Request>; 2],
    events: usize,
}

impl Session {
    fn write(&mut self, name: &str, fields: std::fmt::Arguments<'_>) {
        if self.events >= MAX_EVENTS {
            return;
        }
        let main_ms = self.started.elapsed().as_secs_f64() * 1000.0;
        let utc_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64()
            * 1000.0;
        let line = format!(
            "{{\"schema\":1,\"pid\":{},\"utc_ms\":{utc_ms:.3},\"name\":\"{name}\",\"main_ms\":{main_ms:.3},{fields}}}\n",
            std::process::id(),
        );
        self.events += 1;
        if let Err(error) = self.file.write_all(line.as_bytes()) {
            // A failed diagnostic session must be invalidated. Do not retry disk
            // I/O on subsequent frames.
            self.events = MAX_EVENTS;
            tracing::error!(%error, "performance trace write failed; session invalid");
        }
    }
}

#[derive(Default)]
pub struct Trace {
    session: Option<Mutex<Session>>,
    actual_size: bool,
}

impl Trace {
    pub fn from_env() -> io::Result<Self> {
        match std::env::var_os("FOCUSVIEW_PERF_LOG") {
            Some(path) => {
                let mut trace = Self::open(Path::new(&path))?;
                trace.actual_size = std::env::var_os("FOCUSVIEW_PERF_FIT").as_deref()
                    != Some(std::ffi::OsStr::new("1"));
                Ok(trace)
            }
            None => Ok(Self::default()),
        }
    }

    fn open(path: &Path) -> io::Result<Self> {
        if !path.is_absolute() || path.extension().is_none_or(|ext| ext != "jsonl") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "FOCUSVIEW_PERF_LOG must be an absolute, new .jsonl file",
            ));
        }
        let file = OpenOptions::new().write(true).create_new(true).open(path)?;
        Ok(Self {
            session: Some(Mutex::new(Session {
                file,
                started: Instant::now(),
                requests: [None, None],
                events: 0,
            })),
            actual_size: true,
        })
    }

    pub fn active(&self) -> bool {
        self.session.is_some()
    }

    pub fn actual_size(&self) -> bool {
        self.actual_size
    }

    pub fn begin(&self, pane: usize, generation: u64, path: &Path) {
        let Some(session) = &self.session else { return };
        let mut session = session.lock().unwrap_or_else(|e| e.into_inner());
        session.requests[pane] = Some(Request {
            generation,
            path: path.to_owned(),
            started: Instant::now(),
            preview: false,
            fit: false,
            full: false,
        });
    }

    pub fn folder_committed(&self, generation: u64, count: usize) {
        let Some(session) = &self.session else { return };
        session.lock().unwrap_or_else(|e| e.into_inner()).write(
            "app.folder-session-ready",
            format_args!("\"generation\":{generation},\"media_count\":{count}"),
        );
    }

    pub fn retain_on_rescan(&self, pane: usize, generation: u64, path: &Path) {
        let Some(session) = &self.session else { return };
        let mut session = session.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(request) = &mut session.requests[pane]
            && crate::live_folder::same_path(path, &request.path)
        {
            request.generation = generation;
        }
    }

    pub fn startup_arrow(&self, direction: isize, dispatched: bool) {
        let Some(session) = &self.session else { return };
        session.lock().unwrap_or_else(|e| e.into_inner()).write(
            if dispatched {
                "app.startup-arrow-dispatched"
            } else {
                "app.startup-arrow-deferred"
            },
            format_args!("\"direction\":{direction}"),
        );
    }

    pub fn texture_ready(
        &self,
        pane: usize,
        generation: u64,
        provisional: bool,
        decode_ms: u64,
        prepare_ms: u64,
    ) {
        let Some(session) = &self.session else { return };
        let mut session = session.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(request) = &session.requests[pane]
            && generation == request.generation
        {
            let request_ms = request.started.elapsed().as_secs_f64() * 1000.0;
            session.write(
                "image.texture-ready",
                format_args!("\"request_ms\":{request_ms:.3},\"pane\":{pane},\"generation\":{generation},\"provisional\":{provisional},\"worker_ms\":{decode_ms},\"texture_prepare_ms\":{prepare_ms}"),
            );
        }
    }

    pub fn painted(
        &self,
        pane: usize,
        generation: u64,
        path: &Path,
        decoded: [usize; 2],
        source: [u32; 2],
        provisional: bool,
    ) {
        let Some(session) = &self.session else { return };
        let mut session = session.lock().unwrap_or_else(|e| e.into_inner());
        if session.events >= MAX_EVENTS {
            return;
        }
        let Some(request) = &mut session.requests[pane] else {
            return;
        };
        if generation != request.generation || !crate::live_folder::same_path(path, &request.path) {
            return;
        }
        let full = decoded == [source[0] as usize, source[1] as usize];
        if request.full || (!full && (request.fit || (provisional && request.preview))) {
            return;
        }
        let followed_preview = request.preview;
        request.preview = true;
        request.fit |= !provisional;
        request.full = full;
        let request_ms = request.started.elapsed().as_secs_f64() * 1000.0;
        let name = if full {
            "image.full-submitted"
        } else if followed_preview {
            "image.fit-submitted"
        } else {
            "image.preview-submitted"
        };
        session.write(
            name,
            format_args!(
                "\"request_ms\":{request_ms:.3},\"pane\":{pane},\"generation\":{generation},\"decoded\":[{},{}],\"source\":[{},{}]",
                decoded[0], decoded[1], source[0], source[1],
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trace_refuses_relative_or_wrong_extension_and_preserves_existing_file() {
        assert!(Trace::open(Path::new("relative.jsonl")).is_err());
        let path =
            std::env::temp_dir().join(format!("focusview-trace-{}.jsonl", std::process::id()));
        std::fs::write(&path, "existing evidence").unwrap();
        assert!(Trace::open(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "existing evidence");
        assert!(Trace::open(&path.with_extension("txt")).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn only_current_image_emits_once_per_stage_and_log_is_bounded() {
        let path =
            std::env::temp_dir().join(format!("focusview-submission-{}.jsonl", std::process::id()));
        let trace = Trace::open(&path).unwrap();
        let source = Path::new("fixture.png");
        trace.begin(0, 2, source);
        trace.painted(0, 1, source, [8, 8], [16, 16], true);
        trace.painted(0, 2, Path::new("stale.png"), [8, 8], [16, 16], true);
        for _ in 0..3 {
            trace.painted(0, 2, source, [8, 8], [16, 16], true);
        }
        for _ in 0..3 {
            trace.painted(0, 2, source, [12, 12], [16, 16], false);
        }
        trace.retain_on_rescan(0, 3, source);
        trace.painted(0, 2, source, [16, 16], [16, 16], false);
        for _ in 0..3 {
            trace.painted(0, 3, source, [16, 16], [16, 16], false);
        }
        let log = std::fs::read_to_string(&path).unwrap();
        assert_eq!(log.lines().count(), 3);
        assert!(
            log.lines()
                .next()
                .unwrap()
                .contains("image.preview-submitted")
        );
        assert!(log.lines().nth(1).unwrap().contains("image.fit-submitted"));
        assert!(log.lines().nth(2).unwrap().contains("image.full-submitted"));
        assert!(!log.contains("fixture.png"));
        trace.folder_committed(1, 10000);
        let log = std::fs::read_to_string(&path).unwrap();
        let committed: serde_json::Value =
            serde_json::from_str(log.lines().last().unwrap()).unwrap();
        assert_eq!(committed["name"], "app.folder-session-ready");
        assert_eq!(committed["media_count"], 10000);
        for generation in 4..MAX_EVENTS as u64 + 20 {
            trace.begin(0, generation, source);
            trace.painted(0, generation, source, [16, 16], [16, 16], false);
        }
        assert_eq!(
            std::fs::read_to_string(&path).unwrap().lines().count(),
            MAX_EVENTS
        );
        drop(trace);
        std::fs::remove_file(path).unwrap();
    }
}
