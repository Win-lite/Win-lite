use crate::window_state::{MAX_ZOOM, MIN_ZOOM};

pub const HWHEEL_NAV_THRESHOLD: i32 = 120;
pub const HWHEEL_GESTURE_IDLE_MS: u64 = 250;
pub const HWHEEL_COOLDOWN_MS: u64 = 450;
pub const HWHEEL_REVERSE_COOLDOWN_MS: u64 = 150;
pub const ZOOM_WHEEL_STEP: i32 = 60;
pub const PAN_NAV_THRESHOLD_PX: i32 = 64;

pub const GF_BEGIN: u32 = 0x0001;
pub const GF_END: u32 = 0x0004;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WheelAction {
    None,
    ScrollY(i32),
    Zoom(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavAction {
    None,
    Back,
    Forward,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GestureAction {
    None,
    ScrollY(i32),
    Back,
    Forward,
    Zoom(f32),
}

pub fn step_zoom(current: f32, delta: f32) -> f32 {
    let base = if current.is_finite() { current } else { 1.0 };
    let next = ((base + delta) * 20.0).round() / 20.0;
    next.clamp(MIN_ZOOM, MAX_ZOOM)
}

#[derive(Debug, Default)]
pub struct GestureTracker {
    vscroll_accum_px: f32,
    last_vwheel_ms: Option<u64>,
    last_vwheel_dir: i32,
    zoom_accum: i32,
    last_zoom_ms: Option<u64>,
    hwheel_accum: i32,
    last_hwheel_ms: Option<u64>,
    last_hnav_ms: Option<u64>,
    last_hnav_dir: i32,
    pan_active: bool,
    pan_nav_fired: bool,
    pan_start_x: i32,
    pan_start_y: i32,
    pan_last_x: i32,
    pan_last_y: i32,
    touch_zoom_start_dist: f32,
    touch_zoom_start_scale: f32,
}

impl GestureTracker {
    pub fn on_vwheel(
        &mut self,
        delta: i16,
        row_h_px: f32,
        ctrl: bool,
        current_zoom: f32,
        now_ms: u64,
    ) -> WheelAction {
        if delta == 0 {
            return WheelAction::None;
        }

        if ctrl {
            if let Some(prev) = self.last_zoom_ms {
                if now_ms.saturating_sub(prev) > 300 {
                    self.zoom_accum = 0;
                }
            }
            self.last_zoom_ms = Some(now_ms);
            self.zoom_accum += delta as i32;
            let steps = self.zoom_accum / ZOOM_WHEEL_STEP;
            self.zoom_accum %= ZOOM_WHEEL_STEP;
            if steps != 0 {
                let next = step_zoom(current_zoom, steps as f32 * 0.05);
                return WheelAction::Zoom(next);
            }
            return WheelAction::None;
        }

        if (delta as i32).abs() >= 10 {
            self.hwheel_accum = 0;
        }

        let dir = if delta > 0 { 1 } else { -1 };
        let idle_reset = self
            .last_vwheel_ms
            .is_some_and(|prev| now_ms.saturating_sub(prev) > 300);
        if idle_reset || (self.last_vwheel_dir != 0 && self.last_vwheel_dir != dir) {
            self.vscroll_accum_px = 0.0;
        }
        self.last_vwheel_ms = Some(now_ms);
        self.last_vwheel_dir = dir;

        self.vscroll_accum_px += -(delta as f32 / 120.0) * (row_h_px.max(1.0) * 3.0);
        let step = self.vscroll_accum_px.trunc() as i32;
        self.vscroll_accum_px -= step as f32;

        if step != 0 {
            WheelAction::ScrollY(step)
        } else {
            WheelAction::None
        }
    }

    pub fn on_hwheel(&mut self, delta: i16, now_ms: u64) -> NavAction {
        if delta == 0 {
            return NavAction::None;
        }

        if self
            .last_hwheel_ms
            .is_some_and(|prev| now_ms.saturating_sub(prev) > HWHEEL_GESTURE_IDLE_MS)
        {
            self.hwheel_accum = 0;
        }
        self.last_hwheel_ms = Some(now_ms);

        let dir = if delta < 0 { -1 } else { 1 };
        if let Some(last_nav) = self.last_hnav_ms {
            let elapsed = now_ms.saturating_sub(last_nav);
            if dir == self.last_hnav_dir && elapsed < HWHEEL_COOLDOWN_MS {
                self.hwheel_accum = 0;
                return NavAction::None;
            }
            if dir != self.last_hnav_dir && elapsed < HWHEEL_REVERSE_COOLDOWN_MS {
                self.hwheel_accum = 0;
                return NavAction::None;
            }
        }

        self.hwheel_accum += delta as i32;
        if self.hwheel_accum <= -HWHEEL_NAV_THRESHOLD {
            self.hwheel_accum = 0;
            self.last_hnav_ms = Some(now_ms);
            self.last_hnav_dir = -1;
            NavAction::Back
        } else if self.hwheel_accum >= HWHEEL_NAV_THRESHOLD {
            self.hwheel_accum = 0;
            self.last_hnav_ms = Some(now_ms);
            self.last_hnav_dir = 1;
            NavAction::Forward
        } else {
            NavAction::None
        }
    }

    pub fn on_pan_gesture(&mut self, flags: u32, x: i32, y: i32) -> GestureAction {
        if (flags & GF_BEGIN) != 0 || !self.pan_active {
            self.pan_active = true;
            self.pan_nav_fired = false;
            self.pan_start_x = x;
            self.pan_start_y = y;
            self.pan_last_x = x;
            self.pan_last_y = y;
            if (flags & GF_END) != 0 {
                self.pan_active = false;
            }
            return GestureAction::None;
        }

        let dy = y - self.pan_last_y;
        self.pan_last_x = x;
        self.pan_last_y = y;
        let total_dx = x - self.pan_start_x;
        let total_dy = y - self.pan_start_y;

        if (flags & GF_END) != 0 {
            self.pan_active = false;
        }

        if !self.pan_nav_fired
            && total_dx.abs() >= PAN_NAV_THRESHOLD_PX
            && total_dx.abs() > total_dy.abs() * 2
        {
            self.pan_nav_fired = true;
            return if total_dx > 0 {
                GestureAction::Back
            } else {
                GestureAction::Forward
            };
        }

        if dy != 0 && total_dy.abs() >= total_dx.abs() {
            GestureAction::ScrollY(-dy)
        } else {
            GestureAction::None
        }
    }

    pub fn on_zoom_gesture(&mut self, flags: u32, dist: u64, current_zoom: f32) -> GestureAction {
        if (flags & GF_BEGIN) != 0 {
            self.touch_zoom_start_dist = dist as f32;
            self.touch_zoom_start_scale = if current_zoom.is_finite() {
                current_zoom
            } else {
                1.0
            };
            if (flags & GF_END) != 0 {
                self.touch_zoom_start_dist = 0.0;
            }
            return GestureAction::None;
        }

        let mut action = GestureAction::None;
        if self.touch_zoom_start_dist > 1.0 && dist > 0 {
            let ratio = dist as f32 / self.touch_zoom_start_dist;
            let raw = (self.touch_zoom_start_scale * ratio).clamp(MIN_ZOOM, MAX_ZOOM);
            let rounded = (raw * 100.0).round() / 100.0;
            action = GestureAction::Zoom(rounded);
        }

        if (flags & GF_END) != 0 {
            self.touch_zoom_start_dist = 0.0;
        }

        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vwheel_accumulates_fractional_touchpad_ticks() {
        let mut gt = GestureTracker::default();
        // row_h=30 => 3 rows per 120 = 90 px per 120 => 0.75 px per delta unit.
        // delta = -1 => +0.75 px (subpixel, buffered) -> None
        assert_eq!(gt.on_vwheel(-1, 30.0, false, 1.0, 100), WheelAction::None);
        // another -1 => 1.5 px -> ScrollY(1) with 0.5 remainder
        assert_eq!(gt.on_vwheel(-1, 30.0, false, 1.0, 110), WheelAction::ScrollY(1));
        // another -1 => 1.25 px -> ScrollY(1) with 0.25 remainder
        assert_eq!(gt.on_vwheel(-1, 30.0, false, 1.0, 120), WheelAction::ScrollY(1));
    }

    #[test]
    fn vwheel_direction_reversal_clears_stale_fraction() {
        let mut gt = GestureTracker::default();
        assert_eq!(gt.on_vwheel(-1, 30.0, false, 1.0, 100), WheelAction::None);
        // Reverse immediately: accumulator resets, so -0.75 px does not add to +0.75 px
        assert_eq!(gt.on_vwheel(1, 30.0, false, 1.0, 110), WheelAction::None);
        assert_eq!(
            gt.on_vwheel(1, 30.0, false, 1.0, 120),
            WheelAction::ScrollY(-1)
        );
    }

    #[test]
    fn vwheel_suppresses_diagonal_hwheel_drift() {
        let mut gt = GestureTracker::default();
        assert_eq!(gt.on_hwheel(-80, 100), NavAction::None);
        // Vertical scroll clears partial horizontal accumulator
        let _ = gt.on_vwheel(-20, 30.0, false, 1.0, 110);
        // Subsequent small horizontal drift should not cross threshold
        assert_eq!(gt.on_hwheel(-60, 120), NavAction::None);
    }

    #[test]
    fn hwheel_swipe_back_forward_and_inertia_cooldown() {
        let mut gt = GestureTracker::default();
        assert_eq!(gt.on_hwheel(-50, 1000), NavAction::None);
        assert_eq!(gt.on_hwheel(-80, 1020), NavAction::Back);
        // Post-swipe inertia ticks in same direction within 450ms are absorbed
        assert_eq!(gt.on_hwheel(-150, 1100), NavAction::None);
        assert_eq!(gt.on_hwheel(-150, 1400), NavAction::None);
        // After cooldown, forward swipe works cleanly
        assert_eq!(gt.on_hwheel(130, 1500), NavAction::Forward);
    }

    #[test]
    fn pinch_zoom_via_ctrl_vwheel_and_step_zoom() {
        let mut gt = GestureTracker::default();
        assert_eq!(gt.on_vwheel(30, 30.0, true, 1.0, 100), WheelAction::None);
        assert_eq!(
            gt.on_vwheel(30, 30.0, true, 1.0, 120),
            WheelAction::Zoom(1.05)
        );
        // Standard mouse Ctrl+Wheel notch (120) zooms by 10%
        assert_eq!(
            gt.on_vwheel(120, 30.0, true, 1.05, 140),
            WheelAction::Zoom(1.15)
        );
        assert_eq!(step_zoom(1.75, 0.25), MAX_ZOOM);
        assert_eq!(step_zoom(0.75, -0.25), MIN_ZOOM);
    }

    #[test]
    fn pan_and_zoom_wm_gesture_handlers() {
        let mut gt = GestureTracker::default();
        assert_eq!(gt.on_pan_gesture(GF_BEGIN, 100, 100), GestureAction::None);
        assert_eq!(
            gt.on_pan_gesture(0, 102, 125),
            GestureAction::ScrollY(-25)
        );
        assert_eq!(gt.on_pan_gesture(GF_END, 102, 130), GestureAction::ScrollY(-5));

        assert_eq!(gt.on_pan_gesture(GF_BEGIN, 100, 100), GestureAction::None);
        assert_eq!(gt.on_pan_gesture(0, 180, 105), GestureAction::Back);
        // Does not double-fire during same pan
        assert_eq!(gt.on_pan_gesture(GF_END, 240, 105), GestureAction::None);

        assert_eq!(gt.on_zoom_gesture(GF_BEGIN, 100, 1.0), GestureAction::None);
        assert_eq!(
            gt.on_zoom_gesture(0, 125, 1.0),
            GestureAction::Zoom(1.25)
        );
    }
}
