//! DPI-aware image layout in UI logical points; a physical image pixel
//! becomes 1 / pixels_per_point logical points at actual-size (100%).
use eframe::egui::{Pos2, Rect, Vec2, vec2};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    Fit,
    Pixels(f32),
}

#[derive(Clone, Copy, Debug)]
pub enum FitMode {
    CapAtActual,
    #[cfg(test)]
    Contain,
    #[cfg(test)]
    Cover,
}

#[derive(Clone, Copy, Debug)]
struct ZoomGlide {
    target: f32,
    pan: Vec2,
    last_frame: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct ViewTransform {
    pub zoom: Zoom,
    pub pan: Vec2,
    // Logical dimensions at 100% on the image where the last gesture occurred.
    // Retain this basis even when a smaller linked candidate clamps the view.
    pan_basis: Option<Vec2>,
    fit_mode: FitMode,
    glide: Option<ZoomGlide>,
}
impl Default for ViewTransform {
    fn default() -> Self {
        Self {
            zoom: Zoom::Fit,
            pan: Vec2::ZERO,
            pan_basis: None,
            fit_mode: FitMode::CapAtActual,
            glide: None,
        }
    }
}
impl ViewTransform {
    pub fn set_fit_mode(&mut self, mode: FitMode) {
        self.fit_mode = mode;
    }
    pub fn copy_position_from(&mut self, source: Self) {
        self.zoom = source.zoom;
        self.pan = source.pan;
        self.pan_basis = source.pan_basis;
        self.glide = source.glide;
    }
    pub fn fit(&mut self) {
        self.zoom = Zoom::Fit;
        self.pan = Vec2::ZERO;
        self.pan_basis = None;
        self.glide = None;
    }
    pub fn actual(&mut self) {
        self.zoom = Zoom::Pixels(1.0);
        self.pan = Vec2::ZERO;
        self.pan_basis = None;
        self.glide = None;
    }
    pub fn display_size(&self, source: [u32; 2], viewport: Rect, pixels_per_point: f32) -> Vec2 {
        if source[0] == 0 || source[1] == 0 {
            return Vec2::ZERO;
        }
        let src = vec2(source[0] as f32, source[1] as f32);
        match self.zoom {
            Zoom::Fit => {
                let ppp = pixels_per_point.max(0.01);
                let width = viewport.width() * ppp / src.x;
                let height = viewport.height() * ppp / src.y;
                let (scale, edge) = if width <= height {
                    (width, src.x)
                } else {
                    (height, src.y)
                };
                let factor = match self.fit_mode {
                    FitMode::CapAtActual => (edge * scale.min(1.)).floor() / edge,
                    #[cfg(test)]
                    FitMode::Contain => (edge * scale).floor() / edge,
                    #[cfg(test)]
                    FitMode::Cover => {
                        let (scale, edge) = if width >= height {
                            (width, src.x)
                        } else {
                            (height, src.y)
                        };
                        (edge * scale).ceil() / edge
                    }
                };
                src * (factor.max(0.001) / ppp)
            }
            Zoom::Pixels(factor) => src * (factor / pixels_per_point.max(0.01)),
        }
    }
    pub fn image_rect(&self, source: [u32; 2], viewport: Rect, ppp: f32) -> Rect {
        let size = self.display_size(source, viewport, ppp);
        let basis = Self::logical_source(source, ppp);
        let clamped = clamp_pan(self.pan * self.pan_ratio(basis), size, viewport.size());
        Rect::from_center_size(viewport.center() + clamped, size)
    }
    fn logical_source(source: [u32; 2], ppp: f32) -> Vec2 {
        vec2(source[0] as f32, source[1] as f32) / ppp.max(0.01)
    }
    fn pan_ratio(&self, basis: Vec2) -> Vec2 {
        self.pan_basis.map_or(Vec2::splat(1.), |old| basis / old)
    }
    fn rebase_pan(&mut self, source: [u32; 2], ppp: f32) {
        let basis = Self::logical_source(source, ppp);
        if basis.x > 0. && basis.y > 0. {
            let ratio = self.pan_ratio(basis);
            self.pan = self.pan * ratio;
            if let Some(glide) = &mut self.glide {
                glide.pan = glide.pan * ratio;
            }
            self.pan_basis = Some(basis);
        }
    }
    pub fn needs_more_pixels(
        &self,
        source: [u32; 2],
        decoded: [u32; 2],
        viewport: Rect,
        ppp: f32,
    ) -> bool {
        let display_pixels = self.display_size(source, viewport, ppp) * ppp;
        display_pixels.x > decoded[0] as f32 + 0.5 || display_pixels.y > decoded[1] as f32 + 0.5
    }
    pub fn pan_by(&mut self, delta: Vec2, source: [u32; 2], viewport: Rect, ppp: f32) {
        self.rebase_pan(source, ppp);
        let size = self.display_size(source, viewport, ppp);
        let visible = clamp_pan(self.pan, size, viewport.size());
        self.pan = clamp_pan(visible + delta, size, viewport.size());
        self.glide = None;
    }
    pub fn keyboard_zoom_factor(
        &self,
        factor: f32,
        source: [u32; 2],
        bounds: Rect,
        ppp: f32,
    ) -> f32 {
        let current = self.glide.map_or_else(
            || self.display_size(source, bounds, ppp).x * ppp / source[0].max(1) as f32,
            |g| g.target,
        );
        if current <= 0. {
            return 1.;
        }
        (factor * current).clamp(0.1, 10.) / current
    }

    pub fn keyboard_pan(
        &mut self,
        delta: Vec2,
        source: [u32; 2],
        bounds: Rect,
        ppp: f32,
        smooth_at: Option<f64>,
    ) {
        let Some(now) = smooth_at else {
            self.pan_by(delta, source, bounds, ppp);
            return;
        };
        self.rebase_pan(source, ppp);
        let mut target = *self;
        if let Some(glide) = self.glide {
            target.zoom = Zoom::Pixels(glide.target);
            target.pan = glide.pan;
        }
        target.pan_by(delta, source, bounds, ppp);
        if target.pan == self.pan && self.glide.is_none() {
            return;
        }
        let scale =
            |v: &Self| v.display_size(source, bounds, ppp).x * ppp / source[0].max(1) as f32;
        self.zoom = Zoom::Pixels(scale(self));
        self.glide = Some(ZoomGlide {
            target: scale(&target),
            pan: target.pan,
            last_frame: now,
        });
    }

    pub fn zoom_input(
        &mut self,
        factor: f32,
        source: [u32; 2],
        viewport: Rect,
        ppp: f32,
        anchor: Pos2,
        smooth_at: Option<f64>,
    ) {
        self.rebase_pan(source, ppp);
        let mut target = *self;
        if let Some(glide) = self.glide {
            target.zoom = Zoom::Pixels(glide.target);
            target.pan = glide.pan;
        }
        target.zoom_by(factor, source, viewport, ppp, anchor);
        let Some(now) = smooth_at else {
            *self = target;
            return;
        };
        let Zoom::Pixels(scale) = target.zoom else {
            return;
        };
        let width = self.display_size(source, viewport, ppp).x;
        if source[0] == 0 || width <= 0. || !factor.is_finite() || factor <= 0. {
            return;
        }
        let current = width * ppp / source[0] as f32;
        if self.glide.is_none() && (current - scale).abs() < 0.0001 && self.pan == target.pan {
            return;
        }
        self.zoom = Zoom::Pixels(current);
        self.glide = Some(ZoomGlide {
            target: scale,
            pan: target.pan,
            last_frame: now,
        });
    }

    pub fn gliding(&self) -> bool {
        self.glide.is_some()
    }

    /// The legacy viewer eases with exponential decay, using a rate of 15/s.
    /// Return true only while another rendered frame is needed.
    pub fn tick_zoom(&mut self, now: f64, smooth: bool) -> bool {
        let Some(mut glide) = self.glide else {
            return false;
        };
        let Zoom::Pixels(scale) = self.zoom else {
            self.glide = None;
            return false;
        };
        let elapsed = (now - glide.last_frame).max(0.);
        glide.last_frame = now;
        let blend = (-(-15. * elapsed.min(0.1)).exp_m1()) as f32;
        let next = scale + (glide.target - scale) * blend;
        let pan = self.pan + (glide.pan - self.pan) * blend;
        if !smooth || ((next - glide.target).abs() <= 0.0001 && (pan - glide.pan).length() <= 0.25)
        {
            self.zoom = Zoom::Pixels(glide.target);
            self.pan = glide.pan;
            self.glide = None;
            return false;
        }
        self.zoom = Zoom::Pixels(next);
        self.pan = pan;
        self.glide = Some(glide);
        true
    }

    fn zoom_by(&mut self, factor: f32, source: [u32; 2], viewport: Rect, ppp: f32, anchor: Pos2) {
        if !factor.is_finite() || factor <= 0.0 || source[0] == 0 || source[1] == 0 {
            return;
        }
        self.glide = None;
        let old = self.image_rect(source, viewport, ppp);
        if old.width() <= 0.0 || old.height() <= 0.0 {
            return;
        }
        let relative = vec2(
            ((anchor.x - old.left()) / old.width()).clamp(0.0, 1.0),
            ((anchor.y - old.top()) / old.height()).clamp(0.0, 1.0),
        );
        let current = old.width() * ppp / source[0] as f32;
        self.zoom = Zoom::Pixels((current * factor).clamp(0.05, 32.0));
        let size = self.display_size(source, viewport, ppp);
        let target_center = anchor + vec2((0.5 - relative.x) * size.x, (0.5 - relative.y) * size.y);
        self.pan = clamp_pan(target_center - viewport.center(), size, viewport.size());
    }
    pub fn label(&self) -> String {
        match self.zoom {
            #[cfg(test)]
            Zoom::Fit if matches!(self.fit_mode, FitMode::Cover) => "FILL".into(),
            Zoom::Fit => "FIT".into(),
            Zoom::Pixels(scale) => format!("{:.0}%", scale * 100.0),
        }
    }
}
/// Smooth wheel events can be fractional or coalesced across mouse devices.
/// Use the actual pixel delta, rather than one fixed zoom step per UI frame.
/// This also avoids multiplying full detents into unstable bursts.
pub fn wheel_zoom_factor(delta_y: f32) -> Option<f32> {
    if !delta_y.is_finite() || delta_y.abs() <= 0.01 {
        return None;
    }
    Some((delta_y * 0.0038).exp().clamp(0.65, 1.55))
}

pub fn clamp_pan(pan: Vec2, image: Vec2, viewport: Vec2) -> Vec2 {
    let max_x = ((image.x - viewport.x) * 0.5).max(0.0);
    let max_y = ((image.y - viewport.y) * 0.5).max(0.0);
    vec2(pan.x.clamp(-max_x, max_x), pan.y.clamp(-max_y, max_y))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zoom_modes_share_the_endpoint_and_glide_retargets_without_losing_steps() {
        let source = [1600, 1200];
        let bounds = stage();
        let anchor = bounds.center() + vec2(40., 25.);
        let mut instant = ViewTransform::default();
        instant.actual();
        let mut smooth = instant;
        for _ in 0..2 {
            instant.zoom_input(1.25, source, bounds, 1., anchor, None);
        }
        smooth.zoom_input(1.25, source, bounds, 1., anchor, Some(1.));
        assert_eq!(smooth.zoom, Zoom::Pixels(1.));
        assert!(smooth.tick_zoom(1.016, true));
        let Zoom::Pixels(first) = smooth.zoom else {
            panic!("zoom should be in progress");
        };
        assert!(first > 1. && first < 1.25);
        smooth.zoom_input(1.25, source, bounds, 1., anchor, Some(1.016));
        assert_eq!(smooth.zoom, Zoom::Pixels(first));
        for frame in 2..80 {
            smooth.tick_zoom(1. + f64::from(frame) * 0.016, true);
        }
        assert!(!smooth.gliding());
        assert_eq!(smooth.zoom, instant.zoom);
        assert!((smooth.pan - instant.pan).length() < 0.01);

        smooth.zoom_input(0.8, source, bounds, 1., anchor, Some(3.));
        assert!(smooth.gliding());
        assert!(!smooth.tick_zoom(3.016, false));
        assert_eq!(smooth.zoom, Zoom::Pixels(1.25));
        smooth.zoom_input(0.8, source, bounds, 1., anchor, Some(4.));
        smooth.fit();
        assert!(!smooth.tick_zoom(4.016, true));
        assert_eq!(smooth.zoom, Zoom::Fit);
    }

    fn stage() -> Rect {
        Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))
    }

    #[test]
    fn a_smaller_linked_image_clamps_at_its_edge_and_can_pan_back_immediately() {
        let mut reference = ViewTransform::default();
        reference.actual();
        reference.pan_by(vec2(2400., 0.), [6000, 4000], stage(), 1.);
        let mut candidate = ViewTransform::default();
        candidate.copy_position_from(reference);
        let small = [1000, 800];
        let offset =
            |view: ViewTransform| view.image_rect(small, stage(), 1.).center() - stage().center();
        assert_eq!(offset(candidate), vec2(100., 0.));
        let large = reference.image_rect([6000, 4000], stage(), 1.);
        assert_eq!(candidate.image_rect([6000, 4000], stage(), 1.), large);
        candidate.pan_by(vec2(-10., 0.), small, stage(), 1.);
        assert_eq!(offset(candidate), vec2(90., 0.));
        assert_eq!(reference.image_rect([6000, 4000], stage(), 1.), large);
    }

    #[test]
    fn video_fit_fills_the_viewport_without_changing_linked_still_fit_or_actual_size() {
        let mut still = ViewTransform::default();
        let mut video = ViewTransform::default();
        video.set_fit_mode(FitMode::Contain);
        assert_eq!(
            video.display_size([640, 360], stage(), 1.),
            vec2(800., 450.)
        );
        still.copy_position_from(video);
        assert_eq!(
            still.display_size([640, 360], stage(), 1.),
            vec2(640., 360.)
        );
        video.actual();
        assert_eq!(
            video.display_size([640, 360], stage(), 1.),
            vec2(640., 360.)
        );
    }
    #[test]
    fn video_cover_centers_the_crop_and_fills_the_stage_at_fractional_dpi() {
        let mut view = ViewTransform::default();
        view.set_fit_mode(FitMode::Cover);
        assert_eq!(view.label(), "FILL");
        for source in [[640, 360], [360, 640]] {
            let viewport = Rect::from_min_size(Pos2::new(11., 19.), vec2(801.3, 599.4));
            let rect = view.image_rect(source, viewport, 1.25);
            assert!(rect.contains_rect(viewport));
            assert!((rect.center() - viewport.center()).length() < 0.001);
            assert!((rect.aspect_ratio() - source[0] as f32 / source[1] as f32).abs() < 0.001);
        }
    }
    #[test]
    fn fit_scales_to_image_and_updates_with_resize() {
        let v = ViewTransform::default();
        assert_eq!(
            v.display_size([1600, 900], stage(), 1.0),
            vec2(800.0, 450.0)
        );
        let small = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
        assert_eq!(v.display_size([1600, 900], small, 1.0), vec2(400.0, 225.0));
    }
    #[test]
    fn actual_is_physical_pixel_accurate_at_125_percent() {
        let mut v = ViewTransform::default();
        v.actual();
        assert_eq!(
            v.display_size([1600, 900], stage(), 1.25),
            vec2(1280.0, 720.0)
        );
    }
    #[test]
    fn fit_caps_small_sources_at_actual_physical_size_at_all_display_scales() {
        for ppp in [1., 1.25, 1.5, 2.] {
            assert_eq!(
                ViewTransform::default().display_size([600, 360], stage(), ppp),
                vec2(600. / ppp, 360. / ppp)
            );
        }
        let bounds = Rect::from_min_size(Pos2::ZERO, vec2(301.3, 800.));
        let size = ViewTransform::default().display_size([600, 360], bounds, 1.25);
        assert!((size.x * 1.25 - 376.).abs() < 0.001);
        assert!(size.x <= bounds.width());
    }
    #[test]
    fn large_preview_only_refines_when_physical_view_needs_source_pixels() {
        let mut view = ViewTransform::default();
        let source = [6000, 4000];
        let decoded = [4096, 2731];
        assert!(!view.needs_more_pixels(source, decoded, stage(), 1.25));
        view.actual();
        assert!(view.needs_more_pixels(source, decoded, stage(), 1.25));
        view.fit();
        let wide = Rect::from_min_size(Pos2::ZERO, vec2(3000., 2000.));
        assert!(view.needs_more_pixels(source, decoded, wide, 2.));
    }
    #[test]
    fn zoom_keeps_pointer_anchor_and_bounds_pan() {
        let mut v = ViewTransform::default();
        let anchor = Pos2::new(600.0, 200.0);
        let old = v.image_rect([1600, 1200], stage(), 1.0);
        let before = (anchor - old.min).x / old.width();
        v.zoom_by(2.0, [1600, 1200], stage(), 1.0, anchor);
        let new_rect = v.image_rect([1600, 1200], stage(), 1.0);
        let after = (anchor - new_rect.min).x / new_rect.width();
        assert!((before - after).abs() < 1e-5);
        v.pan_by(vec2(9999.0, 9999.0), [1600, 1200], stage(), 1.0);
        assert_eq!(v.pan.x, 400.0);
        assert_eq!(v.pan.y, 300.0);
    }
    #[test]
    fn wheel_zoom_preserves_motion_magnitude_and_reversibility() {
        assert_eq!(wheel_zoom_factor(0.0), None);
        assert_eq!(wheel_zoom_factor(f32::NAN), None);
        let small = wheel_zoom_factor(16.0).unwrap();
        let large = wheel_zoom_factor(64.0).unwrap();
        assert!(small > 1.0);
        assert!(large > small);
        let reverse = wheel_zoom_factor(-16.0).unwrap();
        assert!((small * reverse - 1.0).abs() < 0.001);
        assert_eq!(wheel_zoom_factor(9999.0), Some(1.55));
    }

    #[test]
    fn fitting_image_never_pans_off_center() {
        assert_eq!(
            clamp_pan(vec2(100.0, -100.0), vec2(320.0, 240.0), stage().size()),
            Vec2::ZERO
        );
    }
}
