//! On-demand `libmpv-2.dll` media engine, dynamic loader, DSP filter builder,
//! component installer, and zero-copy Win32 child-HWND / PiP video viewport.
//!
//! Constructing types or inspecting configuration performs zero DLL loading at
//! startup so photo-viewing launch incurs 0 ms of media engine overhead.

pub mod component;
pub mod dsp;
pub mod engine;
pub mod ffi;
pub mod video_host;

pub use component::{
    LIBMPV_DLL_NAME, MediaComponentInstaller, MediaEngineRelease, MediaEngineSource,
    MediaEngineStatus, MediaInstallReceipt, PUBLISHED_RELEASE, clear_cached_library,
    default_component_store_dir, discover_libmpv, load_or_get_library, uninstall_user_libmpv,
    validate_pe_dll_bytes,
};
pub use dsp::{
    AspectRatioOverride, AudioChannelMode, DeinterlaceMode, EQ_BAND_LABELS, EQ_BANDS_HZ,
    EQ_MAX_GAIN_DB, EQ_MIN_GAIN_DB, EQ_SHORT_LABELS, EqualizerConfig, EqualizerPreset,
    MAX_AUDIO_DELAY_MS, MAX_SUB_DELAY_MS, MAX_SUB_POS, MAX_SUB_SCALE, MAX_VIDEO_ADJUST,
    MAX_VIDEO_SHARPEN, MAX_VIDEO_ZOOM, MAX_VOLUME_PERCENT, MIN_AUDIO_DELAY_MS, MIN_SUB_DELAY_MS,
    MIN_SUB_POS, MIN_SUB_SCALE, MIN_VIDEO_ADJUST, MIN_VIDEO_SHARPEN, MIN_VIDEO_ZOOM,
    SUPPORTED_RATES, VideoAdjustments, VideoCropPreset, build_mpv_af_filter, build_mpv_vf_filter,
    clamp_audio_delay_ms, clamp_rate, clamp_sub_delay_ms, clamp_sub_pos, clamp_sub_scale,
    clamp_video_adjust, clamp_video_sharpen, clamp_video_zoom, clamp_volume_percent,
    normalize_video_rotate,
};
pub use engine::{
    AudioDeviceInfo, AudioTrackInfo, ChapterInfo, CoalescedCommands, CommandQueue,
    InitialMediaSettings, MediaCommand, MediaEngine, MediaKind, MediaStatus, MediaTags,
    SubtitleChoice, SubtitleTrackInfo, VideoTrackInfo,
};
pub use video_host::{DockedRect, PipAction, VideoHost};
