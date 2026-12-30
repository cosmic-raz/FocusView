//! Bounded shared SDR ICC admission; never substitutes pixels for invalid profiles.
use moxcms::{ColorProfile, DataColorSpace, Layout, ParsingOptions, TransformOptions};
pub(crate) const MAX_ICC: usize = 4 * 1024 * 1024;
pub(crate) fn validate_transfer(profile: &ColorProfile) -> Result<(), String> {
    if profile.cicp.is_some_and(|c| {
        matches!(
            c.transfer_characteristics,
            moxcms::TransferCharacteristics::Smpte2084 | moxcms::TransferCharacteristics::Hlg
        )
    }) {
        return Err(
            "ICC-declared HDR is not supported; the PQ tone mapper requires PNG cICP".into(),
        );
    }
    Ok(())
}

pub fn check_icc_sdr(icc: &[u8]) -> Result<(), String> {
    parse_icc_sdr(icc).map(|_| ())
}
pub(crate) fn check_icc_space(icc: &[u8], expected: DataColorSpace) -> Result<(), String> {
    if parse_icc_sdr(icc)?.color_space != expected {
        return Err("ICC profile color space does not match the source samples".into());
    }
    Ok(())
}
pub(crate) fn parse_icc_sdr(icc: &[u8]) -> Result<ColorProfile, String> {
    if icc.len() > MAX_ICC {
        return Err("ICC profile exceeds 4 MiB".into());
    }
    let profile = ColorProfile::new_from_slice_with_options(
        icc,
        ParsingOptions {
            max_profile_size: MAX_ICC,
            max_allowed_clut_size: 4_000_000,
            max_allowed_trc_size: 40_000,
        },
    )
    .map_err(|e| format!("Invalid ICC profile: {e}"))?;
    validate_transfer(&profile)?;
    Ok(profile)
}

pub fn rgba8_transform(
    icc: &[u8],
) -> Result<std::sync::Arc<moxcms::Transform8BitExecutor>, String> {
    let source = parse_icc_sdr(icc)?;
    if source.color_space != DataColorSpace::Rgb {
        return Err("Animation ICC profile is not RGB".into());
    }
    source
        .create_transform_8bit(
            Layout::Rgba,
            &ColorProfile::new_srgb(),
            Layout::Rgba,
            TransformOptions::default(),
        )
        .map_err(|e| format!("Animation ICC normalization failed: {e}"))
}
