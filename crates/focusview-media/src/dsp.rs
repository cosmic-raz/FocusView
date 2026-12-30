//! Audio DSP, 18-preset VLC 10-band equalizer FFmpeg `lavfi` filter generation,
//! loudness normalization (`dynaudnorm`), video adjustment/crop/transform math, and parameter clamping.

use serde::{Deserialize, Serialize};

pub const EQ_BANDS_HZ: [u32; 10] = [31, 62, 125, 250, 500, 1_000, 2_000, 4_000, 8_000, 16_000];
pub const EQ_BAND_LABELS: [&str; 10] = [
    "31 Hz", "62 Hz", "125 Hz", "250 Hz", "500 Hz", "1 kHz", "2 kHz", "4 kHz", "8 kHz", "16 kHz",
];
pub const EQ_SHORT_LABELS: [&str; 10] = [
    "31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k",
];
pub const EQ_MIN_GAIN_DB: i8 = -12;
pub const EQ_MAX_GAIN_DB: i8 = 12;

pub const MIN_AUDIO_DELAY_MS: i32 = -2_000;
pub const MAX_AUDIO_DELAY_MS: i32 = 2_000;

pub const MIN_SUB_DELAY_MS: i32 = -10_000;
pub const MAX_SUB_DELAY_MS: i32 = 10_000;

pub const MAX_VOLUME_PERCENT: f64 = 150.0;
pub const SUPPORTED_RATES: &[f64] = &[0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 4.0];

pub const MIN_VIDEO_ZOOM: f64 = -1.0;
pub const MAX_VIDEO_ZOOM: f64 = 2.0;

pub const MIN_VIDEO_ADJUST: i32 = -100;
pub const MAX_VIDEO_ADJUST: i32 = 100;

pub const MIN_VIDEO_SHARPEN: f32 = 0.0;
pub const MAX_VIDEO_SHARPEN: f32 = 1.0;

pub const MIN_SUB_SCALE: f64 = 0.5;
pub const MAX_SUB_SCALE: f64 = 2.5;

pub const MIN_SUB_POS: i32 = 0;
pub const MAX_SUB_POS: i32 = 100;

pub fn clamp_volume_percent(volume_percent: f64) -> f64 {
    if !volume_percent.is_finite() {
        100.0
    } else {
        volume_percent.clamp(0.0, MAX_VOLUME_PERCENT)
    }
}

pub fn clamp_rate(rate: f64) -> f64 {
    if !rate.is_finite() {
        1.0
    } else {
        rate.clamp(0.25, 4.0)
    }
}

pub fn clamp_audio_delay_ms(delay_ms: i32) -> i32 {
    delay_ms.clamp(MIN_AUDIO_DELAY_MS, MAX_AUDIO_DELAY_MS)
}

pub fn clamp_sub_delay_ms(delay_ms: i32) -> i32 {
    delay_ms.clamp(MIN_SUB_DELAY_MS, MAX_SUB_DELAY_MS)
}

pub fn delay_ms_to_seconds(delay_ms: i32) -> f64 {
    f64::from(delay_ms) / 1000.0
}

pub fn clamp_video_zoom(zoom: f64) -> f64 {
    if !zoom.is_finite() {
        0.0
    } else {
        zoom.clamp(MIN_VIDEO_ZOOM, MAX_VIDEO_ZOOM)
    }
}

pub fn clamp_video_adjust(value: i32) -> i32 {
    value.clamp(MIN_VIDEO_ADJUST, MAX_VIDEO_ADJUST)
}

pub fn clamp_video_sharpen(sharpen: f32) -> f32 {
    if !sharpen.is_finite() {
        0.0
    } else {
        sharpen.clamp(MIN_VIDEO_SHARPEN, MAX_VIDEO_SHARPEN)
    }
}

pub fn clamp_sub_scale(scale: f64) -> f64 {
    if !scale.is_finite() {
        1.0
    } else {
        scale.clamp(MIN_SUB_SCALE, MAX_SUB_SCALE)
    }
}

pub fn clamp_sub_pos(pos: i32) -> i32 {
    pos.clamp(MIN_SUB_POS, MAX_SUB_POS)
}

pub fn normalize_video_rotate(degrees: u16) -> u16 {
    match (degrees % 360) / 90 * 90 {
        90 => 90,
        180 => 180,
        270 => 270,
        _ => 0,
    }
}

/// Full VLC-parity 10-band graphic equalizer preset bank (`Flat` + 17 classic curves).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EqualizerPreset {
    Flat,
    BassBoost,
    VoiceClarity,
    Classical,
    Club,
    Dance,
    FullBassAndTreble,
    Headphones,
    LargeHall,
    Live,
    Party,
    Pop,
    Reggae,
    Rock,
    Soft,
    Techno,
    TrebleBoost,
    Loudness,
}

impl EqualizerPreset {
    pub const ALL: [Self; 18] = [
        Self::Flat,
        Self::BassBoost,
        Self::VoiceClarity,
        Self::Classical,
        Self::Club,
        Self::Dance,
        Self::FullBassAndTreble,
        Self::Headphones,
        Self::LargeHall,
        Self::Live,
        Self::Party,
        Self::Pop,
        Self::Reggae,
        Self::Rock,
        Self::Soft,
        Self::Techno,
        Self::TrebleBoost,
        Self::Loudness,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Flat => "Flat (Off)",
            Self::BassBoost => "Bass boost",
            Self::VoiceClarity => "Voice clarity",
            Self::Classical => "Classical",
            Self::Club => "Club",
            Self::Dance => "Dance",
            Self::FullBassAndTreble => "Full bass & treble",
            Self::Headphones => "Headphones",
            Self::LargeHall => "Large hall",
            Self::Live => "Live",
            Self::Party => "Party",
            Self::Pop => "Pop",
            Self::Reggae => "Reggae",
            Self::Rock => "Rock",
            Self::Soft => "Soft",
            Self::Techno => "Techno",
            Self::TrebleBoost => "Treble boost",
            Self::Loudness => "Loudness",
        }
    }

    pub const fn gains(self) -> [i8; 10] {
        match self {
            Self::Flat => [0; 10],
            Self::BassBoost => [5, 4, 3, 1, 0, 0, 0, 0, 0, 0],
            Self::VoiceClarity => [-3, -3, -2, 0, 1, 3, 3, 1, 0, 0],
            Self::Classical => [0, 0, 0, 0, 0, 0, -4, -4, -4, -6],
            Self::Club => [0, 0, 5, 3, 3, 3, 2, 0, 0, 0],
            Self::Dance => [6, 5, 2, 0, 0, -4, -5, -5, 0, 0],
            Self::FullBassAndTreble => [4, 4, 0, -5, -3, 1, 5, 7, 8, 8],
            Self::Headphones => [3, 7, 3, -2, -2, 1, 3, 6, 8, 9],
            Self::LargeHall => [6, 6, 4, 4, 0, -3, -3, -3, 0, 0],
            Self::Live => [-3, 0, 3, 3, 4, 4, 3, 2, 2, 1],
            Self::Party => [5, 5, 0, 0, 0, 0, 0, 0, 5, 5],
            Self::Pop => [-1, 3, 5, 5, 3, 0, -2, -2, -1, -1],
            Self::Reggae => [0, 0, 0, -4, 0, 4, 4, 0, 0, 0],
            Self::Rock => [5, 3, -3, -5, -2, 3, 6, 7, 7, 7],
            Self::Soft => [3, 1, 0, -2, 0, 3, 5, 6, 7, 8],
            Self::Techno => [5, 4, 0, -4, -3, 0, 5, 6, 6, 6],
            Self::TrebleBoost => [0, 0, 0, 0, 0, 1, 2, 4, 5, 5],
            Self::Loudness => [4, 3, 0, -1, -2, -1, 0, 2, 3, 4],
        }
    }
}

/// 10-band graphic equalizer configuration (`-12..=+12 dB` per octave band).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EqualizerConfig {
    pub gains_db: [i8; 10],
}

impl EqualizerConfig {
    pub const fn new(gains_db: [i8; 10]) -> Self {
        let mut clamped = [0i8; 10];
        let mut i = 0;
        while i < 10 {
            let g = gains_db[i];
            clamped[i] = if g < EQ_MIN_GAIN_DB {
                EQ_MIN_GAIN_DB
            } else if g > EQ_MAX_GAIN_DB {
                EQ_MAX_GAIN_DB
            } else {
                g
            };
            i += 1;
        }
        Self { gains_db: clamped }
    }

    pub const fn from_preset(preset: EqualizerPreset) -> Self {
        Self::new(preset.gains())
    }

    pub fn matching_preset(&self) -> Option<EqualizerPreset> {
        let clean = self.sanitized();
        EqualizerPreset::ALL
            .into_iter()
            .find(|preset| preset.gains() == clean.gains_db)
    }

    pub fn sanitized(self) -> Self {
        Self::new(self.gains_db)
    }

    pub fn is_flat(&self) -> bool {
        self.sanitized().gains_db.iter().all(|&g| g == 0)
    }

    /// Computes automatic anti-clipping preamp headroom in dB: `-max(positive_band_gains)`.
    ///
    /// Uses the maximum positive band boost rather than summing all bands so multi-band
    /// boosts preserve perceived loudness while preventing peak clipping in any boosted band.
    pub fn preamp_db(&self) -> i8 {
        let clean = self.sanitized();
        let max_positive = clean
            .gains_db
            .iter()
            .copied()
            .filter(|&g| g > 0)
            .max()
            .unwrap_or(0);
        -max_positive
    }

    /// Builds the `libmpv` `af` property value (`lavfi=[...]`) without loudness normalization.
    pub fn to_mpv_af_filter(&self) -> String {
        build_mpv_af_filter(self, false)
    }

    /// Builds the `libmpv` `af` property value (`lavfi=[...]`), optionally appending
    /// Night Mode / Volume Normalization (`dynaudnorm=f=150:g=15`).
    pub fn to_mpv_af_filter_with_loudness(&self, normalize_loudness: bool) -> String {
        build_mpv_af_filter(self, normalize_loudness)
    }
}

/// Builds the `libmpv` `af` property string combining 10-band EQ and optional Night Mode
/// (`dynaudnorm=f=150:g=15`).
///
/// - Returns `""` when EQ is flat AND `!normalize_loudness`, clearing `af` for bit-exact bypass.
/// - Emits `lavfi=[dynaudnorm=f=150:g=15]` standalone when EQ is flat and `normalize_loudness` is on.
/// - Appends `dynaudnorm=f=150:g=15` after anti-clipping preamp and active EQ bands when both are on.
pub fn build_mpv_af_filter(eq: &EqualizerConfig, normalize_loudness: bool) -> String {
    let clean = eq.sanitized();
    if clean.is_flat() && !normalize_loudness {
        return String::new();
    }
    let mut stages = Vec::with_capacity(12);
    if !clean.is_flat() {
        let preamp = clean.preamp_db();
        if preamp < 0 {
            stages.push(format!("volume={preamp}dB"));
        }
        for (hz, gain) in EQ_BANDS_HZ.into_iter().zip(clean.gains_db) {
            if gain != 0 {
                stages.push(format!("equalizer=f={hz}:t=q:w=1.41:g={gain}"));
            }
        }
    }
    if normalize_loudness {
        stages.push("dynaudnorm=f=150:g=15".to_owned());
    }
    format!("lavfi=[{}]", stages.join(","))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioChannelMode {
    #[default]
    Auto,
    Stereo,
    Mono,
}

impl AudioChannelMode {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Stereo, Self::Mono];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Stereo => "Stereo",
            Self::Mono => "Mono",
        }
    }

    pub const fn to_mpv_str(self) -> &'static str {
        match self {
            Self::Auto => "auto-safe",
            Self::Stereo => "stereo",
            Self::Mono => "mono",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AspectRatioOverride {
    #[default]
    Default,
    Ratio16x9,
    Ratio4x3,
    Ratio21x9,
    Ratio1x1,
    Ratio16x10,
    Ratio9x16,
}

impl AspectRatioOverride {
    pub const ALL: [Self; 7] = [
        Self::Default,
        Self::Ratio16x9,
        Self::Ratio4x3,
        Self::Ratio21x9,
        Self::Ratio1x1,
        Self::Ratio16x10,
        Self::Ratio9x16,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Ratio16x9 => "16:9",
            Self::Ratio4x3 => "4:3",
            Self::Ratio21x9 => "21:9",
            Self::Ratio1x1 => "1:1",
            Self::Ratio16x10 => "16:10",
            Self::Ratio9x16 => "9:16",
        }
    }

    pub const fn to_mpv_str(self) -> &'static str {
        match self {
            Self::Default => "-1",
            Self::Ratio16x9 => "16:9",
            Self::Ratio4x3 => "4:3",
            Self::Ratio21x9 => "21:9",
            Self::Ratio1x1 => "1:1",
            Self::Ratio16x10 => "16:10",
            Self::Ratio9x16 => "9:16",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoCropPreset {
    #[default]
    Default,
    Crop16x9,
    Crop16x10,
    Crop4x3,
    Crop235,
    Crop1x1,
}

impl VideoCropPreset {
    pub const ALL: [Self; 6] = [
        Self::Default,
        Self::Crop16x9,
        Self::Crop16x10,
        Self::Crop4x3,
        Self::Crop235,
        Self::Crop1x1,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Crop16x9 => "16:9",
            Self::Crop16x10 => "16:10",
            Self::Crop4x3 => "4:3",
            Self::Crop235 => "2.35:1",
            Self::Crop1x1 => "1:1",
        }
    }

    pub const fn target_aspect(self) -> Option<f64> {
        match self {
            Self::Default => None,
            Self::Crop16x9 => Some(16.0 / 9.0),
            Self::Crop16x10 => Some(16.0 / 10.0),
            Self::Crop4x3 => Some(4.0 / 3.0),
            Self::Crop235 => Some(2.35),
            Self::Crop1x1 => Some(1.0),
        }
    }

    /// Computes centered even-aligned pixel crop geometry `WxH+X+Y` for `libmpv`'s `video-crop`.
    /// Returns `""` when `Default` or when source dimensions are unknown / already match.
    pub fn to_mpv_crop_rect(self, src_w: u32, src_h: u32) -> String {
        let Some(target_ar) = self.target_aspect() else {
            return String::new();
        };
        if src_w < 2 || src_h < 2 {
            return String::new();
        }
        let src_ar = f64::from(src_w) / f64::from(src_h);
        if (src_ar - target_ar).abs() < 0.005 {
            return String::new();
        }
        if src_ar > target_ar {
            let raw_w = (f64::from(src_h) * target_ar).round() as u32;
            let crop_w = (raw_w.clamp(2, src_w)) & !1;
            let crop_w = crop_w.max(2).min(src_w);
            let x = (src_w - crop_w) / 2;
            format!("{crop_w}x{src_h}+{x}+0")
        } else {
            let raw_h = (f64::from(src_w) / target_ar).round() as u32;
            let crop_h = (raw_h.clamp(2, src_h)) & !1;
            let crop_h = crop_h.max(2).min(src_h);
            let y = (src_h - crop_h) / 2;
            format!("{src_w}x{crop_h}+0+{y}")
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeinterlaceMode {
    #[default]
    Off,
    Auto,
    On,
}

impl DeinterlaceMode {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Off, Self::On];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Off => "Off",
            Self::On => "On",
        }
    }

    pub const fn to_mpv_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Off => "no",
            Self::On => "yes",
        }
    }
}

/// Real-time GPU shader video adjustments (`-100..=100` color properties, `0.0..=1.0` sharpen, `deband`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VideoAdjustments {
    pub brightness: i32,
    pub contrast: i32,
    pub saturation: i32,
    pub gamma: i32,
    pub hue: i32,
    pub sharpen: f32,
    pub deband: bool,
}

impl VideoAdjustments {
    pub fn sanitized(self) -> Self {
        Self {
            brightness: clamp_video_adjust(self.brightness),
            contrast: clamp_video_adjust(self.contrast),
            saturation: clamp_video_adjust(self.saturation),
            gamma: clamp_video_adjust(self.gamma),
            hue: clamp_video_adjust(self.hue),
            sharpen: clamp_video_sharpen(self.sharpen),
            deband: self.deband,
        }
    }

    pub fn is_default(&self) -> bool {
        let s = self.sanitized();
        s.brightness == 0
            && s.contrast == 0
            && s.saturation == 0
            && s.gamma == 0
            && s.hue == 0
            && s.sharpen.abs() < 0.001
            && !s.deband
    }
}

/// Builds the `libmpv` `vf` property string for horizontal/vertical video flip.
pub fn build_mpv_vf_filter(flip_h: bool, flip_v: bool) -> String {
    match (flip_h, flip_v) {
        (false, false) => String::new(),
        (true, false) => "lavfi=[hflip]".to_owned(),
        (false, true) => "lavfi=[vflip]".to_owned(),
        (true, true) => "lavfi=[hflip,vflip]".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_equalizer_clears_af_filter_and_has_zero_preamp() {
        let eq = EqualizerConfig::default();
        assert!(eq.is_flat());
        assert_eq!(eq.preamp_db(), 0);
        assert_eq!(eq.to_mpv_af_filter(), "");
        assert_eq!(eq.matching_preset(), Some(EqualizerPreset::Flat));
    }

    #[test]
    fn vlc_18_presets_have_valid_bounded_curves_and_matching_lookup() {
        assert_eq!(EqualizerPreset::ALL.len(), 18);
        for preset in EqualizerPreset::ALL {
            assert!(!preset.label().is_empty());
            let gains = preset.gains();
            for g in gains {
                assert!(
                    (EQ_MIN_GAIN_DB..=EQ_MAX_GAIN_DB).contains(&g),
                    "preset {preset:?} gain {g} out of -12..=12 dB"
                );
            }
            let cfg = EqualizerConfig::from_preset(preset);
            assert_eq!(cfg.matching_preset(), Some(preset));
            let max_pos = gains.into_iter().filter(|&g| g > 0).max().unwrap_or(0);
            assert_eq!(cfg.preamp_db(), -max_pos);
        }
        let custom = EqualizerConfig::new([1, 2, 3, 4, 5, -1, -2, -3, -4, -5]);
        assert_eq!(custom.matching_preset(), None);
    }

    #[test]
    fn loudness_normalization_works_standalone_and_combined_with_eq() {
        let flat = EqualizerConfig::default();
        assert_eq!(
            flat.to_mpv_af_filter_with_loudness(true),
            "lavfi=[dynaudnorm=f=150:g=15]"
        );

        let rock = EqualizerConfig::from_preset(EqualizerPreset::Rock);
        let combined = rock.to_mpv_af_filter_with_loudness(true);
        assert!(combined.starts_with("lavfi=[volume=-7dB,equalizer=f=31:t=q:w=1.41:g=5"));
        assert!(combined.ends_with(",dynaudnorm=f=150:g=15]"));
    }

    #[test]
    fn preamp_uses_max_positive_boost_not_sum_of_bands() {
        let eq = EqualizerConfig::new([6, 6, 4, 2, 0, -3, -5, 0, 0, 0]);
        // Max positive band is +6 dB (NOT +18 dB sum).
        assert_eq!(eq.preamp_db(), -6);
        assert_eq!(
            eq.to_mpv_af_filter(),
            "lavfi=[volume=-6dB,equalizer=f=31:t=q:w=1.41:g=6,equalizer=f=62:t=q:w=1.41:g=6,equalizer=f=125:t=q:w=1.41:g=4,equalizer=f=250:t=q:w=1.41:g=2,equalizer=f=1000:t=q:w=1.41:g=-3,equalizer=f=2000:t=q:w=1.41:g=-5]"
        );
    }

    #[test]
    fn cut_only_equalizer_omits_volume_preamp_and_skips_zero_bands() {
        let eq = EqualizerConfig::new([-4, 0, -2, 0, 0, 0, 0, 0, 0, -6]);
        assert_eq!(eq.preamp_db(), 0);
        assert_eq!(
            eq.to_mpv_af_filter(),
            "lavfi=[equalizer=f=31:t=q:w=1.41:g=-4,equalizer=f=125:t=q:w=1.41:g=-2,equalizer=f=16000:t=q:w=1.41:g=-6]"
        );
    }

    #[test]
    fn out_of_range_gains_delays_and_video_params_clamp_cleanly() {
        let eq = EqualizerConfig::new([50, -50, 12, -12, 0, 0, 0, 0, 0, 0]);
        assert_eq!(eq.gains_db[0], 12);
        assert_eq!(eq.gains_db[1], -12);
        assert_eq!(eq.preamp_db(), -12);

        assert_eq!(clamp_audio_delay_ms(-5000), -2000);
        assert_eq!(clamp_audio_delay_ms(5000), 2000);
        assert_eq!(delay_ms_to_seconds(-250), -0.25);

        assert_eq!(clamp_sub_delay_ms(-25000), -10000);
        assert_eq!(clamp_sub_delay_ms(25000), 10000);

        assert_eq!(clamp_volume_percent(200.0), 150.0);
        assert_eq!(clamp_volume_percent(-5.0), 0.0);
        assert_eq!(clamp_volume_percent(f64::NAN), 100.0);

        assert_eq!(clamp_video_zoom(5.0), 2.0);
        assert_eq!(clamp_video_zoom(-3.0), -1.0);
        assert_eq!(clamp_video_zoom(f64::NAN), 0.0);

        assert_eq!(clamp_sub_scale(0.1), 0.5);
        assert_eq!(clamp_sub_scale(4.0), 2.5);
        assert_eq!(clamp_sub_pos(-20), 0);
        assert_eq!(clamp_sub_pos(140), 100);

        assert_eq!(normalize_video_rotate(0), 0);
        assert_eq!(normalize_video_rotate(90), 90);
        assert_eq!(normalize_video_rotate(270), 270);
        assert_eq!(normalize_video_rotate(360), 0);
        assert_eq!(normalize_video_rotate(450), 90);

        let adj = VideoAdjustments {
            brightness: 150,
            contrast: -150,
            saturation: 25,
            gamma: 0,
            hue: 0,
            sharpen: 2.5,
            deband: true,
        }
        .sanitized();
        assert_eq!(adj.brightness, 100);
        assert_eq!(adj.contrast, -100);
        assert_eq!(adj.sharpen, 1.0);
        assert!(!adj.is_default());
        assert!(VideoAdjustments::default().is_default());
    }

    #[test]
    fn crop_aspect_override_and_vf_flip_builders_produce_exact_mpv_values() {
        assert_eq!(AspectRatioOverride::Default.to_mpv_str(), "-1");
        assert_eq!(AspectRatioOverride::Ratio21x9.to_mpv_str(), "21:9");
        assert_eq!(AspectRatioOverride::Ratio9x16.to_mpv_str(), "9:16");

        assert_eq!(VideoCropPreset::Default.to_mpv_crop_rect(1920, 1080), "");
        // 16:9 source cropped to 16:9 -> no-op
        assert_eq!(VideoCropPreset::Crop16x9.to_mpv_crop_rect(1920, 1080), "");
        // 1920x1080 cropped to 1:1 -> 1080x1080+420+0
        assert_eq!(
            VideoCropPreset::Crop1x1.to_mpv_crop_rect(1920, 1080),
            "1080x1080+420+0"
        );
        // 1920x1080 cropped to 2.35:1 -> 1920x816+0+132 (even-aligned)
        assert_eq!(
            VideoCropPreset::Crop235.to_mpv_crop_rect(1920, 1080),
            "1920x816+0+132"
        );

        assert_eq!(build_mpv_vf_filter(false, false), "");
        assert_eq!(build_mpv_vf_filter(true, false), "lavfi=[hflip]");
        assert_eq!(build_mpv_vf_filter(false, true), "lavfi=[vflip]");
        assert_eq!(build_mpv_vf_filter(true, true), "lavfi=[hflip,vflip]");
    }
}
