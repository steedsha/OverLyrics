use gpui::*;
use super::*;
use super::theme::segmented_accent_hex;

/// A tactile, quiet surface: hover lifts the rim, press compresses the fill.
pub fn control_surface(window: &mut Window, r: crate::geometry::Box4, f: crate::interaction::Feedback, selected: bool) {
    control_surface_shape(window, r, f, selected, 1.0, None);
}
pub fn control_surface_alpha(window: &mut Window, r: crate::geometry::Box4, f: crate::interaction::Feedback, selected: bool, opacity: f32) {
    control_surface_shape(window, r, f, selected, opacity, Some(10.0));
}
pub fn control_surface_alpha_radius(
    window: &mut Window,
    r: crate::geometry::Box4,
    f: crate::interaction::Feedback,
    selected: bool,
    opacity: f32,
    radius: f32,
) {
    control_surface_shape(window, r, f, selected, opacity, Some(radius));
}
fn control_surface_shape(
    window: &mut Window,
    r: crate::geometry::Box4,
    f: crate::interaction::Feedback,
    selected: bool,
    opacity: f32,
    fixed_radius: Option<f32>,
) {
    let factor=(64.0/r.w.max(64.0)).min(1.0);
    let press=f.press.max(0.0);
    let w=r.w*(1.0+f.squeeze[0]*factor);let h=r.h*(1.0+f.squeeze[1]*factor);
    let x=r.x+(r.w-w)*0.5+f.pull[0]*factor;let y=r.y+(r.h-h)*0.5+f.pull[1]*factor;
    let radius = fixed_radius.map(|r| r.min(w.min(h) * 0.5)).unwrap_or_else(|| w.min(h) * 0.5);
    if is_light_theme() {
        // Airy, borderless light neutral-grey highlight for macOS-style light menus & controls.
        let base = if selected { 0.042 } else { 0.0 };
        let fill_a = (base + f.hover * 0.048 + press * 0.032) * opacity;
        if fill_a <= 0.001 {
            return;
        }
        let neutral = Hsla::from(rgb(0x14_18_1F));
        fill_round(window, x, y, w, h, radius, neutral.opacity(fill_a.min(0.14)));
        return;
    }
    let base = if selected { 0.12 } else { 0.0 };
    let alpha = (base + f.hover * 0.085 + press * 0.04 + f.flash * 0.07) * opacity;
    let gleam = (f.hover * 0.06 + press * 0.03 + f.flash * 0.06) * opacity;
    let rim = ((if selected { 0.14 } else { 0.0 }) + f.hover * 0.13 + press * 0.08 + f.flash * 0.10) * opacity;
    if alpha <= 0.001 && rim <= 0.001 {
        return;
    }
    let white = Hsla::from(rgb(0xFF_FF_FF));
    window.paint_quad(quad(
        bounds(point(px(x), px(y)), size(px(w), px(h))),
        Corners::all(px(radius)),
        linear_gradient(
            180.0,
            linear_color_stop(white.opacity((alpha + gleam).min(1.0)), 0.0),
            linear_color_stop(white.opacity((alpha * 0.72).min(1.0)), 1.0),
        ),
        Edges::all(px(0.8)),
        white.opacity(rim.min(1.0)),
        BorderStyle::Solid,
    ));
}

/// Shared sliding, free-dragging, and jelly-deforming selection capsule for `.lg-segmented` controls.
pub struct SegmentedLens {
    x: crate::spring::Spring,
    tail_x: crate::spring::Spring,
    width: crate::spring::Spring,
    swell: crate::spring::Spring,
    jelly: crate::spring::Spring,
    drag_x: Option<f32>,
    drag_start_x: Option<f32>,
    drag_moved: bool,
    prev_drag_target: Option<f32>,
    last_vx: f32,
    drag_vx: f32,
    initialized: bool,
}

impl Default for SegmentedLens {
    fn default() -> Self {
        let mut x = crate::spring::Spring::new(0.0);
        let mut tail_x = crate::spring::Spring::new(0.0);
        let mut width = crate::spring::Spring::new(56.0);
        let mut swell = crate::spring::Spring::new(0.0);
        let mut jelly = crate::spring::Spring::new(0.0);
        x.update_params(crate::spring::SpringParams::new(88.0, 16.5));
        tail_x.update_params(crate::spring::SpringParams::new(54.0, 13.8));
        width.update_params(crate::spring::SpringParams::new(105.0, 17.5));
        swell.update_params(crate::spring::SpringParams::new(34.0, 11.8));
        jelly.update_params(crate::spring::SpringParams::new(120.0, 17.2));
        Self {
            x,
            tail_x,
            width,
            swell,
            jelly,
            drag_x: None,
            drag_start_x: None,
            drag_moved: false,
            prev_drag_target: None,
            last_vx: 0.0,
            drag_vx: 0.0,
            initialized: false,
        }
    }
}

impl SegmentedLens {
    pub fn update_drag(&mut self, cursor_x: f32, track_x: f32, track_w: f32, count: usize, pad: f32) {
        let cell_w = track_w / count.max(1) as f32;
        let slot_w = (cell_w - 2.0 * pad).max(16.0);
        let min_x = pad;
        let max_x = (track_w - slot_w - pad).max(min_x);
        let raw = cursor_x - track_x - slot_w * 0.5;
        let clamped = if raw < min_x {
            min_x - (min_x - raw).min(18.0) * 0.20
        } else if raw > max_x {
            max_x + (raw - max_x).min(18.0) * 0.20
        } else {
            raw
        };
        if let Some(start) = self.drag_start_x {
            if (cursor_x - start).abs() > 8.0 {
                self.drag_moved = true;
            }
        } else {
            self.drag_start_x = Some(cursor_x);
            self.drag_moved = false;
        }
        self.drag_x = Some(clamped);
    }

    pub fn end_drag(&mut self) {
        self.drag_x = None;
        self.drag_start_x = None;
        self.drag_moved = false;
        self.prev_drag_target = None;
        self.drag_vx = 0.0;
    }

    pub fn is_dragging(&self) -> bool {
        self.drag_x.is_some()
    }

    pub fn slot_at(&self, track_x: f32, track_w: f32, count: usize, cursor_x: f32) -> usize {
        if count <= 1 {
            return 0;
        }
        let cell_w = (track_w / count as f32).max(1.0);
        let idx = ((cursor_x - track_x) / cell_w).floor() as isize;
        idx.clamp(0, count as isize - 1) as usize
    }

    /// Chooses the target slot on pointer release, factoring in flick velocity
    /// so throwing the capsule smoothly commits to the thrown-to segment.
    pub fn slot_at_release(&self, track_x: f32, track_w: f32, count: usize, cursor_x: f32) -> usize {
        if count <= 1 {
            return 0;
        }
        let cell_w = (track_w / count as f32).max(1.0);
        let fling_shift = if self.drag_moved && self.drag_vx.abs() > 160.0 {
            (self.drag_vx * 0.095).clamp(-cell_w * 0.92, cell_w * 0.92)
        } else {
            0.0
        };
        self.slot_at(track_x, track_w, count, cursor_x + fling_shift)
    }

    pub fn step(&mut self, slot_x: f32, slot_w: f32, held: bool, dt_ms: f64) {
        let target_x = self.drag_x.unwrap_or(slot_x);
        let desired_x_params = if self.drag_x.is_some() {
            crate::spring::SpringParams::new(2200.0, 82.0)
        } else {
            crate::spring::SpringParams::new(88.0, 16.5)
        };
        let desired_tail_params = if self.drag_x.is_some() {
            crate::spring::SpringParams::new(150.0, 18.0)
        } else {
            crate::spring::SpringParams::new(54.0, 13.8)
        };
        let desired_swell_params = if held || self.drag_x.is_some() {
            crate::spring::SpringParams::new(190.0, 21.0)
        } else {
            crate::spring::SpringParams::new(34.0, 11.8)
        };
        if !self.initialized {
            self.x.update_params(desired_x_params);
            self.tail_x.update_params(desired_tail_params);
            self.swell.update_params(desired_swell_params);
            self.x.set_position(target_x as f64);
            self.tail_x.set_position(target_x as f64);
            self.width.set_position(slot_w as f64);
            self.initialized = true;
        } else {
            if self.x.params() != desired_x_params {
                self.x.update_params(desired_x_params);
            }
            if self.tail_x.params() != desired_tail_params {
                self.tail_x.update_params(desired_tail_params);
            }
            if self.swell.params() != desired_swell_params {
                self.swell.update_params(desired_swell_params);
            }
            self.x.set_target_position(target_x as f64);
            self.tail_x.set_target_position(target_x as f64);
            self.width.set_target_position(slot_w as f64);
        }
        let travel_swell = if !held && self.drag_x.is_none() {
            let rem = (self.x.target() - self.x.position()).abs() as f32;
            (rem / 28.0).clamp(0.0, 0.48) as f64
        } else {
            0.0
        };
        self.swell.set_target_position(if held || self.drag_x.is_some() {
            1.0
        } else {
            travel_swell
        });
        let dt_s = (dt_ms.clamp(0.0, 100.0)) / 1000.0;
        let prev_x = self.x.position() as f32;
        self.x.update(dt_s);
        self.tail_x.update(dt_s);
        self.width.update(dt_s);
        self.swell.update(dt_s);
        let vx = if dt_s > 0.0001 {
            (self.x.position() as f32 - prev_x) / dt_s as f32
        } else {
            0.0
        };
        self.last_vx = vx;
        if let Some(dx) = self.drag_x {
            if let Some(prev) = self.prev_drag_target
                && dt_s > 0.0001
            {
                let pointer_vx = (dx - prev) / dt_s as f32;
                self.drag_vx = self.drag_vx * 0.42 + pointer_vx * 0.58;
            }
            self.prev_drag_target = Some(dx);
        } else {
            self.prev_drag_target = None;
            self.drag_vx *= 0.85;
        }
        let stretch_target = (((vx.abs() / 440.0).min(1.0)).powf(1.35) * 0.24) as f64;
        self.jelly.set_target_position(stretch_target);
        self.jelly.update(dt_s);
    }

    /// Expands the groove well noticeably along both axes while dragging the liquid slider.
    pub fn well_rect_axis(&self, base: crate::geometry::Box4, vertical: bool) -> crate::geometry::Box4 {
        let s = (self.swell.position() as f32).clamp(-0.08, 1.25);
        let (dw, dh) = if vertical {
            ((6.0 * s).max(base.w * 0.11 * s), (10.0 * s).max(base.h * 0.028 * s))
        } else {
            ((10.0 * s).max(base.w * 0.028 * s), (6.0 * s).max(base.h * 0.11 * s))
        };
        crate::geometry::Box4::new(
            base.x - dw * 0.5,
            base.y - dh * 0.5,
            base.w + dw,
            base.h + dh,
        )
    }

    pub fn well_rect(&self, base: crate::geometry::Box4) -> crate::geometry::Box4 {
        self.well_rect_axis(base, false)
    }

    pub fn rect(
        &self,
        track_x: f32,
        track_y: f32,
        track_h: f32,
        f: crate::interaction::Feedback,
    ) -> crate::geometry::Box4 {
        let swell = (self.swell.position() as f32).clamp(-0.10, 1.30);
        let jelly = (self.jelly.position() as f32).clamp(-0.22, 0.30);
        let base_w = (self.width.position() as f32).max(16.0);
        let head = self.x.position() as f32;
        let tail = self.tail_x.position() as f32;
        let tail_delta = tail - head;
        let tail_left = (tail_delta * 0.55).min(0.0).max(-base_w * 0.42);
        let tail_right = (tail_delta * 0.55).max(0.0).min(base_w * 0.42);
        let base_x = track_x + head + tail_left;
        let tailed_w = base_w + (tail_right - tail_left);
        let tail_thin = ((tail_delta.abs() / base_w.max(1.0)) * 0.14).min(0.12);
        let sx = (1.0 + 0.22 * swell) * (1.0 + jelly * 0.55) * (1.0 + f.squeeze[0] * 0.30);
        let squash = (0.16 * jelly + 0.24 * tail_thin).min(0.24 * swell.max(0.0));
        let sy = (1.0 + 0.42 * swell) * (1.0 - squash) * (1.0 + f.squeeze[1] * 0.30);
        let w = tailed_w * sx;
        let h = track_h * sy;
        let x = base_x + (tailed_w - w) * 0.5 + f.pull[0] * 0.35;
        let y = track_y + (track_h - h) * 0.5 + f.pull[1] * 0.25;
        crate::geometry::Box4::new(x, y, w, h)
    }

    /// Clamps a horizontal swollen lens box so its center still reaches both outer slots
    /// smoothly while keeping its expanded edges bounded within `[left_limit, right_limit]`.
    pub fn clamp_horizontal_lens(
        raw_rect: crate::geometry::Box4,
        track: crate::geometry::Box4,
        slot_w: f32,
        left_limit: f32,
        right_limit: f32,
        max_h: f32,
    ) -> crate::geometry::Box4 {
        let span_limit = (right_limit - left_limit).max(16.0);
        let w = raw_rect.w.min(track.w + 16.0).min(span_limit);
        let h = raw_rect.h.min(max_h);
        // Allow symmetric overhang proportional to swell growth plus subtle rubber travel so
        // the lens center reaches the first and last segment centers without being pinched.
        let overhang = ((w - slot_w).max(0.0) * 0.5 + 4.0).min(14.0);
        let min_x = (track.x - overhang).max(left_limit);
        let max_right = (track.right() + overhang).min(right_limit);
        let max_x = (max_right - w).max(min_x);
        let centered_x = raw_rect.x + (raw_rect.w - w) * 0.5;
        crate::geometry::Box4::new(
            centered_x.clamp(min_x, max_x),
            track.centre().1 - h * 0.5,
            w,
            h,
        )
    }

    /// Computes a vertical sliding/jelly selection box for vertical segmented rails.
    pub fn v_rect(
        &self,
        list_x: f32,
        list_y: f32,
        list_w: f32,
        f: crate::interaction::Feedback,
    ) -> crate::geometry::Box4 {
        let swell = (self.swell.position() as f32).clamp(-0.10, 1.30);
        let jelly = (self.jelly.position() as f32).clamp(-0.22, 0.30);
        let base_h = (self.width.position() as f32).max(16.0);
        let head = self.x.position() as f32;
        let tail = self.tail_x.position() as f32;
        let tail_delta = tail - head;
        let tail_top = (tail_delta * 0.55).min(0.0).max(-base_h * 0.42);
        let tail_bot = (tail_delta * 0.55).max(0.0).min(base_h * 0.42);
        let base_y = list_y + head + tail_top;
        let tailed_h = base_h + (tail_bot - tail_top);
        let tail_thin = ((tail_delta.abs() / base_h.max(1.0)) * 0.12).min(0.10);
        let sy = (1.0 + 0.40 * swell) * (1.0 + jelly * 0.6) * (1.0 + f.squeeze[1] * 0.35);
        let sx = (1.0 + 0.10 * swell) * (1.0 - 0.30 * jelly - tail_thin) * (1.0 + f.squeeze[0] * 0.35);
        let w = list_w * sx;
        let h = tailed_h * sy;
        let x = list_x + (list_w - w) * 0.5 + f.pull[0] * 0.25;
        let y = base_y + (tailed_h - h) * 0.5 + f.pull[1] * 0.35;
        crate::geometry::Box4::new(x, y, w, h)
    }

    pub fn swell(&self) -> f32 {
        self.swell.position() as f32
    }

    pub fn settled_near_target(&self) -> bool {
        self.initialized
            && self.drag_x.is_none()
            && (self.x.position() - self.x.target()).abs() < 0.8
            && self.last_vx.abs() < 12.0
            && self.swell.position().abs() < 0.12
    }

    pub fn pending(&self) -> bool {
        self.initialized
            && (self.drag_x.is_some()
                || !self.x.arrived()
                || !self.tail_x.arrived()
                || !self.width.arrived()
                || !self.swell.arrived()
                || !self.jelly.arrived())
    }

    pub fn reset(&mut self) {
        self.drag_x = None;
        self.prev_drag_target = None;
        self.last_vx = 0.0;
        self.drag_vx = 0.0;
        self.initialized = false;
    }
}

/// Paints the translucent rounded glass bed behind a segmented selector.
pub fn paint_segmented_well(window: &mut Window, r: crate::geometry::Box4, radius: f32, opacity: f32) {
    let radius = radius.min(r.w.min(r.h) * 0.5);
    if is_clear_glass() {
        elevation(window, r, radius, 0.10 * opacity);
        let top = Hsla::from(rgb(0xFF_FF_FF)).opacity(0.09 * opacity);
        let bot = Hsla::from(rgb(0xFF_FF_FF)).opacity(0.04 * opacity);
        let rim = Hsla::from(rgb(0xFF_FF_FF)).opacity(0.18 * opacity);
        window.paint_quad(quad(
            bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
            Corners::all(px(radius)),
            linear_gradient(
                180.0,
                linear_color_stop(top, 0.0),
                linear_color_stop(bot, 1.0),
            ),
            Edges::all(px(0.95)),
            rim,
            BorderStyle::Solid,
        ));
        return;
    }
    if is_light_theme() {
        elevation(window, r, radius, 0.11 * opacity);
        let top = Hsla::from(rgb(0xFF_FF_FF)).opacity(0.44 * opacity);
        let bot = Hsla::from(rgb(0xF6_F8_FC)).opacity(0.32 * opacity);
        let rim = Hsla::from(rgb(0xFF_FF_FF)).opacity(0.68 * opacity);
        window.paint_quad(quad(
            bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
            Corners::all(px(radius)),
            linear_gradient(
                180.0,
                linear_color_stop(top, 0.0),
                linear_color_stop(bot, 1.0),
            ),
            Edges::all(px(0.95)),
            rim,
            BorderStyle::Solid,
        ));
        return;
    }
    // Apple Dark Mode recessed neutral track: subtly darker than the surrounding graphite card
    // instead of an opaque blue-black cutout.
    let top = Hsla::from(rgb(0x00_00_00)).opacity(0.30 * opacity);
    let bot = Hsla::from(rgb(0x00_00_00)).opacity(0.22 * opacity);
    let rim = Hsla::from(rgb(0xFF_FF_FF)).opacity(0.09 * opacity);
    window.paint_quad(quad(
        bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
        Corners::all(px(radius)),
        linear_gradient(
            180.0,
            linear_color_stop(top, 0.0),
            linear_color_stop(bot, 1.0),
        ),
        Edges::all(px(0.85)),
        rim,
        BorderStyle::Solid,
    ));
}

/// Paints the quiet, borderless neutral selection pill shown when a segmented selector is at rest
/// (matches the clean iOS 26 tab bar aesthetic in both light and dark modes).
pub fn paint_segmented_rest_pill(
    window: &mut Window,
    r: crate::geometry::Box4,
    radius: f32,
    _accent_hex: u32,
    rest_alpha: f32,
    opacity: f32,
) {
    let a = (rest_alpha * opacity).clamp(0.0, 1.0);
    if a <= 0.01 {
        return;
    }
    let r_pill = radius.min(r.w.min(r.h) * 0.5);
    if is_clear_glass() {
        window.paint_subpixel_quad(quad(
            bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
            Corners::all(px(r_pill)),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.14 * a),
            Edges::all(px(0.8)),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.24 * a),
            BorderStyle::Solid,
        ));
        return;
    }
    if is_light_theme() {
        let col = Hsla::from(rgb(0x14_18_1F)).opacity(0.065 * a);
        fill_round_subpixel(window, r.x, r.y, r.w, r.h, r_pill, col);
        return;
    }
    // Apple Dark Mode elevated neutral graphite selection cap with crisp subtle hairline.
    let top = Hsla::from(rgb(0xFF_FF_FF)).opacity(0.18 * a);
    let bot = Hsla::from(rgb(0xFF_FF_FF)).opacity(0.12 * a);
    let rim = Hsla::from(rgb(0xFF_FF_FF)).opacity(0.13 * a);
    window.paint_subpixel_quad(quad(
        bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
        Corners::all(px(r_pill)),
        linear_gradient(
            180.0,
            linear_color_stop(top, 0.0),
            linear_color_stop(bot, 1.0),
        ),
        Edges::all(px(0.8)),
        rim,
        BorderStyle::Solid,
    ));
}

/// Paints the liquid glass shell of the `.lg-selection-lens` droplet while sliding/dragging.
/// When `has_gpu_refraction` is false (e.g. DWM non-DDA popovers), renders a self-contained
/// luminous liquid-glass rim & meniscus so the droplet stays crisp instead of a faint grey smudge.
pub fn paint_segmented_lens_styled(
    window: &mut Window,
    r: crate::geometry::Box4,
    _radius: f32,
    swell: f32,
    f: crate::interaction::Feedback,
    opacity: f32,
    has_gpu_refraction: bool,
) {
    let swell = swell.clamp(0.0, 1.25);
    if swell <= 0.001 {
        return;
    }
    let (_, strength) = segmented_crossfade(swell);
    let vis = (swell * strength * opacity).clamp(0.0, 1.0);
    if vis <= 0.005 {
        return;
    }
    let r_pill = r.h * 0.5;
    let light = is_light_theme();
    if has_gpu_refraction {
        let elev = if light { 0.34 } else { 0.24 };
        elevation(window, r, r_pill, elev * vis);
        let top_alpha = (0.03 * swell + 0.018 * f.hover) * strength * opacity;
        let bot_alpha = (0.008 * swell + 0.006 * f.hover) * strength * opacity;
        window.paint_subpixel_quad(quad(
            bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
            Corners::all(px(r_pill)),
            linear_gradient(
                150.0 + f.focus[0] * 35.0,
                linear_color_stop(text(top_alpha.min(1.0)), 0.0),
                linear_color_stop(text(bot_alpha.min(1.0)), 1.0),
            ),
            Edges::default(),
            gpui::transparent_black(),
            BorderStyle::Solid,
        ));
        return;
    }
    // Tight shadow inside compact sidecar capsules so the blur never bleeds outside the pill rim.
    window.paint_drop_shadows(
        bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
        Corners::all(px(r_pill)),
        &[BoxShadow::new(
            px(0.0),
            px(1.5),
            Hsla::from(rgb(0x00_00_00)).opacity((if light { 0.10 } else { 0.18 }) * vis),
        )
        .blur_radius(px(5.0))],
    );
    // High-clarity 2D Liquid Glass droplet fallback when no GPU refraction pass sits beneath it.
    let (top_fill, bot_fill, rim, sheen) = if light {
        (
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.64 * vis),
            Hsla::from(rgb(0xF0_F5_FC)).opacity(0.28 * vis),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.88 * vis),
            0.52 * vis,
        )
    } else {
        (
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.22 * vis),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.07 * vis),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.42 * vis),
            0.26 * vis,
        )
    };
    window.paint_subpixel_quad(quad(
        bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
        Corners::all(px(r_pill)),
        linear_gradient(
            155.0 + f.focus[0] * 28.0,
            linear_color_stop(top_fill, 0.0),
            linear_color_stop(bot_fill, 1.0),
        ),
        Edges::all(px(1.0)),
        rim,
        BorderStyle::Solid,
    ));
    if r.w > 8.0 && r.h > 8.0 {
        window.paint_subpixel_quad(quad(
            bounds(
                point(px(r.x + 1.0), px(r.y + 1.0)),
                size(px((r.w - 2.0).max(0.0)), px((r.h - 2.0).max(0.0))),
            ),
            Corners::all(px((r_pill - 1.0).max(0.0))),
            linear_gradient(
                170.0 + f.focus[0] * 24.0,
                linear_color_stop(Hsla::from(rgb(0xFF_FF_FF)).opacity(sheen), 0.0),
                linear_color_stop(Hsla::from(rgb(0xFF_FF_FF)).opacity(0.0), 0.48),
            ),
            Edges::default(),
            gpui::transparent_black(),
            BorderStyle::Solid,
        ));
    }
}

/// Paints the subtle specular shell of the `.lg-selection-lens` droplet only while sliding/dragging.
pub fn paint_segmented_lens(
    window: &mut Window,
    r: crate::geometry::Box4,
    radius: f32,
    swell: f32,
    f: crate::interaction::Feedback,
    opacity: f32,
) {
    paint_segmented_lens_styled(window, r, radius, swell, f, opacity, true);
}

/// Paints an integrated `.lg-stepper` capsule well and its left/right `-` / `+` buttons.
#[allow(clippy::too_many_arguments)]
pub fn paint_stepper(
    window: &mut Window,
    minus_rect: crate::geometry::Box4,
    plus_rect: crate::geometry::Box4,
    minus_feedback: crate::interaction::Feedback,
    plus_feedback: crate::interaction::Feedback,
    label: &str,
    enabled: bool,
    opacity: f32,
) {
    let well = crate::geometry::Box4::new(
        minus_rect.x - 2.0,
        minus_rect.y - 1.0,
        (plus_rect.right() - minus_rect.x) + 4.0,
        minus_rect.h + 2.0,
    );
    let r = well.h * 0.5;
    let light = is_light_theme();
    let clear = is_clear_glass();
    let step_bg = if clear {
        Hsla::from(rgb(0xFF_FF_FF)).opacity(0.08 * opacity)
    } else if light {
        Hsla::from(rgb(0x14_18_1F)).opacity(0.058 * opacity)
    } else {
        Hsla::from(rgb(0x00_00_00)).opacity(0.28 * opacity)
    };
    fill_round(window, well.x, well.y, well.w, well.h, r, step_bg);
    stroke_round(
        window,
        well.x,
        well.y,
        well.w,
        well.h,
        r,
        0.85,
        if clear {
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.28 * opacity)
        } else {
            text((if light { 0.09 } else { 0.11 }) * opacity)
        },
    );
    for (b, f, sym) in [(minus_rect, minus_feedback, "−"), (plus_rect, plus_feedback, "+")] {
        let press = f.press.max(0.0);
        let scale = 1.0 - 0.06 * press + 0.02 * f.hover;
        let bw = b.w * scale;
        let bh = b.h * scale;
        let bx = b.x + (b.w - bw) * 0.5 + f.pull[0] * 0.25;
        let by = b.y + (b.h - bh) * 0.5 + f.pull[1] * 0.25;
        if clear {
            let top = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.10 + 0.10 * f.hover - 0.03 * press).clamp(0.0, 1.0) * opacity);
            let bot = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.04 + 0.06 * f.hover - 0.02 * press).clamp(0.0, 1.0) * opacity);
            let rim = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.18 + 0.16 * f.hover) * opacity);
            window.paint_quad(quad(
                bounds(point(px(bx), px(by)), size(px(bw), px(bh))),
                Corners::all(px(bh * 0.5)),
                linear_gradient(180.0, linear_color_stop(top, 0.0), linear_color_stop(bot, 1.0)),
                Edges::all(px(0.85)),
                rim,
                BorderStyle::Solid,
            ));
        } else if light {
            let btn_box = crate::geometry::Box4::new(bx, by, bw, bh);
            if f.hover > 0.02 {
                elevation(window, btn_box, bh * 0.5, 0.18 * f.hover * opacity);
            }
            let top = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.76 + 0.18 * f.hover - 0.08 * press).clamp(0.0, 1.0) * opacity);
            let bot = Hsla::from(rgb(0xF1_F4_F9)).opacity((0.68 + 0.16 * f.hover - 0.06 * press).clamp(0.0, 1.0) * opacity);
            let rim = Hsla::from(rgb(0x14_18_1F)).opacity((0.09 + 0.04 * f.hover + 0.04 * press) * opacity);
            window.paint_quad(quad(
                bounds(point(px(bx), px(by)), size(px(bw), px(bh))),
                Corners::all(px(bh * 0.5)),
                linear_gradient(180.0, linear_color_stop(top, 0.0), linear_color_stop(bot, 1.0)),
                Edges::all(px(0.75)),
                rim,
                BorderStyle::Solid,
            ));
        } else {
            let fill_a = (0.06 + 0.12 * f.hover + 0.08 * press + 0.14 * f.flash) * opacity;
            fill_round(window, bx, by, bw, bh, bh * 0.5, text(fill_a));
            if f.hover > 0.01 || press > 0.01 {
                stroke_round(window, bx, by, bw, bh, bh * 0.5, 0.75, text((0.22 * f.hover + 0.28 * press) * opacity));
            }
        }
        paint_text_box_centred(
            window,
            sym,
            b,
            15.0,
            500.0,
            text(if enabled { 0.92 } else { 0.28 } * opacity),
        );
    }
    let mid_x = minus_rect.right() + 2.0;
    let mid_w = (plus_rect.x - mid_x - 2.0).max(20.0);
    paint_text_box_centred(
        window,
        label,
        crate::geometry::Box4::new(mid_x, minus_rect.y, mid_w, minus_rect.h),
        10.5,
        550.0,
        text(if enabled { 0.90 } else { 0.48 } * opacity),
    );
}

/// Paints a tactile liquid glass choice pill (`Control::Choice`) with specular rim and animated chevron.
pub fn paint_choice_pill(
    window: &mut Window,
    r: crate::geometry::Box4,
    label: &str,
    f: crate::interaction::Feedback,
    opacity: f32,
) {
    paint_choice_pill_state(window, r, label, false, ACCENT_HEX, f, opacity);
}

/// Arrow direction for `paint_choice_pill_with_arrow`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceArrow {
    Down,
    Up,
    Right,
    Left,
}

/// Paints a tactile liquid glass choice pill (`Control::Choice`) with open/closed dropdown state.
pub fn paint_choice_pill_state(
    window: &mut Window,
    r: crate::geometry::Box4,
    label: &str,
    open: bool,
    accent_hex: u32,
    f: crate::interaction::Feedback,
    opacity: f32,
) {
    let arrow = if open { ChoiceArrow::Up } else { ChoiceArrow::Down };
    paint_choice_pill_with_arrow(window, r, label, open, arrow, accent_hex, f, opacity);
}

/// Paints a tactile liquid glass choice pill with an explicit arrow direction.
#[allow(clippy::too_many_arguments)]
pub fn paint_choice_pill_with_arrow(
    window: &mut Window,
    r: crate::geometry::Box4,
    label: &str,
    open: bool,
    arrow: ChoiceArrow,
    accent_hex: u32,
    f: crate::interaction::Feedback,
    opacity: f32,
) {
    let press = f.press.max(0.0);
    let w = (r.w * (1.0 + f.squeeze[0] - 0.015 * press)).max(12.0);
    let h = (r.h * (1.0 + f.squeeze[1] - 0.02 * press)).max(12.0);
    let x = r.x + (r.w - w) * 0.5 + f.pull[0];
    let y = r.y + (r.h - h) * 0.5 + f.pull[1];
    let pill_box = crate::geometry::Box4::new(x, y, w, h);
    paint_pseudo3d_shadow(window, pill_box, 9.5, f.pull, opacity);
    let (top_col, bot_col, border_col) = if is_clear_glass() {
        let lift = (f.hover * 0.08 + if open { 0.08 } else { 0.0 } - press * 0.03).clamp(-0.04, 0.14);
        let top = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.11 + lift).clamp(0.0, 0.30) * opacity);
        let bot = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.05 + lift * 0.6).clamp(0.0, 0.22) * opacity);
        let rim = if open {
            accent_rgb(segmented_accent_hex(accent_hex), 0.72 * opacity)
        } else {
            Hsla::from(rgb(0xFF_FF_FF)).opacity((0.22 + 0.14 * f.hover) * opacity)
        };
        (top, bot, rim)
    } else if is_light_theme() {
        // Light glass pill: lift & brighten cleanly on hover (never darken into mud).
        if f.hover > 0.02 || open {
            elevation(window, pill_box, 9.5, (0.16 * f.hover + if open { 0.14 } else { 0.0 }) * opacity);
        }
        let lift = (f.hover * 0.18 + if open { 0.16 } else { 0.0 } - press * 0.08).clamp(-0.1, 0.24);
        let top = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.76 + lift).clamp(0.0, 0.96) * opacity);
        let bot = Hsla::from(rgb(0xF0_F4_FA)).opacity((0.66 + lift * 0.85).clamp(0.0, 0.92) * opacity);
        let rim = if open {
            accent_rgb(accent_hex, 0.62 * opacity)
        } else {
            Hsla::from(rgb(0x14_18_1F)).opacity((0.11 + 0.03 * f.hover + 0.05 * press) * opacity)
        };
        (top, bot, rim)
    } else {
        let top_a = (0.09 + 0.08 * f.hover + 0.05 * press + 0.09 * f.flash + if open { 0.05 } else { 0.0 }) * opacity;
        let bot_a = (0.05 + 0.04 * f.hover + 0.03 * press) * opacity;
        let rim = if open {
            accent_rgb(accent_hex, 0.55 * opacity)
        } else {
            let rim_a = (0.14 + 0.22 * f.hover + 0.16 * press + 0.14 * f.flash) * opacity;
            text(rim_a.min(1.0))
        };
        (text(top_a.min(1.0)), text(bot_a.min(1.0)), rim)
    };
    paint_perspective_round_box(
        window,
        pill_box,
        9.5,
        f.pull,
        linear_gradient(
            180.0,
            linear_color_stop(top_col, 0.0),
            linear_color_stop(bot_col, 1.0),
        ),
        0.85,
        border_col,
    );
    paint_pseudo3d_tilt_sheen(window, pill_box, 9.5, f.pull, opacity);
    let cy = y + h * 0.5;
    paint_text_fitted_vcentred(
        window,
        label,
        x + 11.0,
        cy,
        (w - 34.0).max(20.0),
        13.0,
        550.0,
        text((0.92 + 0.06 * f.hover).min(1.0) * opacity),
    );
    let arrow_col = text((0.56 + 0.32 * f.hover) * opacity);
    match arrow {
        ChoiceArrow::Down => chevron_vertical(window, x + w - 18.0, cy - 2.5 + 0.8 * press, false, arrow_col),
        ChoiceArrow::Up => chevron_vertical(window, x + w - 18.0, cy - 2.5 + 0.8 * press, true, arrow_col),
        ChoiceArrow::Right => chevron_horizontal(window, x + w - 16.0, cy - 4.0 + 0.6 * press, true, arrow_col),
        ChoiceArrow::Left => chevron_horizontal(window, x + w - 16.0, cy - 4.0 + 0.6 * press, false, arrow_col),
    }
}

#[cfg(test)]
mod tests {
    use super::SegmentedLens;
    use crate::geometry::Box4;

    #[test]
    fn clamp_horizontal_lens_reaches_outer_segment_centers() {
        // Track holds 3 equal 54px slots across [100, 262]
        let track = Box4::new(100.0, 20.0, 162.0, 28.0);
        let slot_w = 54.0;
        // Swollen lens (1.22x wide) centered on first slot (cx = 127) and last slot (cx = 235)
        let left_raw = Box4::new(127.0 - 33.0, 14.0, 66.0, 40.0);
        let right_raw = Box4::new(235.0 - 33.0, 14.0, 66.0, 40.0);

        let left = SegmentedLens::clamp_horizontal_lens(left_raw, track, slot_w, 84.0, 278.0, 38.0);
        let right = SegmentedLens::clamp_horizontal_lens(right_raw, track, slot_w, 84.0, 278.0, 38.0);

        assert!((left.centre().0 - 127.0).abs() < 0.01);
        assert!((right.centre().0 - 235.0).abs() < 0.01);
        assert!(left.x >= 84.0 && right.right() <= 278.0);
        assert!((left.h - 38.0).abs() < 0.01);
    }
}
