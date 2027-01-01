//! Non-destructive document model. History shares immutable generated pixels.
//! Geometry is in source/output pixel space; markup is normalized to the current
//! logical output. The immutable source image is owned by the worker/session.
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, fmt, sync::Arc};

pub const MAX_EDIT_BYTES: u64 = 400_000_000;
pub const MAX_EDIT_EDGE: u32 = 16_384;
pub const MAX_OPERATIONS: usize = 64;
pub const MAX_HISTORY: usize = 64;
const MAX_HISTORY_REPLACEMENT_BYTES: usize = 512 * 1024 * 1024;
pub const MAX_STROKES: usize = 128;
pub const MAX_POINTS: usize = 16384;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TonalFilter {
    #[default]
    None,
    Clean,
    Warm,
    Cool,
    Fade,
    Punch,
    Mono,
    Vivid,
    Matte,
    Film,
    Sepia,
    Cyan,
    Rose,
    Noir,
    Soft,
    Dramatic,
}
impl TonalFilter {
    pub const ALL: [Self; 16] = [
        Self::None,
        Self::Clean,
        Self::Warm,
        Self::Cool,
        Self::Fade,
        Self::Punch,
        Self::Mono,
        Self::Vivid,
        Self::Matte,
        Self::Film,
        Self::Sepia,
        Self::Cyan,
        Self::Rose,
        Self::Noir,
        Self::Soft,
        Self::Dramatic,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "NONE",
            Self::Clean => "CLEAN",
            Self::Warm => "WARM",
            Self::Cool => "COOL",
            Self::Fade => "FADE",
            Self::Punch => "PUNCH",
            Self::Mono => "MONO",
            Self::Vivid => "VIVID",
            Self::Matte => "MATTE",
            Self::Film => "FILM",
            Self::Sepia => "SEPIA",
            Self::Cyan => "CYAN",
            Self::Rose => "ROSE",
            Self::Noir => "NOIR",
            Self::Soft => "SOFT",
            Self::Dramatic => "DRAMATIC",
        }
    }
    pub fn display_name(self) -> &'static str {
        match self {
            Self::None => "Original",
            Self::Clean => "Clean",
            Self::Warm => "Warm",
            Self::Cool => "Cool",
            Self::Fade => "Fade",
            Self::Punch => "Punch",
            Self::Mono => "Mono",
            Self::Vivid => "Vivid",
            Self::Matte => "Matte",
            Self::Film => "Film",
            Self::Sepia => "Sepia",
            Self::Cyan => "Cyan",
            Self::Rose => "Rose",
            Self::Noir => "Noir",
            Self::Soft => "Soft",
            Self::Dramatic => "Dramatic",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Adjustments {
    pub brightness: f32,
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub saturation: f32,
    pub warmth: f32,
    pub tint: f32,
    pub fade: f32,
    pub grain: f32,
    pub sharpness: f32,
    pub clarity: f32,
    pub vignette: f32,
    pub auto_enhance: bool,
    pub filter: TonalFilter,
    pub filter_strength: f32,
}
impl Default for Adjustments {
    fn default() -> Self {
        Self {
            brightness: 0.0,
            exposure: 0.0,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            saturation: 0.0,
            warmth: 0.0,
            tint: 0.0,
            fade: 0.0,
            grain: 0.0,
            sharpness: 0.0,
            clarity: 0.0,
            vignette: 0.0,
            auto_enhance: false,
            filter: TonalFilter::None,
            filter_strength: 100.0,
        }
    }
}
fn finite(value: f32, lo: f32, hi: f32) -> f32 {
    if value.is_finite() {
        value.clamp(lo, hi)
    } else {
        0.0
    }
}
impl Adjustments {
    pub fn sanitized(mut self) -> Self {
        self.brightness = finite(self.brightness, -100.0, 100.0);
        self.exposure = finite(self.exposure, -2.0, 2.0);
        self.contrast = finite(self.contrast, -100.0, 100.0);
        self.highlights = finite(self.highlights, -100.0, 100.0);
        self.shadows = finite(self.shadows, -100.0, 100.0);
        self.saturation = finite(self.saturation, -100.0, 100.0);
        self.warmth = finite(self.warmth, -100.0, 100.0);
        self.tint = finite(self.tint, -100.0, 100.0);
        self.fade = finite(self.fade, 0.0, 100.0);
        self.grain = finite(self.grain, 0.0, 100.0);
        self.sharpness = finite(self.sharpness, 0.0, 100.0);
        self.clarity = finite(self.clarity, -100.0, 100.0);
        self.vignette = finite(self.vignette, 0.0, 100.0);
        self.filter_strength = if self.filter_strength.is_finite() {
            self.filter_strength.clamp(0.0, 100.0)
        } else {
            100.0
        };
        self
    }
    pub fn is_identity(&self) -> bool {
        let s = (*self).sanitized();
        s.brightness == 0.0
            && s.exposure == 0.0
            && s.contrast == 0.0
            && s.highlights == 0.0
            && s.shadows == 0.0
            && s.saturation == 0.0
            && s.warmth == 0.0
            && s.tint == 0.0
            && s.fade == 0.0
            && s.grain == 0.0
            && s.sharpness == 0.0
            && s.clarity == 0.0
            && s.vignette == 0.0
            && !s.auto_enhance
            && (s.filter == TonalFilter::None || s.filter_strength == 0.0)
    }
}

/// Crop ratios are expressed in output pixels, not normalized canvas units.
pub fn crop_aspect_ratio(preset: usize, size: [u32; 2]) -> Option<f32> {
    match preset {
        1 if size[0] > 0 && size[1] > 0 => Some(size[0] as f32 / size[1] as f32),
        2 => Some(1.0),
        3 => Some(4.0 / 3.0),
        4 => Some(3.0 / 2.0),
        5 => Some(16.0 / 9.0),
        6 => Some(9.0 / 16.0),
        7 => Some(4.0 / 5.0),
        8 => Some(5.0 / 4.0),
        9 => Some(3.0 / 4.0),
        10 => Some(2.0 / 3.0),
        11 => Some(5.0 / 7.0),
        12 => Some(7.0 / 5.0),
        13 => Some(1.0 / 2.0),
        14 => Some(2.0),
        15 => Some(21.0 / 9.0),
        _ => None,
    }
}

/// Selecting an aspect preset immediately reshapes the current crop about its
/// center, fitting inside it. It must not depend on a subsequent pointer drag.
pub fn fit_crop_aspect(crop: [f32; 4], size: [u32; 2], preset: usize) -> [f32; 4] {
    fit_crop_ratio(crop, size, crop_aspect_ratio(preset, size))
}

/// Fit a pixel aspect ratio, including an explicitly swapped orientation.
pub fn fit_crop_ratio(crop: [f32; 4], size: [u32; 2], ratio: Option<f32>) -> [f32; 4] {
    let Some(ratio) = ratio else {
        return crop;
    };
    if size.contains(&0) || crop.iter().any(|v| !v.is_finite()) || !ratio.is_finite() || ratio <= 0.
    {
        return [0.0, 0.0, 1.0, 1.0];
    }
    let left = crop[0].clamp(0.0, 1.0);
    let top = crop[1].clamp(0.0, 1.0);
    let right = crop[2].clamp(left, 1.0);
    let bottom = crop[3].clamp(top, 1.0);
    let width_px = (right - left) * size[0] as f32;
    let height_px = (bottom - top) * size[1] as f32;
    let width = width_px.min(height_px * ratio) / size[0] as f32;
    let height = height_px.min(width_px / ratio) / size[1] as f32;
    let cx = (left + right) * 0.5;
    let cy = (top + bottom) * 0.5;
    [
        cx - width * 0.5,
        cy - height * 0.5,
        cx + width * 0.5,
        cy + height * 0.5,
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Geometry {
    Clockwise,
    CounterClockwise,
    FlipHorizontal,
    FlipVertical,
    Crop {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    },
    Straighten(f32),
    Resize {
        width: u32,
        height: u32,
    },
}
pub fn check_size(size: [u32; 2]) -> Result<(), String> {
    if size[0] == 0
        || size[1] == 0
        || size[0] > MAX_EDIT_EDGE
        || size[1] > MAX_EDIT_EDGE
        || u64::from(size[0]) * u64::from(size[1]) * 4 > MAX_EDIT_BYTES
    {
        return Err("Editor output exceeds 16384 pixels per side or 100 MP (400 MB) RGBA8. No downscaled copy is silently exported.".into());
    }
    Ok(())
}
impl Geometry {
    pub fn output_size(self, input: [u32; 2]) -> Result<[u32; 2], String> {
        let [w, h] = input;
        let out = match self {
            Self::Clockwise | Self::CounterClockwise => [h, w],
            Self::FlipHorizontal | Self::FlipVertical => input,
            Self::Crop {
                x,
                y,
                width,
                height,
            } => {
                if width == 0
                    || height == 0
                    || x.checked_add(width).is_none_or(|r| r > w)
                    || y.checked_add(height).is_none_or(|b| b > h)
                {
                    return Err("Crop must be nonempty and inside the current image.".into());
                }
                [width, height]
            }
            Self::Resize { width, height } => [width, height],
            Self::Straighten(degrees) => {
                if !degrees.is_finite() || degrees.abs() > 45.0 {
                    return Err("Straighten must be between -45 and +45 degrees.".into());
                }
                let (sin, cos) = degrees.to_radians().sin_cos();
                [
                    (w as f32 * cos.abs() + h as f32 * sin.abs()).ceil() as u32,
                    (h as f32 * cos.abs() + w as f32 * sin.abs()).ceil() as u32,
                ]
            }
        };
        check_size(out)?;
        Ok(out)
    }
    pub fn map_point(self, p: [f32; 2], input: [u32; 2]) -> Result<[f32; 2], String> {
        let out = self.output_size(input)?;
        let [x, y] = p;
        let mapped = match self {
            Self::Clockwise => [1.0 - y, x],
            Self::CounterClockwise => [y, 1.0 - x],
            Self::FlipHorizontal => [1.0 - x, y],
            Self::FlipVertical => [x, 1.0 - y],
            Self::Crop {
                x: left,
                y: top,
                width,
                height,
            } => [
                (x * input[0] as f32 - left as f32) / width as f32,
                (y * input[1] as f32 - top as f32) / height as f32,
            ],
            Self::Resize { .. } => p,
            Self::Straighten(degrees) => {
                let (sin, cos) = degrees.to_radians().sin_cos();
                let px = (x - 0.5) * input[0] as f32;
                let py = (y - 0.5) * input[1] as f32;
                [
                    (cos * px - sin * py) / out[0] as f32 + 0.5,
                    (sin * px + cos * py) / out[1] as f32 + 0.5,
                ]
            }
        };
        if mapped.iter().any(|v| !v.is_finite() || v.abs() > 65536.0) {
            return Err("Markup geometry exceeds the safe coordinate range.".into());
        }
        Ok(mapped)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MarkupTool {
    #[default]
    Pen,
    Pencil,
    Highlighter,
    Line,
    Arrow,
}
impl MarkupTool {
    pub const ALL: [Self; 5] = [
        Self::Pen,
        Self::Pencil,
        Self::Highlighter,
        Self::Line,
        Self::Arrow,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Pen => "PEN",
            Self::Pencil => "PENCIL",
            Self::Highlighter => "HIGHLIGHTER",
            Self::Line => "LINE",
            Self::Arrow => "ARROW",
        }
    }
    pub fn opacity(self) -> f32 {
        match self {
            Self::Highlighter => 89.0 / 255.0,
            Self::Pencil => 217.0 / 255.0,
            _ => 1.0,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Markup {
    pub tool: MarkupTool,
    pub rgb: [u8; 3],
    /// Percentage of the smaller logical image side; source-independent.
    pub width_percent: f32,
    pub points: Vec<[f32; 2]>,
    /// Transformed convex visibility mask. None means the canvas at creation;
    /// an empty polygon means this annotation was wholly cropped away.
    pub clip: Option<Vec<[f32; 2]>>,
}
fn intersect_crop(mut polygon: Vec<[f32; 2]>, bounds: [f32; 4]) -> Vec<[f32; 2]> {
    for (axis, limit, greater) in [
        (0, bounds[0], true),
        (0, bounds[2], false),
        (1, bounds[1], true),
        (1, bounds[3], false),
    ] {
        if polygon.is_empty() {
            break;
        }
        let input = std::mem::take(&mut polygon);
        let inside = |point: [f32; 2]| {
            if greater {
                point[axis] >= limit
            } else {
                point[axis] <= limit
            }
        };
        let mut previous = *input.last().unwrap();
        for current in input {
            if inside(previous) != inside(current) {
                let amount = (limit - previous[axis]) / (current[axis] - previous[axis]);
                polygon.push([
                    previous[0] + amount * (current[0] - previous[0]),
                    previous[1] + amount * (current[1] - previous[1]),
                ]);
            }
            if inside(current) {
                polygon.push(current);
            }
            previous = current;
        }
    }
    polygon
}
impl Markup {
    pub fn visible_at(&self, point: [f32; 2]) -> bool {
        let Some(polygon) = &self.clip else {
            return true;
        };
        if polygon.len() < 3 {
            return false;
        }
        let mut side = 0.0f32;
        let mut area = 0.0f32;
        for i in 0..polygon.len() {
            let a = polygon[i];
            let b = polygon[(i + 1) % polygon.len()];
            area += a[0] * b[1] - a[1] * b[0];
            let cross = (b[0] - a[0]) * (point[1] - a[1]) - (b[1] - a[1]) * (point[0] - a[0]);
            if cross.abs() > 1e-6 {
                if side != 0.0 && cross.signum() != side {
                    return false;
                }
                side = cross.signum();
            }
        }
        area.abs() > 1e-8
    }
    pub fn validate(&self) -> Result<(), String> {
        if !(0.05..=5.0).contains(&self.width_percent)
            || self.points.len() < 2
            || self.points.len() > MAX_POINTS
            || self.clip.as_ref().is_some_and(|clip| {
                clip.len() > 4 * MAX_OPERATIONS + 4
                    || clip
                        .iter()
                        .flatten()
                        .any(|v| !v.is_finite() || v.abs() > 65536.0)
            })
            || self
                .points
                .iter()
                .flatten()
                .any(|v| !v.is_finite() || v.abs() > 65536.0)
        {
            return Err("Invalid or oversized annotation.".into());
        }
        Ok(())
    }
}
#[derive(Clone)]
pub struct Replacement(Arc<RgbaImage>);

#[derive(Serialize, Deserialize)]
struct SerializedReplacement {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl Serialize for Replacement {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        SerializedReplacement {
            width: self.0.width(),
            height: self.0.height(),
            rgba: self.0.as_raw().clone(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Replacement {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = SerializedReplacement::deserialize(deserializer)?;
        check_size([raw.width, raw.height]).map_err(serde::de::Error::custom)?;
        let expected = raw.width as usize * raw.height as usize * 4;
        if raw.rgba.len() != expected {
            return Err(serde::de::Error::custom(
                "Replacement RGBA byte length does not match dimensions",
            ));
        }
        let img = RgbaImage::from_raw(raw.width, raw.height, raw.rgba)
            .ok_or_else(|| serde::de::Error::custom("Invalid replacement pixel buffer"))?;
        Ok(Self(Arc::new(img)))
    }
}

impl fmt::Debug for Replacement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Replacement")
            .field(&self.0.dimensions())
            .finish()
    }
}

impl PartialEq for Replacement {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Recipe {
    pub replacement: Option<Replacement>,
    pub geometry: Vec<Geometry>,
    pub adjustments: Adjustments,
    pub strokes: Vec<Markup>,
}
impl Recipe {
    pub fn is_identity(&self) -> bool {
        self.replacement.is_none()
            && self.geometry.is_empty()
            && self.adjustments.is_identity()
            && self.strokes.is_empty()
    }
    pub fn replacement_identity(&self) -> usize {
        self.replacement
            .as_ref()
            .map_or(0, |image| Arc::as_ptr(&image.0) as usize)
    }
    pub fn replacement_arc(&self) -> Option<Arc<RgbaImage>> {
        self.replacement.as_ref().map(|image| image.0.clone())
    }
    pub fn from_replacement(size: [u32; 2], rgba: Vec<u8>) -> Result<Self, String> {
        check_size(size)?;
        let expected = size[0] as usize * size[1] as usize * 4;
        if rgba.len() != expected {
            return Err("Generated pixels do not match their dimensions.".into());
        }
        let pixels =
            RgbaImage::from_raw(size[0], size[1], rgba).ok_or("Invalid generated pixel buffer.")?;
        Ok(Self {
            replacement: Some(Replacement(Arc::new(pixels))),
            ..Self::default()
        })
    }
    pub(crate) fn base_pixels<'a>(&'a self, original: &'a RgbaImage) -> &'a RgbaImage {
        self.replacement.as_ref().map_or(original, |image| &image.0)
    }
    pub fn output_size(&self, source: [u32; 2]) -> Result<[u32; 2], String> {
        check_size(source)?;
        if self.geometry.len() > MAX_OPERATIONS
            || self.strokes.len() > MAX_STROKES
            || self.strokes.iter().map(|s| s.points.len()).sum::<usize>() > MAX_POINTS
        {
            return Err("Edit recipe exceeds its operation/markup safety budget.".into());
        }
        for stroke in &self.strokes {
            stroke.validate()?;
        }
        let mut size = self
            .replacement
            .as_ref()
            .map_or(source, |image| [image.0.width(), image.0.height()]);
        for op in &self.geometry {
            size = op.output_size(size)?;
        }
        Ok(size)
    }
    pub fn apply_geometry(&mut self, op: Geometry, source: [u32; 2]) -> Result<(), String> {
        let input = self.output_size(source)?;
        op.output_size(input)?;
        if self.geometry.len() >= MAX_OPERATIONS {
            return Err(
                "Geometry history limit reached; save a copy before further transforms.".into(),
            );
        }
        let mut changed = self.strokes.clone();
        for stroke in &mut changed {
            let mut clip = stroke
                .clip
                .take()
                .unwrap_or_else(|| vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
            if let Geometry::Crop {
                x,
                y,
                width,
                height,
            } = op
            {
                clip = intersect_crop(
                    clip,
                    [
                        x as f32 / input[0] as f32,
                        y as f32 / input[1] as f32,
                        (x + width) as f32 / input[0] as f32,
                        (y + height) as f32 / input[1] as f32,
                    ],
                );
            }
            for vertex in &mut clip {
                *vertex = op.map_point(*vertex, input)?;
            }
            stroke.clip = Some(clip);
            for point in &mut stroke.points {
                *point = op.map_point(*point, input)?;
            }
        }
        self.geometry.push(op);
        self.strokes = changed;
        Ok(())
    }
    pub fn add_stroke(&mut self, stroke: Markup) -> Result<(), String> {
        stroke.validate()?;
        if self.strokes.len() >= MAX_STROKES
            || self.strokes.iter().map(|s| s.points.len()).sum::<usize>() + stroke.points.len()
                > MAX_POINTS
        {
            return Err("Annotation point budget reached; erase or save a copy first.".into());
        }
        self.strokes.push(stroke);
        Ok(())
    }
}
#[derive(Debug, Clone)]
struct Step {
    label: String,
    recipe: Recipe,
}
#[derive(Debug, Default)]
pub struct History {
    pub current: Recipe,
    saved: Recipe,
    undo: VecDeque<Step>,
    redo: Vec<Step>,
}
impl History {
    pub fn commit(&mut self, next: Recipe, label: impl Into<String>) -> bool {
        if self.current == next {
            return false;
        }
        let replacement_changed = next.replacement != self.current.replacement;
        self.undo.push_back(Step {
            label: label.into(),
            recipe: std::mem::replace(&mut self.current, next),
        });
        if self.undo.len() > MAX_HISTORY {
            self.undo.pop_front();
        }
        self.redo.clear();
        if replacement_changed {
            self.trim_replacement_history();
        }
        true
    }
    fn trim_replacement_history(&mut self) {
        if self.undo.len() <= 1 {
            return;
        }
        let mut distinct = Vec::new();
        if let Some(image) = &self.current.replacement {
            distinct.push(Arc::as_ptr(&image.0));
        }
        if let Some(image) = &self.saved.replacement {
            let ptr = Arc::as_ptr(&image.0);
            if !distinct.contains(&ptr) {
                distinct.push(ptr);
            }
        }
        let mut bytes = 0usize;
        let mut keep_from = self.undo.len() - 1;
        for (rev_idx, step) in self.undo.iter().enumerate().rev() {
            if let Some(image) = &step.recipe.replacement {
                let identity = Arc::as_ptr(&image.0);
                if !distinct.contains(&identity) {
                    let added = image.0.as_raw().len();
                    // Always retain at least the most recent undo step (`rev_idx == self.undo.len() - 1`)
                    // so 1-step Undo is guaranteed even after a 100 MP AI upscale or erase.
                    if rev_idx < self.undo.len() - 1
                        && bytes.saturating_add(added) > MAX_HISTORY_REPLACEMENT_BYTES
                    {
                        keep_from = rev_idx + 1;
                        break;
                    }
                    bytes = bytes.saturating_add(added);
                    distinct.push(identity);
                }
            }
            keep_from = rev_idx;
        }
        if keep_from > 0 {
            self.undo.drain(..keep_from);
        }
    }
    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo.pop_back() else {
            return false;
        };
        self.redo.push(Step {
            label: previous.label,
            recipe: std::mem::replace(&mut self.current, previous.recipe),
        });
        true
    }
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo.push_back(Step {
            label: next.label,
            recipe: std::mem::replace(&mut self.current, next.recipe),
        });
        true
    }
    pub fn dirty(&self) -> bool {
        self.current != self.saved
    }
    pub fn mark_saved(&mut self, rendered: &Recipe) {
        self.saved = rendered.clone();
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn labels(&self) -> Vec<&str> {
        self.undo.iter().rev().map(|s| s.label.as_str()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_pixels_are_undoable_and_later_geometry_uses_their_dimensions() {
        let original = RgbaImage::from_pixel(4, 3, image::Rgba([1, 2, 3, 255]));
        let replacement = RgbaImage::from_fn(3, 2, |x, y| image::Rgba([x as u8, y as u8, 90, 255]));
        let generated = Recipe::from_replacement([3, 2], replacement.clone().into_raw()).unwrap();
        let mut history = History::default();
        assert!(history.commit(generated.clone(), "Generative erase"));
        assert!(history.dirty());
        assert!(history.undo());
        assert!(!history.dirty());
        assert!(history.redo());
        assert_eq!(history.current, generated);
        assert_eq!(
            crate::edit_pixels::render(&original, &history.current, None, || false).unwrap(),
            replacement
        );
        history
            .current
            .apply_geometry(Geometry::Clockwise, [4, 3])
            .unwrap();
        let rotated =
            crate::edit_pixels::render(&original, &history.current, None, || false).unwrap();
        assert_eq!(rotated.dimensions(), (2, 3));
        assert_eq!(rotated.get_pixel(0, 0), replacement.get_pixel(0, 1));
        assert!(Recipe::from_replacement([3, 2], vec![0; 20]).is_err());
    }
    #[test]
    fn geometry_tracks_exact_output_and_rejects_outside_crop() {
        let mut r = Recipe::default();
        r.apply_geometry(Geometry::Clockwise, [100, 60]).unwrap();
        r.apply_geometry(
            Geometry::Crop {
                x: 10,
                y: 20,
                width: 40,
                height: 50,
            },
            [100, 60],
        )
        .unwrap();
        assert_eq!(r.output_size([100, 60]).unwrap(), [40, 50]);
        assert!(
            r.apply_geometry(
                Geometry::Crop {
                    x: 39,
                    y: 0,
                    width: 2,
                    height: 1
                },
                [100, 60]
            )
            .is_err()
        );
        assert!(
            Geometry::Straighten(f32::NAN)
                .output_size([10, 10])
                .is_err()
        );
    }
    #[test]
    fn annotation_follows_rotate_flip_and_crop() {
        let p = Geometry::Clockwise
            .map_point([0.25, 0.5], [100, 60])
            .unwrap();
        assert_eq!(p, [0.5, 0.25]);
        assert_eq!(
            Geometry::FlipHorizontal.map_point(p, [60, 100]).unwrap(),
            [0.5, 0.25]
        );
        let q = Geometry::Crop {
            x: 25,
            y: 0,
            width: 50,
            height: 60,
        }
        .map_point([0.5, 0.5], [100, 60])
        .unwrap();
        assert_eq!(q, [0.5, 0.5]);
    }
    #[test]
    fn undo_redo_save_checkpoint_and_branch_replacement() {
        let mut h = History::default();
        let mut r = Recipe::default();
        r.adjustments.exposure = 1.0;
        h.commit(r.clone(), "Exposure");
        assert!(h.dirty());
        h.mark_saved(&r);
        assert!(!h.dirty());
        h.undo();
        assert!(h.dirty());
        h.redo();
        assert!(!h.dirty());
        h.undo();
        r.adjustments.brightness = 5.0;
        h.commit(r, "Brightness");
        assert!(!h.can_redo());
    }
    #[test]
    fn recipe_history_is_bounded_without_retaining_pixels() {
        let mut h = History::default();
        for i in 0..1000 {
            let mut r = Recipe::default();
            r.adjustments.brightness = (i % 100) as f32;
            h.commit(r, "adjust");
        }
        assert_eq!(h.labels().len(), MAX_HISTORY);
        for _ in 0..MAX_HISTORY {
            assert!(h.undo());
        }
        assert!(!h.undo());
    }
    #[test]
    fn selecting_aspect_preset_immediately_matches_pixel_ratio() {
        let crop = [0.1, 0.1, 0.9, 0.9];
        let size = [960, 640];
        for (preset, ratio) in [
            (1, 1.5),
            (2, 1.0),
            (3, 4.0 / 3.0),
            (4, 1.5),
            (5, 16.0 / 9.0),
        ] {
            let c = fit_crop_aspect(crop, size, preset);
            let width = (c[2] - c[0]) * size[0] as f32;
            let height = (c[3] - c[1]) * size[1] as f32;
            assert!((width / height - ratio).abs() < 0.0001);
            assert!(c[0] >= crop[0] - 0.0001 && c[2] <= crop[2] + 0.0001);
            assert!(c[1] >= crop[1] - 0.0001 && c[3] <= crop[3] + 0.0001);
            assert!((c[0] + c[2] - 1.0).abs() < 0.0001);
            assert!((c[1] + c[3] - 1.0).abs() < 0.0001);
        }
        let square = fit_crop_aspect(crop, size, 2);
        assert_eq!(((square[2] - square[0]) * 960.0).round(), 512.0);
        assert_eq!(((square[3] - square[1]) * 640.0).round(), 512.0);
        assert_eq!(fit_crop_aspect(crop, size, 0), crop);
    }

    #[test]
    fn finite_controls_and_operation_limits() {
        let a = Adjustments {
            exposure: f32::INFINITY,
            contrast: -200.0,
            fade: 150.0,
            grain: -25.0,
            filter_strength: f32::NAN,
            sharpness: 150.0,
            ..Default::default()
        }
        .sanitized();
        assert_eq!(a.exposure, 0.0);
        assert_eq!(a.contrast, -100.0);
        assert_eq!(a.fade, 100.0);
        assert_eq!(a.grain, 0.0);
        assert_eq!(a.filter_strength, 100.0);
        assert_eq!(a.sharpness, 100.0);
        assert!(Recipe::default().is_identity());
        let mut r_filter_zero = Recipe::default();
        r_filter_zero.adjustments.filter = TonalFilter::Noir;
        assert!(!r_filter_zero.is_identity());
        r_filter_zero.adjustments.filter_strength = 0.0;
        assert!(r_filter_zero.is_identity());

        let mut round_trip = Recipe::default();
        round_trip.adjustments.filter = TonalFilter::Warm;
        round_trip.adjustments.filter_strength = 65.0;
        round_trip.adjustments.fade = 35.0;
        round_trip.adjustments.grain = 42.0;
        let json = serde_json::to_string(&round_trip).unwrap();
        let decoded: Recipe = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, round_trip);
        let legacy_decoded: Adjustments = serde_json::from_str("{}").unwrap();
        assert_eq!(legacy_decoded.filter_strength, 100.0);
        assert_eq!(legacy_decoded.fade, 0.0);
        assert_eq!(legacy_decoded.grain, 0.0);
        assert!(check_size([8192, 8192]).is_ok());
        assert!(check_size([10_000, 10_000]).is_ok());
        assert!(check_size([16_385, 1]).is_err());
        assert!(check_size([16_384, 16_384]).is_err());
        let mut r = Recipe::default();
        for _ in 0..MAX_OPERATIONS {
            r.apply_geometry(Geometry::FlipHorizontal, [2, 2]).unwrap();
        }
        assert!(r.apply_geometry(Geometry::FlipHorizontal, [2, 2]).is_err());
    }
}
