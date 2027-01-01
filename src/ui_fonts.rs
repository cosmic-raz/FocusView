//! Lazy OS font fallback for visible text. Font files are read-only, never shipped.
use eframe::egui::{self, FontData, FontFamily, FontId};
use std::{
    io::Read,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

const FONT_LIMIT: usize = 32 * 1024 * 1024;
const TOTAL_LIMIT: usize = 64 * 1024 * 1024;
const CJK: u8 = 1;
const KOREAN: u8 = 2;
const INDIC: u8 = 4;
fn requests() -> egui::Id {
    egui::Id::new("system-fallback-font-requests")
}
fn attempts() -> egui::Id {
    egui::Id::new("system-fallback-font-attempts")
}
fn group(c: char) -> u8 {
    match c as u32 {
        0x1100..=0x11ff | 0x3130..=0x318f | 0xac00..=0xd7af => KOREAN,
        0x3040..=0x30ff | 0x3400..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x323af => CJK,
        0x0900..=0x0dff | 0x1cd0..=0x1cff => INDIC,
        _ => 0,
    }
}
/// Called only for visible text, after egui starts its pass. ASCII is free.
pub fn request(ctx: &egui::Context, text: &str) {
    if text.is_ascii() {
        return;
    }
    let attempted = ctx.data(|d| d.get_temp::<u8>(attempts()).unwrap_or(0));
    let needed = ctx.fonts_mut(|fonts| {
        text.chars().fold(0, |bits, c| {
            let group = group(c);
            if group & !attempted != 0 && !fonts.has_glyph(&FontId::proportional(13.), c) {
                bits | group
            } else {
                bits
            }
        })
    });
    if needed != 0 {
        ctx.data_mut(|d| {
            let old = d.get_temp::<u8>(requests()).unwrap_or(0);
            d.insert_temp(requests(), old | needed);
        });
        ctx.request_repaint();
    }
}

struct Task {
    cancel: Arc<AtomicBool>,
    result: mpsc::Receiver<Option<(String, Vec<u8>)>>,
    join: Option<thread::JoinHandle<()>>,
}
impl Task {
    fn start_with(
        ctx: egui::Context,
        group: u8,
        remaining: usize,
        read: impl FnOnce(u8, usize, &AtomicBool) -> Option<(String, Vec<u8>)> + Send + 'static,
    ) -> std::io::Result<Self> {
        let cancel = Arc::new(AtomicBool::new(false));
        let stopped = cancel.clone();
        let (tx, result) = mpsc::sync_channel(1);
        let join = thread::Builder::new()
            .name("focusview-font-fallback".into())
            .spawn(move || {
                let loaded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    read(group, remaining, &stopped)
                }))
                .unwrap_or(None);
                if !stopped.load(Ordering::Acquire) {
                    let _ = tx.try_send(loaded);
                }
                ctx.request_repaint();
            })?;
        Ok(Self {
            cancel,
            result,
            join: Some(join),
        })
    }
    fn stopped(&mut self) -> bool {
        if self
            .join
            .as_ref()
            .is_some_and(thread::JoinHandle::is_finished)
            && let Some(join) = self.join.take()
        {
            let _ = join.join();
        }
        self.join.is_none()
    }
}
impl Drop for Task {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
#[derive(Default)]
pub struct Fallbacks {
    attempted: u8,
    pending: u8,
    bytes: usize,
    task: Option<Task>,
    closing: bool,
}
impl Fallbacks {
    pub fn poll(&mut self, ctx: &egui::Context) {
        if self.closing {
            return;
        }
        let absorbed = ctx.data_mut(|d| d.remove_temp::<u8>(requests()).unwrap_or(0));
        if absorbed != 0 {
            self.pending |= absorbed;
            ctx.data_mut(|d| d.insert_temp(attempts(), self.attempted | self.pending));
        }
        if let Some(task) = &mut self.task {
            if !task.stopped() {
                return;
            }
            match task.result.try_recv() {
                Ok(result) => {
                    self.task = None; // Reap the one worker before admitting another.
                    if let Some((name, bytes)) = result {
                        self.bytes += bytes.len();
                        let mut definitions = ctx.fonts(|f| f.definitions().clone());
                        definitions
                            .font_data
                            .insert(name.clone(), FontData::from_owned(bytes).into());
                        for family in [FontFamily::Proportional, FontFamily::Monospace] {
                            definitions
                                .families
                                .entry(family)
                                .or_default()
                                .push(name.clone());
                        }
                        ctx.set_fonts(definitions);
                        ctx.request_repaint();
                    }
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => self.task = None,
            }
        }
        let next = self.pending & !self.attempted;
        if next == 0 {
            return;
        }
        let group = 1 << next.trailing_zeros();
        self.attempted |= group;
        ctx.data_mut(|d| d.insert_temp(attempts(), self.attempted | self.pending));
        let remaining = TOTAL_LIMIT.saturating_sub(self.bytes).min(FONT_LIMIT);
        if remaining == 0 {
            return;
        }
        self.task = Task::start_with(ctx.clone(), group, remaining, load).ok();
    }
    pub fn guard_close(&mut self, requested: bool) -> Option<bool> {
        if !requested {
            return None;
        }
        self.closing = true;
        self.pending = 0;
        if let Some(task) = &mut self.task {
            task.cancel.store(true, Ordering::Release);
            if !task.stopped() {
                return Some(false);
            }
        }
        self.task = None;
        Some(true)
    }
}
fn load(group: u8, limit: usize, cancel: &AtomicBool) -> Option<(String, Vec<u8>)> {
    #[cfg(windows)]
    let directory = std::path::PathBuf::from(
        std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into()),
    )
    .join("Fonts");
    #[cfg(not(windows))]
    let directory = std::path::PathBuf::from("/nonexistent-focusview-system-fonts");
    let names: &[&str] = match group {
        CJK => &["msyh.ttc", "YuGothM.ttc", "simsun.ttc"],
        KOREAN => &["malgun.ttf"],
        INDIC => &["Nirmala.ttc", "Nirmala.ttf"],
        _ => &[],
    };
    for name in names {
        if cancel.load(Ordering::Acquire) {
            return None;
        }
        let Ok(mut file) = std::fs::File::open(directory.join(name)) else {
            continue;
        };
        let Ok(metadata) = file.metadata() else {
            continue;
        };
        if !metadata.is_file() || metadata.len() == 0 || metadata.len() > limit as u64 {
            continue;
        }
        let mut bytes = Vec::with_capacity(metadata.len() as usize);
        let mut block = [0_u8; 64 * 1024];
        loop {
            if cancel.load(Ordering::Acquire) {
                return None;
            }
            let count = file.read(&mut block).ok()?;
            if count == 0 {
                break;
            }
            if bytes.len().saturating_add(count) > limit {
                return None;
            }
            bytes.extend_from_slice(&block[..count]);
        }
        return Some((format!("focusview-system-{name}"), bytes));
    }
    None
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn visible_non_latin_text_loads_bounded_system_fallback_without_startup_work() {
        let ctx = egui::Context::default();
        let mut fonts = Fallbacks::default();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            fonts.poll(ui.ctx());
            request(ui.ctx(), "ordinary-file.png");
        });
        out.textures_delta.clear();
        assert!(fonts.task.is_none() && fonts.attempted == 0 && fonts.bytes == 0);
        let text = "中文图像 日本語 한국어 বাংলা चित्र";
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                fonts.poll(ui.ctx());
                request(ui.ctx(), text);
                ui.label(text);
            });
            out.textures_delta.clear();
            let supported = ctx.fonts_mut(|f| f.has_glyphs(&FontId::proportional(13.), text));
            if supported {
                break;
            }
            assert!(
                std::time::Instant::now() < end,
                "OS font fallback did not cover text; attempted={}, bytes={}",
                fonts.attempted,
                fonts.bytes
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(fonts.bytes > 0 && fonts.bytes <= TOTAL_LIMIT);
        assert!(fonts.task.is_none());
        let bytes = fonts.bytes;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            request(ui.ctx(), text);
            fonts.poll(ui.ctx());
        });
        out.textures_delta.clear();
        assert_eq!(
            fonts.bytes, bytes,
            "already covered text must not reload fonts"
        );
        assert!(fonts.task.is_none());
    }
}

#[cfg(test)]
#[path = "ui_fonts_lifecycle_tests.rs"]
mod lifecycle_tests;
