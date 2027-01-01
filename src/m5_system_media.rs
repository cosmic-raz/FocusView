//! Windows System Media Transport Controls (SMTC) integration for `focusview-media`.
//!
//! Binds directly to FocusView's main Win32 `HWND` via `ISystemMediaTransportControlsInterop`,
//! dispatches Play/Pause directly to `MediaControlHandle` for zero-latency `mpv_wakeup`
//! (even while minimized), queues Next/Previous track advances for `Viewer::logic`,
//! and uses bounded retry backoff instead of permanently disabling on transient WinRT errors.

use eframe::egui;
use focusview_media::{MediaKind, MediaStatus, MediaTags, engine::MediaControlHandle};
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows::{
    Foundation::TypedEventHandler,
    Media::{
        MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls,
        SystemMediaTransportControlsButton as Button,
        SystemMediaTransportControlsButtonPressedEventArgs,
    },
    Win32::{Foundation::HWND, System::WinRT::ISystemMediaTransportControlsInterop},
    core::HSTRING,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SystemPolicy {
    pub enabled: bool,
    pub previous: bool,
    pub next: bool,
}

#[derive(Default)]
pub(crate) struct SharedSmtcState {
    pub policy: SystemPolicy,
    pub opened: bool,
    pub has_error: bool,
    pub control: Option<MediaControlHandle>,
    /// `Some(true)` => Next track, `Some(false)` => Previous track.
    pub pending_track: Option<bool>,
    /// Recorded in headless tests when `control` is `None`: `Some(true)` => Play, `Some(false)` => Pause.
    pub last_transport: Option<bool>,
}

pub(crate) fn accept_button(state: &mut SharedSmtcState, button: Button) -> bool {
    if !state.policy.enabled || !state.opened || state.has_error {
        return false;
    }
    match button {
        Button::Play => {
            if let Some(ctrl) = &state.control {
                ctrl.play();
            }
            state.last_transport = Some(true);
        }
        Button::Pause => {
            if let Some(ctrl) = &state.control {
                ctrl.pause();
            }
            state.last_transport = Some(false);
        }
        Button::Next if state.policy.next => {
            state.pending_track = Some(true);
        }
        Button::Previous if state.policy.previous => {
            state.pending_track = Some(false);
        }
        _ => return false,
    }
    true
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PublishedMeta {
    kind: MediaKind,
    title: String,
    artist: String,
    album: String,
}

struct ActiveControls {
    controls: SystemMediaTransportControls,
    token: Option<i64>,
    last_transport: Option<(SystemPolicy, bool)>,
    last_meta: Option<PublishedMeta>,
}

impl Drop for ActiveControls {
    fn drop(&mut self) {
        let _ = self.controls.SetIsEnabled(false);
        if let Some(token) = self.token.take() {
            let _ = self.controls.RemoveButtonPressed(token);
        }
        let _ = self.controls.SetPlaybackStatus(MediaPlaybackStatus::Closed);
        if let Ok(updater) = self.controls.DisplayUpdater() {
            let _ = updater.ClearAll();
            let _ = updater.Update();
        }
    }
}

pub struct SystemMediaBridge {
    hwnd: Option<usize>,
    shared: Arc<Mutex<SharedSmtcState>>,
    active: Option<ActiveControls>,
    failures: u32,
    next_retry_at: Option<Instant>,
}

impl SystemMediaBridge {
    pub fn new(hwnd: Option<usize>) -> Self {
        Self {
            hwnd: hwnd.filter(|&h| h != 0),
            shared: Arc::new(Mutex::new(SharedSmtcState::default())),
            active: None,
            failures: 0,
            next_retry_at: None,
        }
    }

    pub fn take_track_step(&self) -> Option<bool> {
        self.shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pending_track
            .take()
    }

    pub fn clear(&mut self) {
        {
            let mut guard = self
                .shared
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.policy = SystemPolicy::default();
            guard.opened = false;
            guard.control = None;
            guard.pending_track = None;
        }
        if let Some(active) = &mut self.active {
            let _ = active.controls.SetIsEnabled(false);
            let _ = active
                .controls
                .SetPlaybackStatus(MediaPlaybackStatus::Closed);
            active.last_transport = None;
            active.last_meta = None;
        }
    }

    pub fn sync(
        &mut self,
        ctx: &egui::Context,
        policy: SystemPolicy,
        path: &Path,
        status: &MediaStatus,
        control: Option<MediaControlHandle>,
    ) {
        {
            let mut guard = self
                .shared
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.policy = policy;
            guard.opened = status.opened;
            guard.has_error = status.error.is_some();
            guard.control = control;
        }

        let eligible = policy.enabled && status.opened && status.error.is_none();
        if !eligible {
            self.clear();
            return;
        }

        let Some(hwnd_val) = self.hwnd else {
            return;
        };

        let now = Instant::now();
        if self.next_retry_at.is_some_and(|retry| now < retry) {
            return;
        }

        if self.active.is_none() {
            match Self::open_controls(hwnd_val, &self.shared, ctx.clone()) {
                Ok(controls) => {
                    self.active = Some(controls);
                    self.failures = 0;
                    self.next_retry_at = None;
                }
                Err(error) => {
                    self.schedule_retry(now);
                    tracing::debug!(%error, "Windows SMTC open failed transiently; will retry");
                    return;
                }
            }
        }

        let meta = build_published_meta(path, status.kind, &status.media_title, &status.tags);
        if let Some(active) = &mut self.active {
            if let Err(error) = Self::apply_update(active, policy, status.playing, meta) {
                // Reset cached state so next sync retries, with bounded backoff instead of permanent disable!
                active.last_transport = None;
                active.last_meta = None;
                self.schedule_retry(now);
                tracing::debug!(%error, "Windows SMTC update failed transiently; will retry");
            } else {
                self.failures = 0;
                self.next_retry_at = None;
            }
        }
    }

    fn schedule_retry(&mut self, now: Instant) {
        let shift = self.failures.min(4);
        self.failures = self.failures.saturating_add(1);
        self.next_retry_at = Some(now + Duration::from_millis(500 * (1u64 << shift)));
    }

    fn open_controls(
        hwnd_val: usize,
        shared: &Arc<Mutex<SharedSmtcState>>,
        ctx: egui::Context,
    ) -> windows::core::Result<ActiveControls> {
        let interop: ISystemMediaTransportControlsInterop = windows::core::factory::<
            SystemMediaTransportControls,
            ISystemMediaTransportControlsInterop,
        >()?;
        // SAFETY: `hwnd_val` is FocusView's live top-level Win32 window handle.
        let controls: SystemMediaTransportControls =
            unsafe { interop.GetForWindow(HWND(hwnd_val as *mut _)) }?;

        let weak = Arc::downgrade(shared);
        let handler = TypedEventHandler::<
            SystemMediaTransportControls,
            SystemMediaTransportControlsButtonPressedEventArgs,
        >::new(move |_, args| {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if let (Some(shared), Some(button)) =
                    (weak.upgrade(), args.as_ref().and_then(|a| a.Button().ok()))
                {
                    let mut state = shared
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if accept_button(&mut state, button) {
                        drop(state);
                        ctx.request_repaint();
                    }
                }
            }));
            Ok(())
        });
        let token = controls.ButtonPressed(&handler)?;
        Ok(ActiveControls {
            controls,
            token: Some(token),
            last_transport: None,
            last_meta: None,
        })
    }

    fn apply_update(
        active: &mut ActiveControls,
        policy: SystemPolicy,
        playing: bool,
        meta: PublishedMeta,
    ) -> windows::core::Result<()> {
        if active.last_meta.as_ref() != Some(&meta) {
            let updater = active.controls.DisplayUpdater()?;
            updater.ClearAll()?;
            match meta.kind {
                MediaKind::Video => {
                    updater.SetType(MediaPlaybackType::Video)?;
                    updater
                        .VideoProperties()?
                        .SetTitle(&HSTRING::from(meta.title.as_str()))?;
                }
                MediaKind::Audio => {
                    updater.SetType(MediaPlaybackType::Music)?;
                    let music = updater.MusicProperties()?;
                    music.SetTitle(&HSTRING::from(meta.title.as_str()))?;
                    if !meta.artist.is_empty() {
                        music.SetArtist(&HSTRING::from(meta.artist.as_str()))?;
                    }
                    if !meta.album.is_empty() {
                        music.SetAlbumTitle(&HSTRING::from(meta.album.as_str()))?;
                    }
                }
            }
            updater.Update()?;
            active.last_meta = Some(meta);
        }

        if active.last_transport != Some((policy, playing)) {
            active.controls.SetIsPlayEnabled(true)?;
            active.controls.SetIsPauseEnabled(true)?;
            active.controls.SetIsNextEnabled(policy.next)?;
            active.controls.SetIsPreviousEnabled(policy.previous)?;
            active.controls.SetPlaybackStatus(if playing {
                MediaPlaybackStatus::Playing
            } else {
                MediaPlaybackStatus::Paused
            })?;
            active.controls.SetIsEnabled(true)?;
            active.last_transport = Some((policy, playing));
        }
        Ok(())
    }
}

fn build_published_meta(
    path: &Path,
    kind: MediaKind,
    media_title: &str,
    tags: &MediaTags,
) -> PublishedMeta {
    let fallback: String = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .chars()
        .filter(|c| !c.is_control())
        .take(256)
        .collect();
    let title = if !tags.title.is_empty() {
        tags.title.clone()
    } else if !media_title.is_empty() {
        media_title.to_owned()
    } else {
        fallback
    };
    PublishedMeta {
        kind,
        title,
        artist: tags.artist.clone(),
        album: tags.album.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_buttons_require_active_ready_source_and_queue_permission() {
        let mut s = SharedSmtcState::default();
        assert!(!accept_button(&mut s, Button::Play));
        s.policy.enabled = true;
        assert!(!accept_button(&mut s, Button::Play));
        s.opened = true;
        assert!(accept_button(&mut s, Button::Play));
        assert_eq!(s.last_transport.take(), Some(true));
        assert!(accept_button(&mut s, Button::Pause));
        assert_eq!(s.last_transport.take(), Some(false));
        assert!(!accept_button(&mut s, Button::Next));
        s.policy.next = true;
        assert!(accept_button(&mut s, Button::Next));
        assert_eq!(s.pending_track.take(), Some(true));
        s.policy.previous = true;
        assert!(accept_button(&mut s, Button::Previous));
        assert_eq!(s.pending_track.take(), Some(false));
        s.policy.enabled = false;
        assert!(!accept_button(&mut s, Button::Next));
        s.policy.enabled = true;
        s.has_error = true;
        assert!(!accept_button(&mut s, Button::Pause));
    }

    #[test]
    fn transient_smtc_failures_use_bounded_backoff_without_permanent_disable() {
        let mut bridge = SystemMediaBridge::new(None);
        let t0 = Instant::now();
        bridge.schedule_retry(t0);
        assert_eq!(bridge.failures, 1);
        assert_eq!(bridge.next_retry_at, Some(t0 + Duration::from_millis(500)));
        for _ in 0..10 {
            bridge.schedule_retry(t0);
        }
        // Capped at 500ms * 2^4 = 8000ms, never overflows or permanently disables.
        assert_eq!(bridge.next_retry_at, Some(t0 + Duration::from_millis(8000)));
    }
}
