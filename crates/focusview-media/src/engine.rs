//! Event-driven `libmpv` playback engine (0% idle CPU via `mpv_wait_event(-1.0)` + `mpv_wakeup`),
//! command coalescing, property observation, VLC-parity audio/video/subtitle controls,
//! non-clobbering PNG frame export, and clean joined shutdown.

use crate::{
    component::load_or_get_library,
    dsp::{
        AspectRatioOverride, AudioChannelMode, DeinterlaceMode, EqualizerConfig, VideoAdjustments,
        VideoCropPreset, build_mpv_af_filter, build_mpv_vf_filter, clamp_audio_delay_ms,
        clamp_rate, clamp_sub_delay_ms, clamp_sub_pos, clamp_sub_scale, clamp_video_zoom,
        clamp_volume_percent, delay_ms_to_seconds, normalize_video_rotate,
    },
    ffi::{
        MPV_END_FILE_REASON_EOF, MPV_END_FILE_REASON_ERROR, MPV_EVENT_AUDIO_RECONFIG,
        MPV_EVENT_END_FILE, MPV_EVENT_FILE_LOADED, MPV_EVENT_LOG_MESSAGE,
        MPV_EVENT_PLAYBACK_RESTART, MPV_EVENT_PROPERTY_CHANGE, MPV_EVENT_SHUTDOWN,
        MPV_EVENT_VIDEO_RECONFIG, MPV_FORMAT_DOUBLE, MPV_FORMAT_FLAG, MPV_FORMAT_INT64,
        MPV_FORMAT_NODE, MPV_FORMAT_STRING, MpvInstance, MpvLibrary, NodeValue, mpv_event,
        mpv_event_end_file, mpv_event_log_message, mpv_event_property, mpv_handle, mpv_node,
    },
};
use std::{
    collections::{BTreeMap, VecDeque},
    ffi::{CStr, c_int},
    fs,
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::SyncSender,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

static EXPORT_NONCE: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MediaKind {
    #[default]
    Video,
    Audio,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoTrackInfo {
    pub id: i64,
    pub label: String,
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub fps: Option<f64>,
    pub selected: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioTrackInfo {
    pub id: i64,
    pub label: String,
    pub codec: String,
    pub lang: String,
    pub selected: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioDeviceInfo {
    pub name: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubtitleTrackInfo {
    pub id: i64,
    pub label: String,
    pub codec: String,
    pub lang: String,
    pub external: bool,
    pub selected: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SubtitleChoice {
    #[default]
    Off,
    Track(i64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChapterInfo {
    pub index: usize,
    pub title: String,
    pub start: Duration,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaTags {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub year: String,
}

impl MediaTags {
    pub fn is_empty(&self) -> bool {
        self.title.is_empty()
            && self.artist.is_empty()
            && self.album.is_empty()
            && self.year.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InitialMediaSettings {
    pub volume_percent: f64,
    pub muted: bool,
    pub compare_muted: bool,
    pub rate: f64,
    pub equalizer: EqualizerConfig,
    pub normalize_loudness: bool,
    pub audio_channel_mode: AudioChannelMode,
    pub audio_delay_ms: i32,
    pub sub_delay_ms: i32,
    pub sub_scale: f64,
    pub sub_pos: i32,
    pub loop_file: bool,
    pub panscan_fill: bool,
    pub aspect_override: AspectRatioOverride,
    pub video_crop: VideoCropPreset,
    pub video_rotate: u16,
    pub flip_h: bool,
    pub flip_v: bool,
    pub video_zoom: f64,
    pub deinterlace: DeinterlaceMode,
    pub video_adjustments: VideoAdjustments,
    pub hwdec_enabled: bool,
    pub start_paused: bool,
    pub resume_position: Duration,
}

impl Default for InitialMediaSettings {
    fn default() -> Self {
        Self {
            volume_percent: 100.0,
            muted: false,
            compare_muted: false,
            rate: 1.0,
            equalizer: EqualizerConfig::default(),
            normalize_loudness: false,
            audio_channel_mode: AudioChannelMode::Auto,
            audio_delay_ms: 0,
            sub_delay_ms: 0,
            sub_scale: 1.0,
            sub_pos: 100,
            loop_file: false,
            panscan_fill: false,
            aspect_override: AspectRatioOverride::Default,
            video_crop: VideoCropPreset::Default,
            video_rotate: 0,
            flip_h: false,
            flip_v: false,
            video_zoom: 0.0,
            deinterlace: DeinterlaceMode::Off,
            video_adjustments: VideoAdjustments::default(),
            hwdec_enabled: true,
            start_paused: false,
            resume_position: Duration::ZERO,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MediaStatus {
    pub kind: MediaKind,
    pub opened: bool,
    pub vo_configured: bool,
    pub playing: bool,
    pub paused: bool,
    pub eof_reached: bool,
    pub seekable: bool,
    pub core_idle: bool,
    pub position: Duration,
    pub duration: Option<Duration>,
    pub volume_percent: f64,
    pub muted: bool,
    pub compare_muted: bool,
    pub rate: f64,
    pub loop_file: bool,
    pub ab_loop_a: Option<Duration>,
    pub ab_loop_b: Option<Duration>,
    pub video_width: u32,
    pub video_height: u32,
    pub video_aspect: Option<f64>,
    pub video_fps: Option<f64>,
    pub video_bitrate_bps: Option<u64>,
    pub audio_bitrate_bps: Option<u64>,
    pub hwdec_current: String,
    pub hwdec_enabled: bool,
    pub video_codec: String,
    pub audio_codec: String,
    pub audio_sample_rate: u32,
    pub audio_channels: u32,
    pub media_title: String,
    pub tags: MediaTags,
    pub video_tracks: Vec<VideoTrackInfo>,
    pub selected_video: Option<i64>,
    pub audio_tracks: Vec<AudioTrackInfo>,
    pub selected_audio: Option<i64>,
    pub audio_devices: Vec<AudioDeviceInfo>,
    pub audio_device: String,
    pub audio_channel_mode: AudioChannelMode,
    pub subtitle_tracks: Vec<SubtitleTrackInfo>,
    pub selected_subtitle: SubtitleChoice,
    pub sub_scale: f64,
    pub sub_pos: i32,
    pub chapters: Vec<ChapterInfo>,
    pub current_chapter: Option<usize>,
    pub equalizer: EqualizerConfig,
    pub normalize_loudness: bool,
    pub audio_delay_ms: i32,
    pub sub_delay_ms: i32,
    pub panscan_fill: bool,
    pub aspect_override: AspectRatioOverride,
    pub video_crop: VideoCropPreset,
    pub video_rotate: u16,
    pub flip_h: bool,
    pub flip_v: bool,
    pub video_zoom: f64,
    pub deinterlace: DeinterlaceMode,
    pub video_adjustments: VideoAdjustments,
    pub file_bytes: u64,
    pub notice: Option<String>,
    pub error: Option<String>,
}

impl Default for MediaStatus {
    fn default() -> Self {
        Self {
            kind: MediaKind::Video,
            opened: false,
            vo_configured: false,
            playing: false,
            paused: false,
            eof_reached: false,
            seekable: false,
            core_idle: true,
            position: Duration::ZERO,
            duration: None,
            volume_percent: 100.0,
            muted: false,
            compare_muted: false,
            rate: 1.0,
            loop_file: false,
            ab_loop_a: None,
            ab_loop_b: None,
            video_width: 0,
            video_height: 0,
            video_aspect: None,
            video_fps: None,
            video_bitrate_bps: None,
            audio_bitrate_bps: None,
            hwdec_current: String::new(),
            hwdec_enabled: true,
            video_codec: String::new(),
            audio_codec: String::new(),
            audio_sample_rate: 0,
            audio_channels: 0,
            media_title: String::new(),
            tags: MediaTags::default(),
            video_tracks: Vec::new(),
            selected_video: None,
            audio_tracks: Vec::new(),
            selected_audio: None,
            audio_devices: Vec::new(),
            audio_device: "auto".to_owned(),
            audio_channel_mode: AudioChannelMode::Auto,
            subtitle_tracks: Vec::new(),
            selected_subtitle: SubtitleChoice::Off,
            sub_scale: 1.0,
            sub_pos: 100,
            chapters: Vec::new(),
            current_chapter: None,
            equalizer: EqualizerConfig::default(),
            normalize_loudness: false,
            audio_delay_ms: 0,
            sub_delay_ms: 0,
            panscan_fill: false,
            aspect_override: AspectRatioOverride::Default,
            video_crop: VideoCropPreset::Default,
            video_rotate: 0,
            flip_h: false,
            flip_v: false,
            video_zoom: 0.0,
            deinterlace: DeinterlaceMode::Off,
            video_adjustments: VideoAdjustments::default(),
            file_bytes: 0,
            notice: None,
            error: None,
        }
    }
}

#[derive(Debug)]
pub enum MediaCommand {
    Play,
    Pause,
    TogglePause,
    StopAndRestart,
    Seek(Duration),
    SeekRelative(f64),
    FrameStep {
        forward: bool,
    },
    SetLoopFile(bool),
    SetAbLoopA,
    SetAbLoopB,
    ClearAbLoop,
    NextChapter,
    PreviousChapter,
    SetVolumePercent(f64),
    SetMuted(bool),
    ToggleMute,
    SetCompareMuted(bool),
    SetRate(f64),
    SetEqualizer(EqualizerConfig),
    SetNormalizeLoudness(bool),
    SetAudioDevice(String),
    SetAudioChannelMode(AudioChannelMode),
    SetAudioDelayMs(i32),
    SetSubDelayMs(i32),
    SetSubScale(f64),
    SetSubPos(i32),
    SetPanscanFill(bool),
    SetVideoTrack(Option<i64>),
    SetAspectOverride(AspectRatioOverride),
    SetVideoCrop(VideoCropPreset),
    SetVideoRotate(u16),
    SetVideoFlip {
        horizontal: bool,
        vertical: bool,
    },
    SetVideoZoom(f64),
    SetDeinterlace(DeinterlaceMode),
    SetVideoAdjustments(VideoAdjustments),
    ResetVideoAdjustments,
    SetHwdec(bool),
    SelectAudioTrack(i64),
    SelectSubtitle(SubtitleChoice),
    AddExternalSubtitle(PathBuf),
    SelectChapter(usize),
    ScreenshotToFile {
        source: PathBuf,
        target: PathBuf,
        reply: SyncSender<Result<PathBuf, String>>,
    },
    Quit,
}

#[derive(Debug)]
pub enum DiscreteCommand {
    Play,
    Pause,
    TogglePause,
    StopAndRestart,
    ToggleMute,
    SeekRelative(f64),
    FrameStep {
        forward: bool,
    },
    SetAbLoopA,
    SetAbLoopB,
    ClearAbLoop,
    NextChapter,
    PreviousChapter,
    SetAudioDevice(String),
    SetVideoTrack(Option<i64>),
    SelectAudioTrack(i64),
    SelectSubtitle(SubtitleChoice),
    AddExternalSubtitle(PathBuf),
    SelectChapter(usize),
    ScreenshotToFile {
        source: PathBuf,
        target: PathBuf,
        reply: SyncSender<Result<PathBuf, String>>,
    },
}

/// Result of draining and coalescing pending `MediaCommand`s in one worker wakeup batch.
#[derive(Debug, Default)]
pub struct CoalescedCommands {
    pub quit: bool,
    pub seek: Option<Duration>,
    pub loop_file: Option<bool>,
    pub volume_percent: Option<f64>,
    pub muted: Option<bool>,
    pub compare_muted: Option<bool>,
    pub rate: Option<f64>,
    pub equalizer: Option<EqualizerConfig>,
    pub normalize_loudness: Option<bool>,
    pub audio_channel_mode: Option<AudioChannelMode>,
    pub audio_delay_ms: Option<i32>,
    pub sub_delay_ms: Option<i32>,
    pub sub_scale: Option<f64>,
    pub sub_pos: Option<i32>,
    pub panscan_fill: Option<bool>,
    pub aspect_override: Option<AspectRatioOverride>,
    pub video_crop: Option<VideoCropPreset>,
    pub video_rotate: Option<u16>,
    pub video_flip: Option<(bool, bool)>,
    pub video_zoom: Option<f64>,
    pub deinterlace: Option<DeinterlaceMode>,
    pub video_adjustments: Option<VideoAdjustments>,
    pub hwdec_enabled: Option<bool>,
    pub discrete: Vec<DiscreteCommand>,
}

impl CoalescedCommands {
    pub fn is_empty(&self) -> bool {
        !self.quit
            && self.seek.is_none()
            && self.loop_file.is_none()
            && self.volume_percent.is_none()
            && self.muted.is_none()
            && self.compare_muted.is_none()
            && self.rate.is_none()
            && self.equalizer.is_none()
            && self.normalize_loudness.is_none()
            && self.audio_channel_mode.is_none()
            && self.audio_delay_ms.is_none()
            && self.sub_delay_ms.is_none()
            && self.sub_scale.is_none()
            && self.sub_pos.is_none()
            && self.panscan_fill.is_none()
            && self.aspect_override.is_none()
            && self.video_crop.is_none()
            && self.video_rotate.is_none()
            && self.video_flip.is_none()
            && self.video_zoom.is_none()
            && self.deinterlace.is_none()
            && self.video_adjustments.is_none()
            && self.hwdec_enabled.is_none()
            && self.discrete.is_empty()
    }
}

/// Bounded command queue that never drops the final slider position under high-frequency UI drags.
#[derive(Default)]
pub struct CommandQueue {
    inner: Mutex<VecDeque<MediaCommand>>,
}

impl CommandQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn has_pending(&self) -> bool {
        !self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    }

    fn is_continuous(cmd: &MediaCommand) -> bool {
        matches!(
            cmd,
            MediaCommand::Seek(_)
                | MediaCommand::SetVolumePercent(_)
                | MediaCommand::SetRate(_)
                | MediaCommand::SetEqualizer(_)
                | MediaCommand::SetAudioDelayMs(_)
                | MediaCommand::SetSubDelayMs(_)
                | MediaCommand::SetSubScale(_)
                | MediaCommand::SetSubPos(_)
                | MediaCommand::SetVideoZoom(_)
                | MediaCommand::SetVideoAdjustments(_)
        )
    }

    pub fn push(&self, cmd: MediaCommand) {
        let mut q = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Keep queue bounded even if worker is momentarily opening a slow file:
        // overwrite older continuous slider commands in-place when queue > 128.
        if q.len() >= 128 {
            let replaced = match &cmd {
                MediaCommand::Seek(_) => q
                    .iter_mut()
                    .rev()
                    .find(|c| matches!(c, MediaCommand::Seek(_))),
                MediaCommand::SetVolumePercent(_) => q
                    .iter_mut()
                    .rev()
                    .find(|c| matches!(c, MediaCommand::SetVolumePercent(_))),
                MediaCommand::SetRate(_) => q
                    .iter_mut()
                    .rev()
                    .find(|c| matches!(c, MediaCommand::SetRate(_))),
                MediaCommand::SetEqualizer(_) => q
                    .iter_mut()
                    .rev()
                    .find(|c| matches!(c, MediaCommand::SetEqualizer(_))),
                MediaCommand::SetAudioDelayMs(_) => q
                    .iter_mut()
                    .rev()
                    .find(|c| matches!(c, MediaCommand::SetAudioDelayMs(_))),
                MediaCommand::SetSubDelayMs(_) => q
                    .iter_mut()
                    .rev()
                    .find(|c| matches!(c, MediaCommand::SetSubDelayMs(_))),
                MediaCommand::SetSubScale(_) => q
                    .iter_mut()
                    .rev()
                    .find(|c| matches!(c, MediaCommand::SetSubScale(_))),
                MediaCommand::SetSubPos(_) => q
                    .iter_mut()
                    .rev()
                    .find(|c| matches!(c, MediaCommand::SetSubPos(_))),
                MediaCommand::SetVideoZoom(_) => q
                    .iter_mut()
                    .rev()
                    .find(|c| matches!(c, MediaCommand::SetVideoZoom(_))),
                MediaCommand::SetVideoAdjustments(_) => q
                    .iter_mut()
                    .rev()
                    .find(|c| matches!(c, MediaCommand::SetVideoAdjustments(_))),
                _ => None,
            };
            if let Some(slot) = replaced {
                *slot = cmd;
                return;
            }
            if q.len() >= 512 {
                // Drop oldest continuous command if flooded, never dropping Quit.
                if let Some(pos) = q.iter().position(Self::is_continuous) {
                    q.remove(pos);
                }
            }
        }
        q.push_back(cmd);
    }

    pub fn drain_coalesced(&self) -> CoalescedCommands {
        let mut q = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut out = CoalescedCommands::default();
        while let Some(cmd) = q.pop_front() {
            match cmd {
                MediaCommand::Quit => {
                    out.quit = true;
                }
                MediaCommand::Seek(pos) => {
                    out.discrete
                        .retain(|d| !matches!(d, DiscreteCommand::SeekRelative(_)));
                    out.seek = Some(pos);
                }
                MediaCommand::SeekRelative(delta) => {
                    if delta.is_finite() && delta.abs() > 1e-6 {
                        if let Some(DiscreteCommand::SeekRelative(prev)) = out.discrete.last_mut() {
                            *prev += delta;
                        } else {
                            out.discrete.push(DiscreteCommand::SeekRelative(delta));
                        }
                    }
                }
                MediaCommand::SetLoopFile(loop_file) => out.loop_file = Some(loop_file),
                MediaCommand::SetAbLoopA => out.discrete.push(DiscreteCommand::SetAbLoopA),
                MediaCommand::SetAbLoopB => out.discrete.push(DiscreteCommand::SetAbLoopB),
                MediaCommand::ClearAbLoop => out.discrete.push(DiscreteCommand::ClearAbLoop),
                MediaCommand::NextChapter => out.discrete.push(DiscreteCommand::NextChapter),
                MediaCommand::PreviousChapter => {
                    out.discrete.push(DiscreteCommand::PreviousChapter)
                }
                MediaCommand::SetVolumePercent(vol) => {
                    out.volume_percent = Some(clamp_volume_percent(vol))
                }
                MediaCommand::SetMuted(m) => {
                    out.discrete
                        .retain(|d| !matches!(d, DiscreteCommand::ToggleMute));
                    out.muted = Some(m);
                }
                MediaCommand::ToggleMute => {
                    if let Some(m) = out.muted.as_mut() {
                        *m = !*m;
                    } else {
                        out.discrete.push(DiscreteCommand::ToggleMute);
                    }
                }
                MediaCommand::SetCompareMuted(m) => out.compare_muted = Some(m),
                MediaCommand::SetRate(r) => out.rate = Some(clamp_rate(r)),
                MediaCommand::SetEqualizer(eq) => out.equalizer = Some(eq.sanitized()),
                MediaCommand::SetNormalizeLoudness(norm) => out.normalize_loudness = Some(norm),
                MediaCommand::SetAudioDevice(dev) => {
                    out.discrete.push(DiscreteCommand::SetAudioDevice(dev));
                }
                MediaCommand::SetAudioChannelMode(mode) => out.audio_channel_mode = Some(mode),
                MediaCommand::SetAudioDelayMs(ms) => {
                    out.audio_delay_ms = Some(clamp_audio_delay_ms(ms))
                }
                MediaCommand::SetSubDelayMs(ms) => out.sub_delay_ms = Some(clamp_sub_delay_ms(ms)),
                MediaCommand::SetSubScale(scale) => out.sub_scale = Some(clamp_sub_scale(scale)),
                MediaCommand::SetSubPos(pos) => out.sub_pos = Some(clamp_sub_pos(pos)),
                MediaCommand::SetPanscanFill(fill) => out.panscan_fill = Some(fill),
                MediaCommand::SetVideoTrack(track) => {
                    out.discrete.push(DiscreteCommand::SetVideoTrack(track));
                }
                MediaCommand::SetAspectOverride(ar) => out.aspect_override = Some(ar),
                MediaCommand::SetVideoCrop(crop) => out.video_crop = Some(crop),
                MediaCommand::SetVideoRotate(deg) => {
                    out.video_rotate = Some(normalize_video_rotate(deg));
                }
                MediaCommand::SetVideoFlip {
                    horizontal,
                    vertical,
                } => out.video_flip = Some((horizontal, vertical)),
                MediaCommand::SetVideoZoom(zoom) => out.video_zoom = Some(clamp_video_zoom(zoom)),
                MediaCommand::SetDeinterlace(mode) => out.deinterlace = Some(mode),
                MediaCommand::SetVideoAdjustments(adj) => {
                    out.video_adjustments = Some(adj.sanitized());
                }
                MediaCommand::ResetVideoAdjustments => {
                    out.video_adjustments = Some(VideoAdjustments::default());
                }
                MediaCommand::SetHwdec(enabled) => out.hwdec_enabled = Some(enabled),
                MediaCommand::Play => out.discrete.push(DiscreteCommand::Play),
                MediaCommand::Pause => out.discrete.push(DiscreteCommand::Pause),
                MediaCommand::TogglePause => out.discrete.push(DiscreteCommand::TogglePause),
                MediaCommand::StopAndRestart => out.discrete.push(DiscreteCommand::StopAndRestart),
                MediaCommand::FrameStep { forward } => {
                    out.discrete.push(DiscreteCommand::FrameStep { forward })
                }
                MediaCommand::SelectAudioTrack(id) => {
                    out.discrete.push(DiscreteCommand::SelectAudioTrack(id))
                }
                MediaCommand::SelectSubtitle(choice) => {
                    out.discrete.push(DiscreteCommand::SelectSubtitle(choice))
                }
                MediaCommand::AddExternalSubtitle(path) => out
                    .discrete
                    .push(DiscreteCommand::AddExternalSubtitle(path)),
                MediaCommand::SelectChapter(idx) => {
                    out.discrete.push(DiscreteCommand::SelectChapter(idx))
                }
                MediaCommand::ScreenshotToFile {
                    source,
                    target,
                    reply,
                } => out.discrete.push(DiscreteCommand::ScreenshotToFile {
                    source,
                    target,
                    reply,
                }),
            }
        }
        out
    }
}

struct WakeupTarget {
    raw: NonNull<mpv_handle>,
    lib: Arc<MpvLibrary>,
}

// SAFETY: `mpv_wakeup` is explicitly thread-safe in libmpv's C API while the `WakeupSlot`
// mutex ensures `mpv_wakeup` never races with `mpv_terminate_destroy`.
unsafe impl Send for WakeupTarget {}

struct SharedCore {
    commands: CommandQueue,
    wakeup: Mutex<Option<WakeupTarget>>,
    status: Mutex<MediaStatus>,
    shutdown: AtomicBool,
}

impl SharedCore {
    fn enqueue(&self, cmd: MediaCommand) {
        if matches!(cmd, MediaCommand::Quit) {
            self.shutdown.store(true, Ordering::Release);
        }
        self.commands.push(cmd);
        let guard = self
            .wakeup
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(target) = guard.as_ref() {
            // SAFETY: `target.raw` is guaranteed live while `self.wakeup` holds `Some`,
            // because the worker locks `self.wakeup` and clears it to `None` before destroying.
            unsafe {
                (target.lib.fns.mpv_wakeup)(target.raw.as_ptr());
            }
        }
    }
}

/// Cloneable thread-safe transport handle (used by Windows SMTC callbacks for 0-latency wakeups).
#[derive(Clone)]
pub struct MediaControlHandle {
    shared: Arc<SharedCore>,
}

impl MediaControlHandle {
    pub fn play(&self) {
        self.shared.enqueue(MediaCommand::Play);
    }

    pub fn pause(&self) {
        self.shared.enqueue(MediaCommand::Pause);
    }

    pub fn toggle_pause(&self) {
        self.shared.enqueue(MediaCommand::TogglePause);
    }

    pub fn toggle_mute(&self) {
        self.shared.enqueue(MediaCommand::ToggleMute);
    }
}

/// Event-driven `libmpv` playback session with deterministic joined shutdown on `Drop`.
pub struct MediaEngine {
    shared: Arc<SharedCore>,
    worker: Option<JoinHandle<()>>,
}

fn initial_status_from(
    kind: MediaKind,
    initial: &InitialMediaSettings,
    file_bytes: u64,
) -> MediaStatus {
    MediaStatus {
        kind,
        volume_percent: clamp_volume_percent(initial.volume_percent),
        muted: initial.muted,
        compare_muted: initial.compare_muted,
        rate: clamp_rate(initial.rate),
        loop_file: initial.loop_file,
        paused: initial.start_paused,
        equalizer: initial.equalizer.sanitized(),
        normalize_loudness: initial.normalize_loudness,
        audio_channel_mode: initial.audio_channel_mode,
        audio_delay_ms: clamp_audio_delay_ms(initial.audio_delay_ms),
        sub_delay_ms: clamp_sub_delay_ms(initial.sub_delay_ms),
        sub_scale: clamp_sub_scale(initial.sub_scale),
        sub_pos: clamp_sub_pos(initial.sub_pos),
        panscan_fill: initial.panscan_fill,
        aspect_override: initial.aspect_override,
        video_crop: initial.video_crop,
        video_rotate: normalize_video_rotate(initial.video_rotate),
        flip_h: initial.flip_h,
        flip_v: initial.flip_v,
        video_zoom: clamp_video_zoom(initial.video_zoom),
        deinterlace: initial.deinterlace,
        video_adjustments: initial.video_adjustments.sanitized(),
        hwdec_enabled: initial.hwdec_enabled,
        file_bytes,
        ..MediaStatus::default()
    }
}

impl MediaEngine {
    /// Starts a new event-driven `libmpv` playback worker for `path`.
    ///
    /// - When `kind == MediaKind::Video`, `wid` passes the Win32 child `HWND` (`--wid`) for
    ///   zero-copy hardware D3D11 rendering (`vo=gpu-next,gpu`, `gpu-api=d3d11`, `hwdec=auto-safe`).
    ///   Passing `wid = None` in headless tests uses `vo=null`.
    /// - When `kind == MediaKind::Audio`, configures `vid=no` and `vo=null`.
    pub fn start(
        path: PathBuf,
        kind: MediaKind,
        wid: Option<i64>,
        initial: InitialMediaSettings,
        on_repaint: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let (lib, _) = load_or_get_library()?;
        Self::start_with_library(lib, path, kind, wid, initial, on_repaint)
    }

    pub fn start_with_library(
        lib: Arc<MpvLibrary>,
        path: PathBuf,
        kind: MediaKind,
        wid: Option<i64>,
        initial: InitialMediaSettings,
        on_repaint: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let normalized_path = mpv_path_string(&path)?;
        let file_bytes = fs::metadata(&path).map_or(0, |m| m.len());

        let initial_status = initial_status_from(kind, &initial, file_bytes);

        let shared = Arc::new(SharedCore {
            commands: CommandQueue::new(),
            wakeup: Mutex::new(None),
            status: Mutex::new(initial_status),
            shutdown: AtomicBool::new(false),
        });

        let worker_shared = Arc::clone(&shared);
        let repaint: Arc<dyn Fn() + Send + Sync> = Arc::new(on_repaint);

        let worker = std::thread::Builder::new()
            .name("focusview-mpv-engine".into())
            .spawn(move || {
                run_worker(
                    lib,
                    normalized_path,
                    kind,
                    wid,
                    initial,
                    file_bytes,
                    worker_shared,
                    repaint,
                );
            })
            .map_err(|e| format!("Could not spawn media engine thread: {e}"))?;

        Ok(Self {
            shared,
            worker: Some(worker),
        })
    }

    pub fn control_handle(&self) -> MediaControlHandle {
        MediaControlHandle {
            shared: Arc::clone(&self.shared),
        }
    }

    pub fn status(&self) -> MediaStatus {
        self.shared
            .status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn play(&self) {
        self.shared.enqueue(MediaCommand::Play);
    }

    pub fn pause(&self) {
        self.shared.enqueue(MediaCommand::Pause);
    }

    pub fn toggle_pause(&self) {
        self.shared.enqueue(MediaCommand::TogglePause);
    }

    pub fn stop_and_restart(&self) {
        self.shared.enqueue(MediaCommand::StopAndRestart);
    }

    pub fn seek(&self, target: Duration) {
        self.shared.enqueue(MediaCommand::Seek(target));
    }

    pub fn seek_relative(&self, delta_seconds: f64) {
        self.shared
            .enqueue(MediaCommand::SeekRelative(delta_seconds));
    }

    pub fn frame_step(&self, forward: bool) {
        self.shared.enqueue(MediaCommand::FrameStep { forward });
    }

    pub fn set_loop_file(&self, loop_file: bool) {
        self.shared.enqueue(MediaCommand::SetLoopFile(loop_file));
    }

    pub fn set_ab_loop_a(&self) {
        self.shared.enqueue(MediaCommand::SetAbLoopA);
    }

    pub fn set_ab_loop_b(&self) {
        self.shared.enqueue(MediaCommand::SetAbLoopB);
    }

    pub fn clear_ab_loop(&self) {
        self.shared.enqueue(MediaCommand::ClearAbLoop);
    }

    pub fn next_chapter(&self) {
        self.shared.enqueue(MediaCommand::NextChapter);
    }

    pub fn previous_chapter(&self) {
        self.shared.enqueue(MediaCommand::PreviousChapter);
    }

    pub fn set_volume_percent(&self, volume_percent: f64) {
        self.shared
            .enqueue(MediaCommand::SetVolumePercent(volume_percent));
    }

    pub fn set_muted(&self, muted: bool) {
        self.shared.enqueue(MediaCommand::SetMuted(muted));
    }

    pub fn toggle_mute(&self) {
        self.shared.enqueue(MediaCommand::ToggleMute);
    }

    pub fn set_compare_muted(&self, compare_muted: bool) {
        self.shared
            .enqueue(MediaCommand::SetCompareMuted(compare_muted));
    }

    pub fn set_rate(&self, rate: f64) {
        self.shared.enqueue(MediaCommand::SetRate(rate));
    }

    pub fn set_equalizer(&self, eq: EqualizerConfig) {
        self.shared.enqueue(MediaCommand::SetEqualizer(eq));
    }

    pub fn set_normalize_loudness(&self, enabled: bool) {
        self.shared
            .enqueue(MediaCommand::SetNormalizeLoudness(enabled));
    }

    pub fn set_audio_device(&self, device_name: String) {
        self.shared
            .enqueue(MediaCommand::SetAudioDevice(device_name));
    }

    pub fn set_audio_channel_mode(&self, mode: AudioChannelMode) {
        self.shared.enqueue(MediaCommand::SetAudioChannelMode(mode));
    }

    pub fn set_audio_delay_ms(&self, delay_ms: i32) {
        self.shared.enqueue(MediaCommand::SetAudioDelayMs(delay_ms));
    }

    pub fn set_sub_delay_ms(&self, delay_ms: i32) {
        self.shared.enqueue(MediaCommand::SetSubDelayMs(delay_ms));
    }

    pub fn set_sub_scale(&self, scale: f64) {
        self.shared.enqueue(MediaCommand::SetSubScale(scale));
    }

    pub fn set_sub_pos(&self, pos: i32) {
        self.shared.enqueue(MediaCommand::SetSubPos(pos));
    }

    pub fn set_panscan_fill(&self, fill: bool) {
        self.shared.enqueue(MediaCommand::SetPanscanFill(fill));
    }

    pub fn set_video_track(&self, id: Option<i64>) {
        self.shared.enqueue(MediaCommand::SetVideoTrack(id));
    }

    pub fn set_aspect_override(&self, aspect: AspectRatioOverride) {
        self.shared.enqueue(MediaCommand::SetAspectOverride(aspect));
    }

    pub fn set_video_crop(&self, crop: VideoCropPreset) {
        self.shared.enqueue(MediaCommand::SetVideoCrop(crop));
    }

    pub fn set_video_rotate(&self, degrees: u16) {
        self.shared.enqueue(MediaCommand::SetVideoRotate(degrees));
    }

    pub fn set_video_flip(&self, horizontal: bool, vertical: bool) {
        self.shared.enqueue(MediaCommand::SetVideoFlip {
            horizontal,
            vertical,
        });
    }

    pub fn set_video_zoom(&self, zoom: f64) {
        self.shared.enqueue(MediaCommand::SetVideoZoom(zoom));
    }

    pub fn set_deinterlace(&self, mode: DeinterlaceMode) {
        self.shared.enqueue(MediaCommand::SetDeinterlace(mode));
    }

    pub fn set_video_adjustments(&self, adjustments: VideoAdjustments) {
        self.shared
            .enqueue(MediaCommand::SetVideoAdjustments(adjustments));
    }

    pub fn reset_video_adjustments(&self) {
        self.shared.enqueue(MediaCommand::ResetVideoAdjustments);
    }

    pub fn set_hwdec(&self, enabled: bool) {
        self.shared.enqueue(MediaCommand::SetHwdec(enabled));
    }

    pub fn select_audio_track(&self, id: i64) {
        self.shared.enqueue(MediaCommand::SelectAudioTrack(id));
    }

    pub fn select_subtitle(&self, choice: SubtitleChoice) {
        self.shared.enqueue(MediaCommand::SelectSubtitle(choice));
    }

    pub fn add_external_subtitle(&self, path: PathBuf) {
        self.shared.enqueue(MediaCommand::AddExternalSubtitle(path));
    }

    pub fn select_chapter(&self, index: usize) {
        self.shared.enqueue(MediaCommand::SelectChapter(index));
    }

    pub fn screenshot_to_file(
        &self,
        source: PathBuf,
        target: PathBuf,
        reply: SyncSender<Result<PathBuf, String>>,
    ) {
        self.shared.enqueue(MediaCommand::ScreenshotToFile {
            source,
            target,
            reply,
        });
    }

    /// Signals quit, wakes `mpv_wait_event`, and joins the worker thread cleanly.
    /// On Windows, pumps pending non-queued cross-thread `SendMessage` deliveries
    /// (`PeekMessageW` with `PM_NOREMOVE` and an unused filter range) while waiting
    /// so `libmpv`'s w32 VO child-window teardown on the worker thread can never
    /// deadlock against the UI thread owning `--wid`.
    pub fn shutdown(&mut self) {
        if let Some(worker) = self.worker.take() {
            self.shared.enqueue(MediaCommand::Quit);
            #[cfg(windows)]
            {
                #[repr(C)]
                struct RawMsg {
                    hwnd: *mut std::ffi::c_void,
                    message: u32,
                    wparam: usize,
                    lparam: isize,
                    time: u32,
                    pt_x: i32,
                    pt_y: i32,
                }
                #[link(name = "user32")]
                unsafe extern "system" {
                    fn PeekMessageW(
                        msg: *mut RawMsg,
                        hwnd: *mut std::ffi::c_void,
                        filter_min: u32,
                        filter_max: u32,
                        remove_msg: u32,
                    ) -> i32;
                }
                while !worker.is_finished() {
                    let mut msg = RawMsg {
                        hwnd: std::ptr::null_mut(),
                        message: 0,
                        wparam: 0,
                        lparam: 0,
                        time: 0,
                        pt_x: 0,
                        pt_y: 0,
                    };
                    // SAFETY: `PM_NOREMOVE` (0) with `0xFFFF..=0xFFFF` dispatches pending
                    // cross-thread `SendMessage`s to this thread's windows without removing
                    // or reordering any queued input messages.
                    unsafe {
                        let _ = PeekMessageW(&mut msg, std::ptr::null_mut(), 0xFFFF, 0xFFFF, 0);
                    }
                    if !worker.is_finished() {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
            }
            let _ = worker.join();
        }
    }
}

impl Drop for MediaEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn mpv_path_string(path: &Path) -> Result<String, String> {
    let raw = path
        .to_str()
        .ok_or_else(|| "Media file path is not valid UTF-8.".to_owned())?;
    if raw.is_empty() || raw.contains('\0') {
        return Err("Media file path is empty or contains NUL.".into());
    }
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        Ok(format!(r"\\{unc}"))
    } else if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        Ok(stripped.to_owned())
    } else {
        Ok(raw.to_owned())
    }
}

const PROP_TIME_POS: u64 = 1;
const PROP_DURATION: u64 = 2;
const PROP_PAUSE: u64 = 3;
const PROP_EOF_REACHED: u64 = 4;
const PROP_VOLUME: u64 = 5;
const PROP_MUTE: u64 = 6;
const PROP_SPEED: u64 = 7;
const PROP_SEEKABLE: u64 = 8;
const PROP_TRACK_LIST: u64 = 9;
const PROP_CHAPTER_LIST: u64 = 10;
const PROP_CHAPTER: u64 = 11;
const PROP_VIDEO_W: u64 = 12;
const PROP_VIDEO_H: u64 = 13;
const PROP_VIDEO_ASPECT: u64 = 14;
const PROP_HWDEC_CURRENT: u64 = 15;
const PROP_VIDEO_CODEC: u64 = 16;
const PROP_AUDIO_CODEC: u64 = 17;
const PROP_AUDIO_RATE: u64 = 18;
const PROP_AUDIO_CHANNELS: u64 = 19;
const PROP_MEDIA_TITLE: u64 = 20;
const PROP_METADATA: u64 = 21;
const PROP_CORE_IDLE: u64 = 22;
const PROP_AUDIO_DELAY: u64 = 23;
const PROP_SUB_DELAY: u64 = 24;
const PROP_AB_LOOP_A: u64 = 25;
const PROP_AB_LOOP_B: u64 = 26;
const PROP_LOOP_FILE: u64 = 27;
const PROP_AUDIO_DEVICE_LIST: u64 = 28;
const PROP_AUDIO_DEVICE: u64 = 29;
const PROP_ESTIMATED_VF_FPS: u64 = 30;
const PROP_CONTAINER_FPS: u64 = 31;
const PROP_VIDEO_BITRATE: u64 = 32;
const PROP_AUDIO_BITRATE: u64 = 33;
const PROP_VO_CONFIGURED: u64 = 34;

struct WorkerState {
    status: MediaStatus,
    container_fps: Option<f64>,
    pending_resume: Option<Duration>,
    last_published: MediaStatus,
    last_time_publish: Instant,
    last_log_error: Option<String>,
}

#[allow(clippy::too_many_arguments)]
fn run_worker(
    lib: Arc<MpvLibrary>,
    file_path: String,
    kind: MediaKind,
    wid: Option<i64>,
    initial: InitialMediaSettings,
    file_bytes: u64,
    shared: Arc<SharedCore>,
    on_repaint: Arc<dyn Fn() + Send + Sync>,
) {
    let mpv = match MpvInstance::create(Arc::clone(&lib)) {
        Ok(instance) => instance,
        Err(err) => {
            publish_fatal(&shared, &on_repaint, err);
            return;
        }
    };

    if let Err(err) = configure_mpv(&mpv, kind, wid, &initial) {
        publish_fatal(&shared, &on_repaint, err);
        return;
    }

    // Install thread-safe wakeup pointer BEFORE observing/loading or entering wait loop.
    // Declared AFTER `mpv` so reverse drop order ALWAYS clears `shared.wakeup` BEFORE
    // `mpv_terminate_destroy`, even on early return or panic unwind.
    struct WakeupGuard<'a>(&'a SharedCore);
    impl Drop for WakeupGuard<'_> {
        fn drop(&mut self) {
            clear_wakeup(self.0);
        }
    }
    {
        let mut wake = shared
            .wakeup
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *wake = Some(WakeupTarget {
            raw: mpv.non_null(),
            lib: Arc::clone(&lib),
        });
    }
    let _wakeup_guard = WakeupGuard(&shared);

    let initial_status = initial_status_from(kind, &initial, file_bytes);

    let mut state = WorkerState {
        last_published: initial_status.clone(),
        status: initial_status,
        container_fps: None,
        pending_resume: (!initial.resume_position.is_zero()).then_some(initial.resume_position),
        last_time_publish: Instant::now(),
        last_log_error: None,
    };

    observe_all_properties(&mpv);
    apply_initial_runtime_properties(&mpv, &state.status);

    if shared.shutdown.load(Ordering::Acquire) {
        return;
    }

    if let Err(err) = mpv.command(&["loadfile", &file_path, "replace"]) {
        publish_fatal(&shared, &on_repaint, format!("Could not load media: {err}"));
        return;
    }

    loop {
        if shared.shutdown.load(Ordering::Acquire) {
            break;
        }

        let batch = shared.commands.drain_coalesced();
        if batch.quit {
            break;
        }
        let mut force_notify = apply_command_batch(&mpv, batch, &mut state);

        let mut first = true;
        loop {
            if shared.shutdown.load(Ordering::Acquire) {
                break;
            }
            if !first && shared.commands.has_pending() {
                break;
            }
            let timeout = if first && !shared.commands.has_pending() {
                -1.0
            } else {
                0.0
            };
            first = false;

            let Some(event) = mpv.wait_event(timeout) else {
                break;
            };
            if event.event_id == 0 {
                break;
            }
            if event.event_id == MPV_EVENT_SHUTDOWN {
                shared.shutdown.store(true, Ordering::Release);
                break;
            }
            force_notify |= process_event(&mpv, event, &mut state);
        }

        state.status.playing =
            state.status.opened && !state.status.paused && !state.status.eof_reached;

        if should_publish(&mut state, force_notify) {
            *shared
                .status
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = state.status.clone();
            state.last_published = state.status.clone();
            on_repaint();
        }
    }

    // Clear wakeup slot explicitly before `mpv` drops (`_wakeup_guard` also enforces this on unwind).
    drop(_wakeup_guard);
    drop(mpv);
}

fn clear_wakeup(shared: &SharedCore) {
    *shared
        .wakeup
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}

fn publish_fatal(shared: &SharedCore, on_repaint: &Arc<dyn Fn() + Send + Sync>, message: String) {
    let mut guard = shared
        .status
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.error = Some(message);
    guard.playing = false;
    drop(guard);
    on_repaint();
}

fn configure_mpv(
    mpv: &MpvInstance,
    kind: MediaKind,
    wid: Option<i64>,
    initial: &InitialMediaSettings,
) -> Result<(), String> {
    let _ = mpv.set_option_str(c"config", "no");
    let _ = mpv.set_option_str(c"load-scripts", "no");
    let _ = mpv.set_option_str(c"access-references", "no");
    let _ = mpv.set_option_str(c"ytdl", "no");
    let _ = mpv.set_option_str(c"sub-auto", "no");
    let _ = mpv.set_option_str(c"load-unsafe-playlists", "no");
    let _ = mpv.set_option_str(c"osc", "no");
    let _ = mpv.set_option_str(c"osd-level", "0");
    let _ = mpv.set_option_str(c"input-default-bindings", "no");
    let _ = mpv.set_option_str(c"input-vo-keyboard", "no");
    let _ = mpv.set_option_str(c"input-cursor", "no");
    // Ensure mpv's internal w32 VO child HWND returns HTTRANSPARENT for WM_NCHITTEST.
    let _ = mpv.set_option_str(c"input-cursor-passthrough", "yes");
    let _ = mpv.set_option_str(c"keep-open", "yes");
    let _ = mpv.set_option_str(c"volume-max", "150");
    let _ = mpv.set_option_str(c"audio-client-name", "FocusView");
    let _ = mpv.set_option_str(c"pause", if initial.start_paused { "yes" } else { "no" });

    match kind {
        MediaKind::Audio => {
            let _ = mpv.set_option_str(c"vid", "no");
            let _ = mpv.set_option_str(c"vo", "null");
        }
        MediaKind::Video => {
            let _ = mpv.set_option_str(
                c"hwdec",
                if initial.hwdec_enabled {
                    "auto-safe"
                } else {
                    "no"
                },
            );
            if let Some(hwnd_wid) = wid {
                mpv.set_option_str(c"wid", &hwnd_wid.to_string())?;
                // Match FocusView's obsidian canvas (#070707) from frame 0.
                let _ = mpv.set_option_str(c"background-color", "#070707");
                // Try gpu-next first with automatic fallback to gpu on older D3D11 drivers.
                let _ = mpv.set_option_str(c"vo", "gpu-next,gpu");
                let _ = mpv.set_option_str(c"gpu-api", "d3d11");
            } else {
                let _ = mpv.set_option_str(c"vo", "null");
            }
        }
    }

    let _ = mpv.request_log_messages(c"error");
    mpv.initialize()
}

fn observe_all_properties(mpv: &MpvInstance) {
    let props: &[(u64, &CStr, c_int)] = &[
        (PROP_TIME_POS, c"time-pos", MPV_FORMAT_DOUBLE),
        (PROP_DURATION, c"duration", MPV_FORMAT_DOUBLE),
        (PROP_PAUSE, c"pause", MPV_FORMAT_FLAG),
        (PROP_EOF_REACHED, c"eof-reached", MPV_FORMAT_FLAG),
        (PROP_VOLUME, c"volume", MPV_FORMAT_DOUBLE),
        (PROP_MUTE, c"mute", MPV_FORMAT_FLAG),
        (PROP_SPEED, c"speed", MPV_FORMAT_DOUBLE),
        (PROP_SEEKABLE, c"seekable", MPV_FORMAT_FLAG),
        (PROP_TRACK_LIST, c"track-list", MPV_FORMAT_NODE),
        (PROP_CHAPTER_LIST, c"chapter-list", MPV_FORMAT_NODE),
        (PROP_CHAPTER, c"chapter", MPV_FORMAT_INT64),
        (PROP_VIDEO_W, c"video-params/w", MPV_FORMAT_INT64),
        (PROP_VIDEO_H, c"video-params/h", MPV_FORMAT_INT64),
        (PROP_VIDEO_ASPECT, c"video-params/aspect", MPV_FORMAT_DOUBLE),
        (PROP_HWDEC_CURRENT, c"hwdec-current", MPV_FORMAT_STRING),
        (PROP_VIDEO_CODEC, c"video-codec", MPV_FORMAT_STRING),
        (PROP_AUDIO_CODEC, c"audio-codec-name", MPV_FORMAT_STRING),
        (
            PROP_AUDIO_RATE,
            c"audio-params/samplerate",
            MPV_FORMAT_INT64,
        ),
        (
            PROP_AUDIO_CHANNELS,
            c"audio-params/channel-count",
            MPV_FORMAT_INT64,
        ),
        (PROP_MEDIA_TITLE, c"media-title", MPV_FORMAT_STRING),
        (PROP_METADATA, c"metadata", MPV_FORMAT_NODE),
        (PROP_CORE_IDLE, c"core-idle", MPV_FORMAT_FLAG),
        (PROP_AUDIO_DELAY, c"audio-delay", MPV_FORMAT_DOUBLE),
        (PROP_SUB_DELAY, c"sub-delay", MPV_FORMAT_DOUBLE),
        (PROP_AB_LOOP_A, c"ab-loop-a", MPV_FORMAT_NODE),
        (PROP_AB_LOOP_B, c"ab-loop-b", MPV_FORMAT_NODE),
        (PROP_LOOP_FILE, c"loop-file", MPV_FORMAT_NODE),
        (
            PROP_AUDIO_DEVICE_LIST,
            c"audio-device-list",
            MPV_FORMAT_NODE,
        ),
        (PROP_AUDIO_DEVICE, c"audio-device", MPV_FORMAT_STRING),
        (
            PROP_ESTIMATED_VF_FPS,
            c"estimated-vf-fps",
            MPV_FORMAT_DOUBLE,
        ),
        (PROP_CONTAINER_FPS, c"container-fps", MPV_FORMAT_DOUBLE),
        (PROP_VIDEO_BITRATE, c"video-bitrate", MPV_FORMAT_NODE),
        (PROP_AUDIO_BITRATE, c"audio-bitrate", MPV_FORMAT_NODE),
        (PROP_VO_CONFIGURED, c"vo-configured", MPV_FORMAT_FLAG),
    ];
    for &(id, name, fmt) in props {
        let _ = mpv.observe_property(id, name, fmt);
    }
}

fn apply_video_adjustments_to_mpv(mpv: &MpvInstance, adj: &VideoAdjustments) {
    let _ = mpv.set_property_i64(c"brightness", i64::from(adj.brightness));
    let _ = mpv.set_property_i64(c"contrast", i64::from(adj.contrast));
    let _ = mpv.set_property_i64(c"saturation", i64::from(adj.saturation));
    let _ = mpv.set_property_i64(c"gamma", i64::from(adj.gamma));
    let _ = mpv.set_property_i64(c"hue", i64::from(adj.hue));
    let _ = mpv.set_property_f64(c"sharpen", f64::from(adj.sharpen));
    let _ = mpv.set_property_str(c"deband", if adj.deband { "yes" } else { "no" });
}

fn apply_initial_runtime_properties(mpv: &MpvInstance, status: &MediaStatus) {
    let _ = mpv.set_property_f64(c"volume", status.volume_percent);
    let _ = mpv.set_property_flag(c"mute", status.muted || status.compare_muted);
    let _ = mpv.set_property_f64(c"speed", status.rate);
    if status.loop_file {
        let _ = mpv.set_property_str(c"loop-file", "inf");
    }
    let af = build_mpv_af_filter(&status.equalizer, status.normalize_loudness);
    if !af.is_empty() {
        let _ = mpv.set_property_str(c"af", &af);
    }
    if status.audio_channel_mode != AudioChannelMode::Auto {
        let _ = mpv.set_property_str(c"audio-channels", status.audio_channel_mode.to_mpv_str());
    }
    if status.audio_delay_ms != 0 {
        let _ = mpv.set_property_f64(c"audio-delay", delay_ms_to_seconds(status.audio_delay_ms));
    }
    if status.sub_delay_ms != 0 {
        let _ = mpv.set_property_f64(c"sub-delay", delay_ms_to_seconds(status.sub_delay_ms));
    }
    if (status.sub_scale - 1.0).abs() > 0.005 {
        let _ = mpv.set_property_f64(c"sub-scale", status.sub_scale);
    }
    if status.sub_pos != 100 {
        let _ = mpv.set_property_i64(c"sub-pos", i64::from(status.sub_pos));
    }
    if status.kind == MediaKind::Video {
        if status.panscan_fill {
            let _ = mpv.set_property_f64(c"panscan", 1.0);
        }
        if status.aspect_override != AspectRatioOverride::Default {
            let _ = mpv.set_property_str(
                c"video-aspect-override",
                status.aspect_override.to_mpv_str(),
            );
        }
        if status.video_rotate != 0 {
            let _ = mpv.set_property_str(c"video-rotate", &status.video_rotate.to_string());
        }
        let vf = build_mpv_vf_filter(status.flip_h, status.flip_v);
        if !vf.is_empty() {
            let _ = mpv.set_property_str(c"vf", &vf);
        }
        if status.video_zoom.abs() > 0.001 {
            let _ = mpv.set_property_f64(c"video-zoom", status.video_zoom);
        }
        if status.deinterlace != DeinterlaceMode::Off {
            let _ = mpv.set_property_str(c"deinterlace", status.deinterlace.to_mpv_str());
        }
        if !status.video_adjustments.is_default() {
            apply_video_adjustments_to_mpv(mpv, &status.video_adjustments);
        }
    }
}

fn set_transient_notice(state: &mut WorkerState, res: Result<(), String>, context: &str) {
    if let Err(err) = res {
        state.status.notice = Some(format!("{context}: {err}"));
    }
}

fn clamp_seek_seconds(target: Duration, duration: Option<Duration>) -> f64 {
    let clamped = match duration {
        Some(end) => target.min(end),
        None => target,
    };
    clamped.as_secs_f64().max(0.0)
}

fn apply_command_batch(
    mpv: &MpvInstance,
    batch: CoalescedCommands,
    state: &mut WorkerState,
) -> bool {
    if batch.is_empty() {
        return false;
    }
    let mut changed = false;

    if let Some(loop_file) = batch.loop_file {
        state.status.loop_file = loop_file;
        let _ = mpv.set_property_str(c"loop-file", if loop_file { "inf" } else { "no" });
        changed = true;
    }
    if let Some(vol) = batch.volume_percent {
        state.status.volume_percent = vol;
        set_transient_notice(
            state,
            mpv.set_property_f64(c"volume", vol),
            "Could not change volume",
        );
        changed = true;
    }
    if let Some(muted) = batch.muted {
        state.status.muted = muted;
        let effective = state.status.muted || state.status.compare_muted;
        set_transient_notice(
            state,
            mpv.set_property_flag(c"mute", effective),
            "Could not change mute",
        );
        changed = true;
    }
    if let Some(cm) = batch.compare_muted
        && state.status.compare_muted != cm
    {
        state.status.compare_muted = cm;
        let effective = state.status.muted || state.status.compare_muted;
        let _ = mpv.set_property_flag(c"mute", effective);
        changed = true;
    }
    if let Some(rate) = batch.rate {
        state.status.rate = rate;
        set_transient_notice(
            state,
            mpv.set_property_f64(c"speed", rate),
            "Could not change speed",
        );
        changed = true;
    }
    if batch.equalizer.is_some() || batch.normalize_loudness.is_some() {
        if let Some(eq) = batch.equalizer {
            state.status.equalizer = eq;
        }
        if let Some(norm) = batch.normalize_loudness {
            state.status.normalize_loudness = norm;
        }
        let filter = build_mpv_af_filter(&state.status.equalizer, state.status.normalize_loudness);
        set_transient_notice(
            state,
            mpv.set_property_str(c"af", &filter),
            "Audio DSP filter unavailable",
        );
        changed = true;
    }
    if let Some(mode) = batch.audio_channel_mode {
        state.status.audio_channel_mode = mode;
        set_transient_notice(
            state,
            mpv.set_property_str(c"audio-channels", mode.to_mpv_str()),
            "Could not change stereo mode",
        );
        changed = true;
    }
    if let Some(delay_ms) = batch.audio_delay_ms {
        state.status.audio_delay_ms = delay_ms;
        set_transient_notice(
            state,
            mpv.set_property_f64(c"audio-delay", delay_ms_to_seconds(delay_ms)),
            "Could not adjust audio delay",
        );
        changed = true;
    }
    if let Some(delay_ms) = batch.sub_delay_ms {
        state.status.sub_delay_ms = delay_ms;
        set_transient_notice(
            state,
            mpv.set_property_f64(c"sub-delay", delay_ms_to_seconds(delay_ms)),
            "Could not adjust subtitle delay",
        );
        changed = true;
    }
    if let Some(scale) = batch.sub_scale {
        state.status.sub_scale = scale;
        let _ = mpv.set_property_f64(c"sub-scale", scale);
        changed = true;
    }
    if let Some(pos) = batch.sub_pos {
        state.status.sub_pos = pos;
        let _ = mpv.set_property_i64(c"sub-pos", i64::from(pos));
        changed = true;
    }
    if let Some(fill) = batch.panscan_fill {
        state.status.panscan_fill = fill;
        let _ = mpv.set_property_f64(c"panscan", if fill { 1.0 } else { 0.0 });
        changed = true;
    }
    if let Some(ar) = batch.aspect_override {
        state.status.aspect_override = ar;
        let _ = mpv.set_property_str(c"video-aspect-override", ar.to_mpv_str());
        changed = true;
    }
    if let Some(crop) = batch.video_crop {
        state.status.video_crop = crop;
        let rect = crop.to_mpv_crop_rect(state.status.video_width, state.status.video_height);
        let _ = mpv.set_property_str(c"video-crop", &rect);
        changed = true;
    }
    if let Some(deg) = batch.video_rotate {
        state.status.video_rotate = deg;
        let _ = mpv.set_property_str(c"video-rotate", &deg.to_string());
        changed = true;
    }
    if let Some((flip_h, flip_v)) = batch.video_flip {
        state.status.flip_h = flip_h;
        state.status.flip_v = flip_v;
        let vf = build_mpv_vf_filter(flip_h, flip_v);
        set_transient_notice(
            state,
            mpv.set_property_str(c"vf", &vf),
            "Video flip filter unavailable",
        );
        changed = true;
    }
    if let Some(zoom) = batch.video_zoom {
        state.status.video_zoom = zoom;
        let _ = mpv.set_property_f64(c"video-zoom", zoom);
        changed = true;
    }
    if let Some(deint) = batch.deinterlace {
        state.status.deinterlace = deint;
        let _ = mpv.set_property_str(c"deinterlace", deint.to_mpv_str());
        changed = true;
    }
    if let Some(adj) = batch.video_adjustments {
        state.status.video_adjustments = adj;
        apply_video_adjustments_to_mpv(mpv, &adj);
        changed = true;
    }
    if let Some(hwdec) = batch.hwdec_enabled {
        state.status.hwdec_enabled = hwdec;
        let _ = mpv.set_property_str(c"hwdec", if hwdec { "auto-safe" } else { "no" });
        changed = true;
    }
    if let Some(target) = batch.seek {
        let secs = clamp_seek_seconds(target, state.status.duration);
        let formatted = format!("{secs:.6}");
        if let Err(err) = mpv.command(&["seek", &formatted, "absolute"]) {
            state.status.notice = Some(format!("Seek unavailable: {err}"));
        } else {
            state.status.position = Duration::from_secs_f64(secs);
            if state.status.duration.is_none_or(|d| secs < d.as_secs_f64()) {
                state.status.eof_reached = false;
            }
        }
        changed = true;
    }

    for cmd in batch.discrete {
        changed = true;
        match cmd {
            DiscreteCommand::Play => {
                play_with_eof_rewind(mpv, state);
            }
            DiscreteCommand::Pause => {
                state.status.paused = true;
                set_transient_notice(
                    state,
                    mpv.set_property_flag(c"pause", true),
                    "Could not pause playback",
                );
            }
            DiscreteCommand::TogglePause => {
                if state.status.paused || state.status.eof_reached {
                    play_with_eof_rewind(mpv, state);
                } else {
                    state.status.paused = true;
                    set_transient_notice(
                        state,
                        mpv.set_property_flag(c"pause", true),
                        "Could not pause playback",
                    );
                }
            }
            DiscreteCommand::StopAndRestart => {
                state.status.paused = true;
                state.status.eof_reached = false;
                state.status.position = Duration::ZERO;
                let _ = mpv.set_property_flag(c"pause", true);
                let _ = mpv.command(&["seek", "0", "absolute"]);
            }
            DiscreteCommand::ToggleMute => {
                state.status.muted = !state.status.muted;
                let effective = state.status.muted || state.status.compare_muted;
                set_transient_notice(
                    state,
                    mpv.set_property_flag(c"mute", effective),
                    "Could not toggle mute",
                );
            }
            DiscreteCommand::SeekRelative(delta) => {
                let target_secs = (state.status.position.as_secs_f64() + delta).max(0.0);
                let clamped =
                    clamp_seek_seconds(Duration::from_secs_f64(target_secs), state.status.duration);
                let formatted = format!("{delta:.3}");
                if mpv.command(&["seek", &formatted, "relative"]).is_ok() {
                    state.status.position = Duration::from_secs_f64(clamped);
                    if state
                        .status
                        .duration
                        .is_none_or(|d| clamped < d.as_secs_f64())
                    {
                        state.status.eof_reached = false;
                    }
                }
            }
            DiscreteCommand::FrameStep { forward } => {
                if state.status.kind == MediaKind::Audio {
                    state.status.notice = Some("Frame stepping applies to video only.".into());
                } else {
                    let op = if forward {
                        "frame-step"
                    } else {
                        "frame-back-step"
                    };
                    set_transient_notice(state, mpv.command(&[op]), "Frame step unavailable");
                }
            }
            DiscreteCommand::SetAbLoopA => {
                let secs = state.status.position.as_secs_f64().max(0.0);
                if mpv.set_property_f64(c"ab-loop-a", secs).is_ok() {
                    state.status.ab_loop_a = Some(Duration::from_secs_f64(secs));
                }
            }
            DiscreteCommand::SetAbLoopB => {
                let secs = state.status.position.as_secs_f64().max(0.0);
                if mpv.set_property_f64(c"ab-loop-b", secs).is_ok() {
                    state.status.ab_loop_b = Some(Duration::from_secs_f64(secs));
                }
            }
            DiscreteCommand::ClearAbLoop => {
                let _ = mpv.set_property_str(c"ab-loop-a", "no");
                let _ = mpv.set_property_str(c"ab-loop-b", "no");
                state.status.ab_loop_a = None;
                state.status.ab_loop_b = None;
            }
            DiscreteCommand::NextChapter => {
                if !state.status.chapters.is_empty() {
                    let next = state
                        .status
                        .current_chapter
                        .map_or(0, |idx| (idx + 1).min(state.status.chapters.len() - 1));
                    if let Some(ch) = state.status.chapters.get(next).cloned() {
                        let secs = clamp_seek_seconds(ch.start, state.status.duration);
                        let _ = mpv.command(&["seek", &format!("{secs:.6}"), "absolute"]);
                    }
                } else {
                    let _ = mpv.command(&["add", "chapter", "1"]);
                }
            }
            DiscreteCommand::PreviousChapter => {
                if !state.status.chapters.is_empty() {
                    let prev = state
                        .status
                        .current_chapter
                        .map_or(0, |idx| idx.saturating_sub(1));
                    if let Some(ch) = state.status.chapters.get(prev).cloned() {
                        let secs = clamp_seek_seconds(ch.start, state.status.duration);
                        let _ = mpv.command(&["seek", &format!("{secs:.6}"), "absolute"]);
                    }
                } else {
                    let _ = mpv.command(&["add", "chapter", "-1"]);
                }
            }
            DiscreteCommand::SetAudioDevice(dev) => {
                let target = if dev.trim().is_empty() {
                    "auto".to_owned()
                } else {
                    dev
                };
                if mpv.set_property_str(c"audio-device", &target).is_ok() {
                    state.status.audio_device = target;
                }
            }
            DiscreteCommand::SetVideoTrack(track) => {
                let val = match track {
                    Some(id) => id.to_string(),
                    None => "no".to_owned(),
                };
                set_transient_notice(
                    state,
                    mpv.set_property_str(c"vid", &val),
                    "Could not switch video track",
                );
            }
            DiscreteCommand::SelectAudioTrack(id) => {
                set_transient_notice(
                    state,
                    mpv.set_property_str(c"aid", &id.to_string()),
                    "Could not switch audio track",
                );
            }
            DiscreteCommand::SelectSubtitle(choice) => {
                let res = match choice {
                    SubtitleChoice::Off => mpv.set_property_str(c"sid", "no"),
                    SubtitleChoice::Track(id) => mpv.set_property_str(c"sid", &id.to_string()),
                };
                set_transient_notice(state, res, "Could not switch subtitles");
            }
            DiscreteCommand::AddExternalSubtitle(path) => match validate_external_subtitle(&path) {
                Ok(sub_str) => match mpv.command(&["sub-add", &sub_str, "select"]) {
                    Ok(()) => {
                        let name = path.file_name().unwrap_or_default().to_string_lossy();
                        state.status.notice = Some(format!("Loaded subtitles: {name}"));
                    }
                    Err(err) => {
                        state.status.notice = Some(format!("Could not load subtitles: {err}"));
                    }
                },
                Err(err) => {
                    state.status.notice = Some(err);
                }
            },
            DiscreteCommand::SelectChapter(index) => {
                if let Some(ch) = state.status.chapters.get(index).cloned() {
                    let secs = clamp_seek_seconds(ch.start, state.status.duration);
                    let formatted = format!("{secs:.6}");
                    set_transient_notice(
                        state,
                        mpv.command(&["seek", &formatted, "absolute"]),
                        "Could not jump to chapter",
                    );
                } else {
                    set_transient_notice(
                        state,
                        mpv.set_property_i64(c"chapter", index as i64),
                        "Could not jump to chapter",
                    );
                }
            }
            DiscreteCommand::ScreenshotToFile {
                source,
                target,
                reply,
            } => {
                let res = export_screenshot_no_clobber(mpv, &source, &target);
                let _ = reply.send(res);
            }
        }
    }

    changed
}

fn play_with_eof_rewind(mpv: &MpvInstance, state: &mut WorkerState) {
    if state.status.eof_reached {
        let _ = mpv.command(&["seek", "0", "absolute"]);
        state.status.eof_reached = false;
        state.status.position = Duration::ZERO;
    }
    state.status.paused = false;
    set_transient_notice(
        state,
        mpv.set_property_flag(c"pause", false),
        "Could not start playback",
    );
}

fn validate_external_subtitle(path: &Path) -> Result<String, String> {
    if !path.is_absolute() {
        return Err("Choose an absolute subtitle file path.".into());
    }
    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("Cannot read subtitle file {}: {e}", path.display()))?;
    if !meta.is_file() || focusview_file_identity::is_reparse_or_link(path, &meta) {
        return Err("Subtitle path must be an ordinary local file.".into());
    }
    if meta.len() > 64 * 1024 * 1024 {
        return Err("Subtitle file exceeds the 64 MiB limit.".into());
    }
    mpv_path_string(path)
}

fn export_screenshot_no_clobber(
    mpv: &MpvInstance,
    source: &Path,
    target: &Path,
) -> Result<PathBuf, String> {
    if !target.is_absolute() {
        return Err("Choose an absolute PNG destination path.".into());
    }
    if !target
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
    {
        return Err("Choose a .png output filename.".into());
    }
    if same_windows_path(source, target) {
        return Err("Choose a new output file; the original video cannot be overwritten.".into());
    }
    let parent = target
        .parent()
        .ok_or_else(|| "Output folder is missing.".to_owned())?;
    let parent_meta = fs::symlink_metadata(parent).map_err(|e| e.to_string())?;
    if !parent_meta.is_dir() || focusview_file_identity::is_reparse_or_link(parent, &parent_meta) {
        return Err("Output folder is not a valid local directory.".into());
    }
    let final_target = parent.join(
        target
            .file_name()
            .ok_or_else(|| "Output filename missing.".to_owned())?,
    );
    if final_target.try_exists().map_err(|e| e.to_string())? {
        return Err("Destination file already exists; choose a new name.".into());
    }

    let nonce = EXPORT_NONCE.fetch_add(1, Ordering::Relaxed);
    let staged = parent.join(format!(
        ".focusview-frame-{}-{nonce}.png",
        std::process::id()
    ));
    struct CleanupStaged(PathBuf, bool);
    impl Drop for CleanupStaged {
        fn drop(&mut self) {
            if !self.1 {
                let _ = fs::remove_file(&self.0);
            }
        }
    }
    let mut guard = CleanupStaged(staged.clone(), false);
    let staged_str = mpv_path_string(&staged)?;
    mpv.command(&["screenshot-to-file", &staged_str, "video"])
        .map_err(|e| format!("Could not capture video frame: {e}"))?;

    let meta = fs::metadata(&staged).map_err(|e| format!("Captured frame missing: {e}"))?;
    if !meta.is_file() || meta.len() < 8 {
        return Err("Captured video frame was empty.".into());
    }

    #[cfg(windows)]
    focusview_file_identity::move_file_no_replace(&staged, &final_target)
        .map_err(|e| format!("Destination collision or rename error: {e}"))?;
    #[cfg(not(windows))]
    {
        if final_target.exists() {
            return Err("Destination file already exists.".into());
        }
        fs::rename(&staged, &final_target).map_err(|e| e.to_string())?;
    }

    guard.1 = true;
    Ok(final_target)
}

fn same_windows_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| -> String {
        let s = p.to_string_lossy().replace('/', "\\");
        let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
        s.trim_end_matches('\\').to_ascii_lowercase()
    };
    norm(a) == norm(b)
}

fn process_event(mpv: &MpvInstance, event: &mpv_event, state: &mut WorkerState) -> bool {
    match event.event_id {
        MPV_EVENT_FILE_LOADED => {
            state.status.opened = true;
            state.status.error = None;
            if let Some(resume) = state.pending_resume.take() {
                let secs = clamp_seek_seconds(resume, state.status.duration);
                if secs > 0.0 {
                    let formatted = format!("{secs:.6}");
                    let _ = mpv.command(&["seek", &formatted, "absolute"]);
                }
            }
            true
        }
        MPV_EVENT_PLAYBACK_RESTART | MPV_EVENT_VIDEO_RECONFIG | MPV_EVENT_AUDIO_RECONFIG => true,
        MPV_EVENT_END_FILE => {
            if !event.data.is_null() {
                // SAFETY: `MPV_EVENT_END_FILE` sets `data` to `*const mpv_event_end_file`.
                let end = unsafe { &*event.data.cast::<mpv_event_end_file>() };
                if end.reason == MPV_END_FILE_REASON_ERROR {
                    let detail = if end.error < 0 {
                        mpv.lib().error_message(end.error)
                    } else {
                        "Unrecognized or corrupt media stream".to_owned()
                    };
                    let msg = match &state.last_log_error {
                        Some(log) if !log.is_empty() => format!("{detail} ({log})"),
                        _ => detail,
                    };
                    state.status.error = Some(msg);
                    state.status.playing = false;
                    return true;
                } else if end.reason == MPV_END_FILE_REASON_EOF {
                    state.status.eof_reached = true;
                    state.status.playing = false;
                    return true;
                }
            }
            false
        }
        MPV_EVENT_LOG_MESSAGE => {
            if !event.data.is_null() {
                // SAFETY: `MPV_EVENT_LOG_MESSAGE` sets `data` to `*const mpv_event_log_message`.
                let log = unsafe { &*event.data.cast::<mpv_event_log_message>() };
                if !log.text.is_null() {
                    // SAFETY: NUL-terminated string owned by event.
                    let text = unsafe { CStr::from_ptr(log.text) }
                        .to_string_lossy()
                        .trim()
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(180)
                        .collect::<String>();
                    if !text.is_empty() {
                        state.last_log_error = Some(text);
                    }
                }
            }
            false
        }
        MPV_EVENT_PROPERTY_CHANGE => {
            if event.data.is_null() {
                return false;
            }
            // SAFETY: `MPV_EVENT_PROPERTY_CHANGE` sets `data` to `*const mpv_event_property`.
            let prop = unsafe { &*event.data.cast::<mpv_event_property>() };
            handle_property_change(mpv, event.reply_userdata, prop, state)
        }
        _ => false,
    }
}

fn handle_property_change(
    mpv: &MpvInstance,
    id: u64,
    prop: &mpv_event_property,
    state: &mut WorkerState,
) -> bool {
    let read_f64 = || -> Option<f64> {
        (prop.format == MPV_FORMAT_DOUBLE && !prop.data.is_null())
            // SAFETY: format == MPV_FORMAT_DOUBLE guarantees `*const f64`.
            .then(|| unsafe { *prop.data.cast::<f64>() })
            .filter(|v| v.is_finite())
    };
    let read_i64 = || -> Option<i64> {
        (prop.format == MPV_FORMAT_INT64 && !prop.data.is_null())
            // SAFETY: format == MPV_FORMAT_INT64 guarantees `*const i64`.
            .then(|| unsafe { *prop.data.cast::<i64>() })
    };
    let read_flag = || -> Option<bool> {
        (prop.format == MPV_FORMAT_FLAG && !prop.data.is_null())
            // SAFETY: format == MPV_FORMAT_FLAG guarantees `*const c_int`.
            .then(|| unsafe { *prop.data.cast::<c_int>() != 0 })
    };
    let read_str = || -> Option<String> {
        if prop.format != MPV_FORMAT_STRING || prop.data.is_null() {
            return None;
        }
        // SAFETY: for `MPV_FORMAT_STRING`, `prop.data` is `*const *const c_char`.
        let c_ptr = unsafe { *prop.data.cast::<*const std::ffi::c_char>() };
        if c_ptr.is_null() {
            None
        } else {
            // SAFETY: non-null NUL-terminated UTF-8 string.
            Some(
                unsafe { CStr::from_ptr(c_ptr) }
                    .to_string_lossy()
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(512)
                    .collect(),
            )
        }
    };
    let read_node = || -> Option<NodeValue> {
        (prop.format == MPV_FORMAT_NODE && !prop.data.is_null())
            // SAFETY: format == MPV_FORMAT_NODE guarantees `*const mpv_node`.
            .then(|| unsafe { NodeValue::from_raw(&*prop.data.cast::<mpv_node>()) })
    };

    match id {
        PROP_TIME_POS => {
            if let Some(secs) = read_f64() {
                let pos = Duration::from_secs_f64(secs.max(0.0));
                state.status.position = match state.status.duration {
                    Some(end) => pos.min(end),
                    None => pos,
                };
            }
            // Do NOT force an immediate UI wakeup on every single micro-tick;
            // `should_publish` throttles pure time-pos updates cleanly to ~20 Hz.
            false
        }
        PROP_DURATION => {
            state.status.duration = read_f64().filter(|&d| d > 0.0).map(Duration::from_secs_f64);
            if state.status.duration.is_some() {
                state.status.opened = true;
            }
            true
        }
        PROP_PAUSE => {
            if let Some(paused) = read_flag() {
                state.status.paused = paused;
                return true;
            }
            false
        }
        PROP_EOF_REACHED => {
            if let Some(eof) = read_flag() {
                state.status.eof_reached = eof;
                if eof && let Some(end) = state.status.duration {
                    state.status.position = end;
                }
                return true;
            }
            false
        }
        PROP_VOLUME => {
            if let Some(vol) = read_f64() {
                state.status.volume_percent = clamp_volume_percent(vol);
                return true;
            }
            false
        }
        PROP_MUTE => {
            if let Some(effective_mute) = read_flag() {
                if !state.status.compare_muted {
                    state.status.muted = effective_mute;
                }
                return true;
            }
            false
        }
        PROP_SPEED => {
            if let Some(speed) = read_f64() {
                state.status.rate = clamp_rate(speed);
                return true;
            }
            false
        }
        PROP_SEEKABLE => {
            if let Some(seekable) = read_flag() {
                state.status.seekable = seekable;
                return true;
            }
            false
        }
        PROP_TRACK_LIST => {
            if let Some(node) = read_node() {
                let parsed = parse_track_list_all(&node);
                state.status.video_tracks = parsed.video_tracks;
                state.status.selected_video = parsed.selected_video;
                state.status.audio_tracks = parsed.audio_tracks;
                state.status.selected_audio = parsed.selected_audio;
                state.status.subtitle_tracks = parsed.subtitle_tracks;
                state.status.selected_subtitle = parsed.selected_subtitle;
                return true;
            }
            false
        }
        PROP_CHAPTER_LIST => {
            if let Some(node) = read_node() {
                state.status.chapters = parse_chapter_list(&node);
                return true;
            }
            false
        }
        PROP_CHAPTER => {
            state.status.current_chapter = read_i64().and_then(|idx| usize::try_from(idx).ok());
            true
        }
        PROP_VIDEO_W => {
            if let Some(w) = read_i64().and_then(|v| u32::try_from(v).ok()) {
                state.status.video_width = w;
                if w > 0 && state.status.video_height > 0 {
                    state.status.opened = true;
                    if state.status.video_crop != VideoCropPreset::Default {
                        let rect = state
                            .status
                            .video_crop
                            .to_mpv_crop_rect(w, state.status.video_height);
                        let _ = mpv.set_property_str(c"video-crop", &rect);
                    }
                }
                return true;
            }
            false
        }
        PROP_VIDEO_H => {
            if let Some(h) = read_i64().and_then(|v| u32::try_from(v).ok()) {
                state.status.video_height = h;
                if state.status.video_width > 0 && h > 0 {
                    state.status.opened = true;
                    if state.status.video_crop != VideoCropPreset::Default {
                        let rect = state
                            .status
                            .video_crop
                            .to_mpv_crop_rect(state.status.video_width, h);
                        let _ = mpv.set_property_str(c"video-crop", &rect);
                    }
                }
                return true;
            }
            false
        }
        PROP_VIDEO_ASPECT => {
            state.status.video_aspect = read_f64().filter(|&a| a > 0.01 && a < 100.0);
            true
        }
        PROP_HWDEC_CURRENT => {
            state.status.hwdec_current = read_str().unwrap_or_default();
            true
        }
        PROP_VIDEO_CODEC => {
            state.status.video_codec = read_str().unwrap_or_default();
            true
        }
        PROP_AUDIO_CODEC => {
            state.status.audio_codec = read_str().unwrap_or_default();
            true
        }
        PROP_AUDIO_RATE => {
            state.status.audio_sample_rate =
                read_i64().and_then(|v| u32::try_from(v).ok()).unwrap_or(0);
            true
        }
        PROP_AUDIO_CHANNELS => {
            state.status.audio_channels =
                read_i64().and_then(|v| u32::try_from(v).ok()).unwrap_or(0);
            true
        }
        PROP_MEDIA_TITLE => {
            state.status.media_title = read_str().unwrap_or_default();
            true
        }
        PROP_METADATA => {
            if let Some(node) = read_node() {
                state.status.tags = parse_metadata_tags(&node);
                return true;
            }
            false
        }
        PROP_CORE_IDLE => {
            if let Some(idle) = read_flag() {
                state.status.core_idle = idle;
                return true;
            }
            false
        }
        PROP_AUDIO_DELAY => {
            if let Some(secs) = read_f64() {
                state.status.audio_delay_ms = clamp_audio_delay_ms((secs * 1000.0).round() as i32);
                return true;
            }
            false
        }
        PROP_SUB_DELAY => {
            if let Some(secs) = read_f64() {
                state.status.sub_delay_ms = clamp_sub_delay_ms((secs * 1000.0).round() as i32);
                return true;
            }
            false
        }
        PROP_AB_LOOP_A => {
            state.status.ab_loop_a = read_node().as_ref().and_then(parse_ab_loop_node);
            true
        }
        PROP_AB_LOOP_B => {
            state.status.ab_loop_b = read_node().as_ref().and_then(parse_ab_loop_node);
            true
        }
        PROP_LOOP_FILE => {
            if let Some(node) = read_node() {
                state.status.loop_file = parse_loop_file_node(&node);
                return true;
            }
            false
        }
        PROP_AUDIO_DEVICE_LIST => {
            if let Some(node) = read_node() {
                state.status.audio_devices = parse_audio_device_list(&node);
                return true;
            }
            false
        }
        PROP_AUDIO_DEVICE => {
            if let Some(dev) = read_str() {
                state.status.audio_device = if dev.is_empty() {
                    "auto".to_owned()
                } else {
                    dev
                };
                return true;
            }
            false
        }
        PROP_ESTIMATED_VF_FPS => {
            let quantized = read_f64()
                .filter(|&f| f > 0.5 && f < 1000.0)
                .map(|f| (f * 100.0).round() / 100.0);
            state.status.video_fps = quantized.or(state.container_fps);
            false
        }
        PROP_CONTAINER_FPS => {
            let quantized = read_f64()
                .filter(|&f| f > 0.5 && f < 1000.0)
                .map(|f| (f * 100.0).round() / 100.0);
            state.container_fps = quantized;
            if state.status.video_fps.is_none() {
                state.status.video_fps = quantized;
                return true;
            }
            false
        }
        PROP_VIDEO_BITRATE => {
            state.status.video_bitrate_bps = read_node().as_ref().and_then(parse_bitrate_bps);
            false
        }
        PROP_AUDIO_BITRATE => {
            state.status.audio_bitrate_bps = read_node().as_ref().and_then(parse_bitrate_bps);
            false
        }
        PROP_VO_CONFIGURED => {
            if let Some(ready) = read_flag() {
                let changed = state.status.vo_configured != ready;
                state.status.vo_configured = ready;
                return changed;
            }
            false
        }
        _ => false,
    }
}

fn should_publish(state: &mut WorkerState, force_notify: bool) -> bool {
    if state.status == state.last_published {
        return false;
    }
    if force_notify {
        state.last_time_publish = Instant::now();
        return true;
    }
    // Only `position` / live telemetry changed: publish at ~20 Hz (every >= 45 ms) so timeline
    // scrubbing is smooth without repainting egui 60–100 times per second.
    let now = Instant::now();
    let delta = state
        .status
        .position
        .abs_diff(state.last_published.position);
    if delta >= Duration::from_millis(45)
        || now.saturating_duration_since(state.last_time_publish) >= Duration::from_millis(50)
    {
        state.last_time_publish = now;
        true
    } else {
        false
    }
}

pub fn parse_ab_loop_node(node: &NodeValue) -> Option<Duration> {
    node.as_f64()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(Duration::from_secs_f64)
}

pub fn parse_loop_file_node(node: &NodeValue) -> bool {
    match node {
        NodeValue::Flag(b) => *b,
        NodeValue::Int64(n) => *n != 0,
        NodeValue::String(s) => {
            !s.is_empty() && !s.eq_ignore_ascii_case("no") && !s.eq_ignore_ascii_case("false")
        }
        _ => false,
    }
}

pub fn parse_bitrate_bps(node: &NodeValue) -> Option<u64> {
    let raw = node.as_f64().filter(|v| v.is_finite() && *v > 0.0)?;
    // Quantize to nearest 1 kbps to suppress sub-kilobit VBR jitter.
    let kbps = (raw / 1000.0).round() as u64;
    (kbps > 0).then_some(kbps * 1000)
}

pub fn parse_audio_device_list(node: &NodeValue) -> Vec<AudioDeviceInfo> {
    let Some(entries) = node.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(entries.len().min(64));
    for entry in entries.iter().take(64) {
        let Some(map) = entry.as_map() else {
            continue;
        };
        let name = clean_field(map, "name");
        if name.is_empty() {
            continue;
        }
        let desc = clean_field(map, "description");
        let description = if desc.is_empty() {
            if name == "auto" {
                "System default".to_owned()
            } else {
                name.clone()
            }
        } else {
            desc
        };
        out.push(AudioDeviceInfo { name, description });
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedTrackList {
    pub video_tracks: Vec<VideoTrackInfo>,
    pub selected_video: Option<i64>,
    pub audio_tracks: Vec<AudioTrackInfo>,
    pub selected_audio: Option<i64>,
    pub subtitle_tracks: Vec<SubtitleTrackInfo>,
    pub selected_subtitle: SubtitleChoice,
}

/// Parses `libmpv`'s `track-list` node into typed audio & subtitle track lists.
pub fn parse_track_list(
    node: &NodeValue,
) -> (
    Vec<AudioTrackInfo>,
    Option<i64>,
    Vec<SubtitleTrackInfo>,
    SubtitleChoice,
) {
    let parsed = parse_track_list_all(node);
    (
        parsed.audio_tracks,
        parsed.selected_audio,
        parsed.subtitle_tracks,
        parsed.selected_subtitle,
    )
}

/// Parses `libmpv`'s `track-list` node into typed video, audio & subtitle track lists.
pub fn parse_track_list_all(node: &NodeValue) -> ParsedTrackList {
    let mut video_tracks = Vec::new();
    let mut selected_video = None;
    let mut audio_tracks = Vec::new();
    let mut selected_audio = None;
    let mut subtitle_tracks = Vec::new();
    let mut selected_subtitle = SubtitleChoice::Off;

    let Some(entries) = node.as_array() else {
        return ParsedTrackList {
            video_tracks,
            selected_video,
            audio_tracks,
            selected_audio,
            subtitle_tracks,
            selected_subtitle,
        };
    };

    for entry in entries.iter().take(256) {
        let Some(map) = entry.as_map() else {
            continue;
        };
        let Some(id) = map.get("id").and_then(NodeValue::as_i64) else {
            continue;
        };
        let Some(kind) = map.get("type").and_then(NodeValue::as_str) else {
            continue;
        };
        let title = clean_field(map, "title");
        let lang = clean_field(map, "lang");
        let codec = clean_field(map, "codec");
        let selected = map
            .get("selected")
            .and_then(NodeValue::as_bool)
            .unwrap_or(false);
        let external = map
            .get("external")
            .and_then(NodeValue::as_bool)
            .unwrap_or(false);
        let default = map
            .get("default")
            .and_then(NodeValue::as_bool)
            .unwrap_or(false);
        let forced = map
            .get("forced")
            .and_then(NodeValue::as_bool)
            .unwrap_or(false);
        let albumart = map
            .get("albumart")
            .and_then(NodeValue::as_bool)
            .unwrap_or(false);

        let label = build_track_label(id, &title, &lang, &codec, external, default, forced);

        match kind {
            "video" if !albumart => {
                if selected {
                    selected_video = Some(id);
                }
                let width = map
                    .get("demux-w")
                    .and_then(NodeValue::as_i64)
                    .and_then(|v| u32::try_from(v).ok())
                    .unwrap_or(0);
                let height = map
                    .get("demux-h")
                    .and_then(NodeValue::as_i64)
                    .and_then(|v| u32::try_from(v).ok())
                    .unwrap_or(0);
                let fps = map
                    .get("demux-fps")
                    .and_then(NodeValue::as_f64)
                    .filter(|v| v.is_finite() && *v > 0.0);
                let mut v_label = label;
                if width > 0 && height > 0 {
                    v_label = format!("{v_label} · {width}×{height}");
                }
                video_tracks.push(VideoTrackInfo {
                    id,
                    label: v_label,
                    codec,
                    width,
                    height,
                    fps,
                    selected,
                });
            }
            "audio" => {
                if selected {
                    selected_audio = Some(id);
                }
                audio_tracks.push(AudioTrackInfo {
                    id,
                    label,
                    codec,
                    lang,
                    selected,
                });
            }
            "sub" => {
                if selected {
                    selected_subtitle = SubtitleChoice::Track(id);
                }
                subtitle_tracks.push(SubtitleTrackInfo {
                    id,
                    label,
                    codec,
                    lang,
                    external,
                    selected,
                });
            }
            _ => {}
        }
    }

    ParsedTrackList {
        video_tracks,
        selected_video,
        audio_tracks,
        selected_audio,
        subtitle_tracks,
        selected_subtitle,
    }
}

fn build_track_label(
    id: i64,
    title: &str,
    lang: &str,
    codec: &str,
    external: bool,
    default: bool,
    forced: bool,
) -> String {
    let mut parts = Vec::with_capacity(4);
    if !title.is_empty() {
        parts.push(title.to_owned());
    }
    if !lang.is_empty() && !title.eq_ignore_ascii_case(lang) {
        parts.push(lang.to_uppercase());
    }
    if parts.is_empty() {
        parts.push(format!("Track {id}"));
    }
    if !codec.is_empty() {
        parts.push(codec.to_uppercase());
    }
    let mut flags = Vec::new();
    if external {
        flags.push("External");
    }
    if forced {
        flags.push("Forced");
    } else if default {
        flags.push("Default");
    }
    if !flags.is_empty() {
        parts.push(format!("[{}]", flags.join(", ")));
    }
    parts.join(" · ")
}

/// Parses `libmpv`'s `chapter-list` node into ordered `ChapterInfo` items.
pub fn parse_chapter_list(node: &NodeValue) -> Vec<ChapterInfo> {
    let Some(entries) = node.as_array() else {
        return Vec::new();
    };
    let mut chapters = Vec::with_capacity(entries.len().min(512));
    for (index, entry) in entries.iter().take(512).enumerate() {
        let Some(map) = entry.as_map() else {
            continue;
        };
        let time = map
            .get("time")
            .and_then(NodeValue::as_f64)
            .filter(|t| t.is_finite() && *t >= 0.0)
            .unwrap_or(0.0);
        let raw_title = clean_field(map, "title");
        let title = if raw_title.is_empty() {
            format!("Chapter {}", index + 1)
        } else {
            raw_title
        };
        chapters.push(ChapterInfo {
            index,
            title,
            start: Duration::from_secs_f64(time),
        });
    }
    chapters
}

/// Case-insensitively extracts `title`, `artist`, `album`, and `year`/`date` from `metadata`.
pub fn parse_metadata_tags(node: &NodeValue) -> MediaTags {
    let Some(map) = node.as_map() else {
        return MediaTags::default();
    };
    let find_any = |candidates: &[&str]| -> String {
        for wanted in candidates {
            for (k, v) in map {
                if k.eq_ignore_ascii_case(wanted)
                    && let Some(s) = v.as_str()
                {
                    let cleaned: String = s
                        .trim()
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(256)
                        .collect();
                    if !cleaned.is_empty() {
                        return cleaned;
                    }
                }
            }
        }
        String::new()
    };

    MediaTags {
        title: find_any(&["title", "TITLE"]),
        artist: find_any(&["artist", "album_artist", "albumartist", "performer"]),
        album: find_any(&["album"]),
        year: find_any(&["date", "year", "TYER", "TDRC"]),
    }
}

fn clean_field(map: &BTreeMap<String, NodeValue>, key: &str) -> String {
    map.get(key)
        .and_then(NodeValue::as_str)
        .map(|s| {
            s.trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(120)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rapid_slider_commands_coalesce_to_final_values_while_preserving_discrete_order() {
        let q = CommandQueue::new();
        for i in 1..=200 {
            q.push(MediaCommand::Seek(Duration::from_millis(i * 50)));
            q.push(MediaCommand::SetVolumePercent((i % 150) as f64));
            q.push(MediaCommand::SetAudioDelayMs((i as i32) * 5 - 500));
            q.push(MediaCommand::SetSubDelayMs(-(i as i32) * 10));
            q.push(MediaCommand::SetSubScale(0.5 + (i as f64) * 0.01));
            q.push(MediaCommand::SetSubPos((i % 100) as i32));
            q.push(MediaCommand::SetVideoZoom(((i % 20) as f64) * 0.1));
            q.push(MediaCommand::SetVideoAdjustments(VideoAdjustments {
                brightness: (i as i32) - 100,
                contrast: 10,
                saturation: -5,
                gamma: 0,
                hue: 0,
                sharpen: 0.4,
                deband: true,
            }));
            q.push(MediaCommand::SetEqualizer(EqualizerConfig::new([
                (i % 12) as i8,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
            ])));
        }
        q.push(MediaCommand::Play);
        q.push(MediaCommand::SeekRelative(5.0));
        q.push(MediaCommand::SeekRelative(5.0));
        q.push(MediaCommand::SetAbLoopA);
        q.push(MediaCommand::FrameStep { forward: true });
        q.push(MediaCommand::SelectAudioTrack(2));
        q.push(MediaCommand::SelectSubtitle(SubtitleChoice::Track(3)));

        let batch = q.drain_coalesced();
        assert!(!batch.quit);
        assert_eq!(batch.seek, Some(Duration::from_millis(10_000)));
        assert_eq!(batch.volume_percent, Some(50.0));
        assert_eq!(batch.audio_delay_ms, Some(500));
        assert_eq!(batch.sub_delay_ms, Some(-2_000));
        assert_eq!(batch.sub_scale, Some(2.5));
        assert_eq!(batch.sub_pos, Some(0));
        assert_eq!(batch.video_zoom, Some(0.0));
        assert_eq!(
            batch.video_adjustments,
            Some(VideoAdjustments {
                brightness: 100,
                contrast: 10,
                saturation: -5,
                gamma: 0,
                hue: 0,
                sharpen: 0.4,
                deband: true,
            })
        );
        assert_eq!(
            batch.equalizer,
            Some(EqualizerConfig::new([8, 0, 0, 0, 0, 0, 0, 0, 0, 0]))
        );
        assert_eq!(batch.discrete.len(), 6);
        assert!(matches!(batch.discrete[0], DiscreteCommand::Play));
        assert!(
            matches!(batch.discrete[1], DiscreteCommand::SeekRelative(d) if (d - 10.0).abs() < 1e-6)
        );
        assert!(matches!(batch.discrete[2], DiscreteCommand::SetAbLoopA));
        assert!(matches!(
            batch.discrete[3],
            DiscreteCommand::FrameStep { forward: true }
        ));
        assert!(matches!(
            batch.discrete[4],
            DiscreteCommand::SelectAudioTrack(2)
        ));
        assert!(matches!(
            batch.discrete[5],
            DiscreteCommand::SelectSubtitle(SubtitleChoice::Track(3))
        ));
    }

    #[test]
    fn track_chapter_device_ab_loop_and_metadata_nodes_parse_cleanly() {
        let track_node = NodeValue::Array(vec![
            NodeValue::Map(BTreeMap::from([
                ("id".into(), NodeValue::Int64(1)),
                ("type".into(), NodeValue::String("video".into())),
                ("codec".into(), NodeValue::String("hevc".into())),
                ("demux-w".into(), NodeValue::Int64(3840)),
                ("demux-h".into(), NodeValue::Int64(2160)),
                ("demux-fps".into(), NodeValue::Double(59.94)),
                ("selected".into(), NodeValue::Flag(true)),
            ])),
            NodeValue::Map(BTreeMap::from([
                ("id".into(), NodeValue::Int64(99)),
                ("type".into(), NodeValue::String("video".into())),
                ("albumart".into(), NodeValue::Flag(true)),
                ("selected".into(), NodeValue::Flag(false)),
            ])),
            NodeValue::Map(BTreeMap::from([
                ("id".into(), NodeValue::Int64(1)),
                ("type".into(), NodeValue::String("audio".into())),
                ("lang".into(), NodeValue::String("jpn".into())),
                ("codec".into(), NodeValue::String("flac".into())),
                ("default".into(), NodeValue::Flag(true)),
                ("selected".into(), NodeValue::Flag(false)),
            ])),
            NodeValue::Map(BTreeMap::from([
                ("id".into(), NodeValue::Int64(2)),
                ("type".into(), NodeValue::String("audio".into())),
                ("title".into(), NodeValue::String("Commentary".into())),
                ("lang".into(), NodeValue::String("eng".into())),
                ("codec".into(), NodeValue::String("opus".into())),
                ("selected".into(), NodeValue::Flag(true)),
            ])),
            NodeValue::Map(BTreeMap::from([
                ("id".into(), NodeValue::Int64(4)),
                ("type".into(), NodeValue::String("sub".into())),
                ("title".into(), NodeValue::String("Signs & Songs".into())),
                ("codec".into(), NodeValue::String("ass".into())),
                ("external".into(), NodeValue::Flag(true)),
                ("selected".into(), NodeValue::Flag(true)),
            ])),
        ]);

        let parsed = parse_track_list_all(&track_node);
        assert_eq!(
            parsed.video_tracks.len(),
            1,
            "albumart attachment excluded from video tracks"
        );
        assert_eq!(parsed.selected_video, Some(1));
        assert!(parsed.video_tracks[0].label.contains("3840×2160"));
        assert_eq!(parsed.audio_tracks.len(), 2);
        assert_eq!(parsed.selected_audio, Some(2));
        assert!(parsed.audio_tracks[0].label.contains("JPN"));
        assert!(parsed.audio_tracks[0].label.contains("FLAC"));
        assert!(parsed.audio_tracks[1].label.contains("Commentary"));
        assert_eq!(parsed.subtitle_tracks.len(), 1);
        assert_eq!(parsed.selected_subtitle, SubtitleChoice::Track(4));
        assert!(parsed.subtitle_tracks[0].external);
        assert!(parsed.subtitle_tracks[0].label.contains("ASS"));
        assert!(parsed.subtitle_tracks[0].label.contains("[External]"));

        assert_eq!(parse_ab_loop_node(&NodeValue::String("no".into())), None);
        assert_eq!(
            parse_ab_loop_node(&NodeValue::Double(12.5)),
            Some(Duration::from_millis(12_500))
        );
        assert!(!parse_loop_file_node(&NodeValue::String("no".into())));
        assert!(parse_loop_file_node(&NodeValue::String("inf".into())));
        assert_eq!(
            parse_bitrate_bps(&NodeValue::Double(940_412.0)),
            Some(940_000)
        );

        let dev_node = NodeValue::Array(vec![
            NodeValue::Map(BTreeMap::from([
                ("name".into(), NodeValue::String("auto".into())),
                (
                    "description".into(),
                    NodeValue::String("Autoselect device".into()),
                ),
            ])),
            NodeValue::Map(BTreeMap::from([
                (
                    "name".into(),
                    NodeValue::String("wasapi/{headphones}".into()),
                ),
                (
                    "description".into(),
                    NodeValue::String("Headphones (USB DAC)".into()),
                ),
            ])),
        ]);
        let devices = parse_audio_device_list(&dev_node);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[1].name, "wasapi/{headphones}");
        assert_eq!(devices[1].description, "Headphones (USB DAC)");

        let chapter_node = NodeValue::Array(vec![
            NodeValue::Map(BTreeMap::from([
                ("title".into(), NodeValue::String("Intro".into())),
                ("time".into(), NodeValue::Double(0.0)),
            ])),
            NodeValue::Map(BTreeMap::from([("time".into(), NodeValue::Double(92.5))])),
        ]);
        let chapters = parse_chapter_list(&chapter_node);
        assert_eq!(chapters.len(), 2);
        assert_eq!(chapters[0].title, "Intro");
        assert_eq!(chapters[1].title, "Chapter 2");
        assert_eq!(chapters[1].start, Duration::from_millis(92_500));

        let meta_node = NodeValue::Map(BTreeMap::from([
            ("TITLE".into(), NodeValue::String(" Nocturne Op. 9 ".into())),
            ("Album_Artist".into(), NodeValue::String("Chopin".into())),
            (
                "album".into(),
                NodeValue::String("Complete Nocturnes".into()),
            ),
            ("DATE".into(), NodeValue::String("2025".into())),
        ]));
        let tags = parse_metadata_tags(&meta_node);
        assert_eq!(tags.title, "Nocturne Op. 9");
        assert_eq!(tags.artist, "Chopin");
        assert_eq!(tags.album, "Complete Nocturnes");
        assert_eq!(tags.year, "2025");
    }

    #[test]
    fn seek_clamps_to_zero_and_known_duration() {
        assert_eq!(
            clamp_seek_seconds(Duration::from_secs(50), Some(Duration::from_secs(20))),
            20.0
        );
        assert_eq!(
            clamp_seek_seconds(Duration::from_secs(5), Some(Duration::from_secs(20))),
            5.0
        );
        assert_eq!(clamp_seek_seconds(Duration::from_secs(5), None), 5.0);
    }
}
