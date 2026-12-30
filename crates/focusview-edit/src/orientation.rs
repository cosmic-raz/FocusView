//! Non-destructive viewer D4 orientation. GUI, persistence, source identity and
//! codecs stay with their existing owners. Integer pixel and GPU-UV mapping use
//! one state convention: horizontal source flip, then clockwise quarter turns.
use crate::edit_model::Geometry;
use image::RgbaImage;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "Parts", into = "Parts")]
pub struct Orientation {
    turns: u8,
    flip: bool,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Parts {
    quarter_turns: i32,
    flip_horizontal: bool,
}
fn check_size([width, height]: [u32; 2]) -> Result<(), String> {
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 100_000_000 {
        Err("Viewer orientation is empty or exceeds the 100 megapixel raster budget".into())
    } else {
        Ok(())
    }
}
impl From<Parts> for Orientation {
    fn from(value: Parts) -> Self {
        Self::from_parts(value.quarter_turns, value.flip_horizontal)
    }
}
impl From<Orientation> for Parts {
    fn from(value: Orientation) -> Self {
        Self {
            quarter_turns: i32::from(value.turns),
            flip_horizontal: value.flip,
        }
    }
}
impl Orientation {
    pub const fn from_parts(turns: i32, flip: bool) -> Self {
        Self {
            turns: turns.rem_euclid(4) as u8,
            flip,
        }
    }
    pub const fn quarter_turns(self) -> u8 {
        self.turns
    }
    pub const fn flipped(self) -> bool {
        self.flip
    }
    pub const fn is_identity(self) -> bool {
        self.turns == 0 && !self.flip
    }
    pub const fn clockwise(self) -> Self {
        Self {
            turns: (self.turns + 1) % 4,
            ..self
        }
    }
    pub const fn flip_displayed_horizontally(self) -> Self {
        Self {
            turns: (4 - self.turns) % 4,
            flip: !self.flip,
        }
    }
    pub const fn dimensions(self, [w, h]: [u32; 2]) -> [u32; 2] {
        if self.turns % 2 == 1 { [h, w] } else { [w, h] }
    }
    pub const fn cache_tag(self) -> u8 {
        self.turns | ((self.flip as u8) << 2)
    }
    pub fn geometry(self) -> Vec<Geometry> {
        let mut result = Vec::with_capacity(4);
        if self.flip {
            result.push(Geometry::FlipHorizontal);
        }
        result.extend(std::iter::repeat_n(
            Geometry::Clockwise,
            self.turns as usize,
        ));
        result
    }
    /// Inverse normalized mapping from the displayed rectangle to the raw,
    /// already EXIF-oriented working texture. No color/alpha arithmetic.
    pub fn source_uv(self, [u, v]: [f32; 2]) -> [f32; 2] {
        let [mut x, y] = match self.turns {
            0 => [u, v],
            1 => [v, 1. - u],
            2 => [1. - u, 1. - v],
            _ => [1. - v, u],
        };
        if self.flip {
            x = 1. - x;
        }
        [x, y]
    }
    pub fn uv_corners(self) -> [[f32; 2]; 4] {
        [[0., 0.], [1., 0.], [1., 1.], [0., 1.]].map(|p| self.source_uv(p))
    }
    pub fn source_pixel(self, point: [u32; 2], source: [u32; 2]) -> Option<[u32; 2]> {
        let output = self.dimensions(source);
        if source.contains(&0) || point[0] >= output[0] || point[1] >= output[1] {
            return None;
        }
        Some(self.map_pixel(point, source))
    }
    fn map_pixel(self, [x, y]: [u32; 2], [w, h]: [u32; 2]) -> [u32; 2] {
        let [mut sx, sy] = match self.turns {
            0 => [x, y],
            1 => [y, h - 1 - x],
            2 => [w - 1 - x, h - 1 - y],
            _ => [w - 1 - y, x],
        };
        if self.flip {
            sx = w - 1 - sx;
        }
        [sx, sy]
    }
    /// Worker-side materialization of borrowed loaded pixels, with one output
    /// allocation. The source remains owned by its existing capture.
    pub fn copy_rgba(
        self,
        rgba: &[u8],
        input: [u32; 2],
        cancelled: impl Fn() -> bool,
    ) -> Result<RgbaImage, String> {
        check_size(input)?;
        if cancelled() {
            return Err("Viewer orientation cancelled".into());
        }
        if rgba.len() as u64 != u64::from(input[0]) * u64::from(input[1]) * 4 {
            return Err("Viewer orientation received malformed RGBA pixels".into());
        }
        let [width, height] = self.dimensions(input);
        let mut output = RgbaImage::new(width, height);
        for y in 0..height {
            if y % 16 == 0 && cancelled() {
                return Err("Viewer orientation cancelled".into());
            }
            for x in 0..width {
                let [sx, sy] = self.map_pixel([x, y], input);
                let offset = (sy as usize * input[0] as usize + sx as usize) * 4;
                output.put_pixel(
                    x,
                    y,
                    image::Rgba(rgba[offset..offset + 4].try_into().unwrap()),
                );
            }
        }
        if cancelled() {
            return Err("Viewer orientation cancelled".into());
        }
        Ok(output)
    }
    /// The CPU consumers use this same permutation. Identity retains the owned
    /// allocation; other states allocate at most one equally sized output.
    /// Cancellation never publishes a partial image. Callers retain their own
    /// stricter editor, native-clipboard, OCR and model admission limits.
    pub fn apply_owned(
        self,
        source: RgbaImage,
        cancelled: impl Fn() -> bool,
    ) -> Result<RgbaImage, String> {
        if cancelled() {
            return Err("Viewer orientation cancelled".into());
        }
        let input = [source.width(), source.height()];
        check_size(input)?;
        if self.is_identity() {
            return Ok(source);
        }
        let [width, height] = self.dimensions(input);
        let mut output = RgbaImage::new(width, height);
        for y in 0..height {
            if y % 16 == 0 && cancelled() {
                return Err("Viewer orientation cancelled".into());
            }
            for x in 0..width {
                let [sx, sy] = self.map_pixel([x, y], input);
                output.put_pixel(x, y, *source.get_pixel(sx, sy));
            }
        }
        if cancelled() {
            return Err("Viewer orientation cancelled".into());
        }
        Ok(output)
    }
}

#[cfg(test)]
#[path = "orientation_tests.rs"]
mod tests;
