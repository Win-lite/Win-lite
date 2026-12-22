/// Pure cross-platform animation primitives for smooth taskbar & flyout motion.

pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let u = 1.0 - t;
    1.0 - u * u * u
}

pub fn ease_in_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        let u = -2.0 * t + 2.0;
        1.0 - (u * u * u) * 0.5
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimatedFloat {
    pub current: f32,
    pub start: f32,
    pub target: f32,
    pub elapsed_ms: f32,
    pub duration_ms: f32,
}

impl Default for AnimatedFloat {
    fn default() -> Self {
        Self::new(0.0)
    }
}

impl AnimatedFloat {
    pub fn new(v: f32) -> Self {
        Self {
            current: v,
            start: v,
            target: v,
            elapsed_ms: 0.0,
            duration_ms: 0.0,
        }
    }

    pub fn snap_to(&mut self, v: f32) {
        self.current = v;
        self.start = v;
        self.target = v;
        self.elapsed_ms = 0.0;
        self.duration_ms = 0.0;
    }

    pub fn animate_to(&mut self, target: f32, duration_ms: f32) {
        if duration_ms <= 0.0 || (self.current - target).abs() <= 0.001 {
            self.snap_to(target);
            return;
        }
        if self.is_active() && (self.target - target).abs() <= 0.001 {
            return;
        }
        self.start = self.current;
        self.target = target;
        self.elapsed_ms = 0.0;
        self.duration_ms = duration_ms;
    }

    /// Advances the animation by `dt_ms`. Returns `true` while still moving.
    pub fn step(&mut self, dt_ms: f32) -> bool {
        if self.duration_ms <= 0.0 || (self.current - self.target).abs() <= 0.001 {
            self.snap_to(self.target);
            return false;
        }
        let dt = dt_ms.max(0.0);
        self.elapsed_ms = (self.elapsed_ms + dt).min(self.duration_ms);
        let t = (self.elapsed_ms / self.duration_ms).clamp(0.0, 1.0);
        let eased = ease_out_cubic(t);
        self.current = self.start + (self.target - self.start) * eased;
        if self.elapsed_ms >= self.duration_ms || (self.current - self.target).abs() <= 0.001 {
            self.snap_to(self.target);
            false
        } else {
            true
        }
    }

    pub fn is_active(&self) -> bool {
        self.duration_ms > 0.0 && (self.current - self.target).abs() > 0.001
    }
}

/// Frame-rate independent exponential smoothing; snaps cleanly when within `0.002`.
pub fn exp_lerp(current: f32, target: f32, dt_ms: f32, tau_ms: f32) -> f32 {
    if tau_ms <= 0.0 {
        return target;
    }
    if dt_ms <= 0.0 {
        return current;
    }
    let alpha = 1.0 - (-dt_ms / tau_ms).exp();
    let next = current + (target - current) * alpha;
    if (next - target).abs() <= 0.002 {
        target
    } else {
        next
    }
}

#[derive(Debug, Clone)]
pub struct FlyoutAnimState {
    pub open_progress: AnimatedFloat,
    pub page_slide: AnimatedFloat,
    pub calendar_expand: AnimatedFloat,
    pub slider_vol: AnimatedFloat,
    pub slider_bright: AnimatedFloat,
    pub knob_scale: AnimatedFloat,
    pub scroll_y: AnimatedFloat,
    pub tile_hover: Vec<f32>,
    pub tile_active: Vec<f32>,
}

impl Default for FlyoutAnimState {
    fn default() -> Self {
        Self {
            open_progress: AnimatedFloat::new(0.0),
            page_slide: AnimatedFloat::new(0.0),
            calendar_expand: AnimatedFloat::new(0.0),
            slider_vol: AnimatedFloat::new(0.0),
            slider_bright: AnimatedFloat::new(0.0),
            knob_scale: AnimatedFloat::new(1.0),
            scroll_y: AnimatedFloat::new(0.0),
            tile_hover: Vec::new(),
            tile_active: Vec::new(),
        }
    }
}

impl FlyoutAnimState {
    pub fn step(&mut self, dt_ms: f32) -> bool {
        let mut active = false;
        active |= self.open_progress.step(dt_ms);
        active |= self.page_slide.step(dt_ms);
        active |= self.calendar_expand.step(dt_ms);
        active |= self.slider_vol.step(dt_ms);
        active |= self.slider_bright.step(dt_ms);
        active |= self.knob_scale.step(dt_ms);
        active |= self.scroll_y.step(dt_ms);
        active
    }

    pub fn is_animating(&self) -> bool {
        self.open_progress.is_active()
            || self.page_slide.is_active()
            || self.calendar_expand.is_active()
            || self.slider_vol.is_active()
            || self.slider_bright.is_active()
            || self.knob_scale.is_active()
            || self.scroll_y.is_active()
    }

    pub fn ensure_tile_counts(&mut self, n: usize) {
        if self.tile_hover.len() < n {
            self.tile_hover.resize(n, 0.0);
        }
        if self.tile_active.len() < n {
            self.tile_active.resize(n, 0.0);
        }
    }

    pub fn step_tiles(
        &mut self,
        dt_ms: f32,
        hover_target: Option<usize>,
        active_flags: &[bool],
    ) -> bool {
        let needed = active_flags
            .len()
            .max(hover_target.map_or(0, |i| i + 1))
            .max(self.tile_hover.len())
            .max(self.tile_active.len());
        self.ensure_tile_counts(needed);

        let mut moving = false;
        for i in 0..needed {
            let h_tgt = if hover_target == Some(i) { 1.0 } else { 0.0 };
            let next_h = exp_lerp(self.tile_hover[i], h_tgt, dt_ms, 70.0);
            if (next_h - self.tile_hover[i]).abs() > 1e-6 || (next_h - h_tgt).abs() > 0.002 {
                moving = true;
            }
            self.tile_hover[i] = next_h;

            let a_tgt = if active_flags.get(i).copied().unwrap_or(false) {
                1.0
            } else {
                0.0
            };
            let next_a = exp_lerp(self.tile_active[i], a_tgt, dt_ms, 90.0);
            if (next_a - self.tile_active[i]).abs() > 1e-6 || (next_a - a_tgt).abs() > 0.002 {
                moving = true;
            }
            self.tile_active[i] = next_a;
        }
        moving
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_curves_clamp_and_hit_endpoints() {
        assert_eq!(ease_out_cubic(-1.0), 0.0);
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert_eq!(ease_out_cubic(2.0), 1.0);
        assert!(ease_out_cubic(0.5) > 0.5);

        assert_eq!(ease_in_out_cubic(-0.5), 0.0);
        assert_eq!(ease_in_out_cubic(0.0), 0.0);
        assert!((ease_in_out_cubic(0.5) - 0.5).abs() < 1e-5);
        assert_eq!(ease_in_out_cubic(1.0), 1.0);
        assert_eq!(ease_in_out_cubic(1.5), 1.0);
    }

    #[test]
    fn animated_float_interpolates_and_snaps_cleanly() {
        let mut a = AnimatedFloat::new(0.0);
        assert!(!a.is_active());

        a.animate_to(1.0, 200.0);
        assert!(a.is_active());
        assert!(a.step(50.0));
        assert!(a.current > 0.0 && a.current < 1.0);

        // Calling animate_to with the same target while active does not reset progress.
        let prev = a.current;
        a.animate_to(1.0, 200.0);
        assert_eq!(a.current, prev);

        // Stepping past remaining duration completes and snaps.
        assert!(!a.step(200.0));
        assert_eq!(a.current, 1.0);
        assert!(!a.is_active());

        a.snap_to(0.25);
        assert_eq!(a.current, 0.25);
        assert!(!a.is_active());

        a.animate_to(0.2505, 100.0);
        assert!(!a.is_active());
        assert_eq!(a.current, 0.2505);
    }

    #[test]
    fn exp_lerp_converges_and_snaps_within_epsilon() {
        assert_eq!(exp_lerp(0.0, 1.0, 16.0, 0.0), 1.0);
        assert_eq!(exp_lerp(0.2, 1.0, 0.0, 50.0), 0.2);

        let mid = exp_lerp(0.0, 1.0, 16.0, 50.0);
        assert!(mid > 0.0 && mid < 1.0);

        let near = exp_lerp(0.999, 1.0, 16.0, 50.0);
        assert_eq!(near, 1.0);
    }

    #[test]
    fn flyout_anim_state_steps_all_fields_and_tiles() {
        let mut st = FlyoutAnimState::default();
        assert_eq!(st.knob_scale.current, 1.0);
        assert!(!st.is_animating());

        st.open_progress.animate_to(1.0, 180.0);
        st.slider_vol.animate_to(0.75, 120.0);
        assert!(st.is_animating());

        assert!(st.step(130.0));
        assert_eq!(st.slider_vol.current, 0.75);
        assert!(st.open_progress.is_active());

        assert!(!st.step(100.0));
        assert_eq!(st.open_progress.current, 1.0);
        assert!(!st.is_animating());

        let moving = st.step_tiles(16.0, Some(1), &[true, false, true]);
        assert!(moving);
        assert!(st.tile_hover[1] > 0.0);
        assert_eq!(st.tile_hover[0], 0.0);
        assert!(st.tile_active[0] > 0.0);
        assert_eq!(st.tile_active[1], 0.0);
        assert!(st.tile_active[2] > 0.0);
    }
}
