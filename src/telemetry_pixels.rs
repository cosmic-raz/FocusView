//! Bounded loaded-bitmap RGB telemetry. Pure pixel math; no GUI, I/O or worker lifetime.
#![forbid(unsafe_code)]
use focusview_edit::Orientation;
pub struct Pixels<'a> {
    rgba: &'a [u8],
    size: [u32; 2],
}
impl<'a> Pixels<'a> {
    pub fn new(rgba: &'a [u8], size: [u32; 2]) -> Result<Self, String> {
        let count = u64::from(size[0]) * u64::from(size[1]);
        if size.contains(&0) || count > 100_000_000 || count * 4 != rgba.len() as u64 {
            return Err("Telemetry pixels are empty, malformed or exceed100megapixels".into());
        }
        Ok(Self { rgba, size })
    }
    /// Original SoftwareBitmap storage is BGRA8 premultiplied. The host's
    /// working frame is straight RGBA; actual WinRT confirms nearest rounding
    /// for all65,536 channel/alpha pairs. No new color-profile interpretation.
    pub fn sample(&self, orientation: Orientation, displayed: [u32; 2]) -> Option<[u8; 3]> {
        let [x, y] = orientation.source_pixel(displayed, self.size)?;
        let offset = (y as usize * self.size[0] as usize + x as usize) * 4;
        let a = u16::from(self.rgba[offset + 3]);
        Some(
            [0, 1, 2]
                .map(|channel| ((u16::from(self.rgba[offset + channel]) * a + 127) / 255) as u8),
        )
    }
    pub fn histogram(
        &self,
        orientation: Orientation,
        cancelled: impl Fn() -> bool,
    ) -> Result<Histogram, String> {
        if cancelled() {
            return Err("Telemetry cancelled".into());
        }
        let [width, height] = orientation.dimensions(self.size);
        let mut result = Histogram {
            bins: [[0; 256]; 3],
            maximum: 0,
        };
        for y in (0..height).step_by(4) {
            if y & 31 == 0 && cancelled() {
                return Err("Telemetry cancelled".into());
            }
            for x in (0..width).step_by(4) {
                let rgb = self.sample(orientation, [x, y]).unwrap();
                for (channel, value) in rgb.into_iter().enumerate() {
                    let bin = &mut result.bins[channel][value as usize];
                    *bin += 1;
                    result.maximum = result.maximum.max(*bin);
                }
            }
        }
        if cancelled() {
            return Err("Telemetry cancelled".into());
        }
        Ok(result)
    }
}
pub struct Histogram {
    bins: [[u32; 256]; 3],
    maximum: u32,
}
impl Histogram {
    pub fn rgba(&self) -> Vec<u8> {
        let mut result = vec![0; 256 * 100 * 4];
        for x in 0..256 {
            let heights = self
                .bins
                .each_ref()
                .map(|bins| ((bins[x] as f32 / self.maximum as f32) * 100.) as usize);
            for y in 0..100 {
                let rgb = heights.map(|height| if y < height { 255 } else { 0 });
                if rgb != [0; 3] {
                    let offset = ((99 - y) * 256 + x) * 4;
                    result[offset..offset + 3].copy_from_slice(&rgb);
                    result[offset + 3] = 255;
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;
    use sha2::{Digest, Sha256};
    #[derive(Deserialize)]
    struct Oracle {
        reference: String,
        cases: Vec<Case>,
    }
    #[derive(Deserialize)]
    struct Case {
        width: u32,
        height: u32,
        turns: i32,
        flip: bool,
        rgba_sha256: String,
    }
    #[test]
    fn all_32_actual_original_winrt_histograms_match_exactly() {
        let oracle: Oracle =
            serde_json::from_str(include_str!("../tests/fixtures/histogram-original.json"))
                .unwrap();
        assert_eq!(oracle.reference, "020831ed3254c1b60ac652f96bedd3c50aab40b0");
        assert_eq!(oracle.cases.len(), 32);
        for case in oracle.cases {
            let mut rgba = Vec::new();
            for y in 0..case.height {
                for x in 0..case.width {
                    rgba.extend_from_slice(&[
                        ((x * 37 + y * 11 + 13) % 256) as u8,
                        ((x * 17 + y * 43 + 29) % 256) as u8,
                        ((x * 7 + y * 19 + 71) % 256) as u8,
                        ((x * 23 + y * 31) % 256) as u8,
                    ]);
                }
            }
            let pixels = Pixels::new(&rgba, [case.width, case.height]).unwrap();
            let histogram = pixels
                .histogram(Orientation::from_parts(case.turns, case.flip), || false)
                .unwrap();
            assert_eq!(
                format!("{:X}", Sha256::digest(histogram.rgba())),
                case.rgba_sha256,
                "{}x{} q{} flip{}",
                case.width,
                case.height,
                case.turns,
                case.flip
            );
        }
    }
    #[test]
    fn hostile_input_and_real_row_cancellation_never_publish_a_partial_histogram() {
        assert!(Pixels::new(&[], [u32::MAX, u32::MAX]).is_err());
        assert!(Pixels::new(&[0; 3], [1, 1]).is_err());
        assert!(Pixels::new(&[], [0, 1]).is_err());
        let rgba = vec![127; 64 * 64 * 4];
        let pixels = Pixels::new(&rgba, [64, 64]).unwrap();
        let calls = std::cell::Cell::new(0);
        assert!(
            pixels
                .histogram(Orientation::default(), || {
                    calls.set(calls.get() + 1);
                    calls.get() == 3
                })
                .is_err()
        );
        assert_eq!(calls.get(), 3);
        assert!(pixels.sample(Orientation::default(), [64, 0]).is_none());
    }
}
