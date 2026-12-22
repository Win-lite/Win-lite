/// Normalized touchpad contact point (`x`, `y` in `0.0..=1.0`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TouchContact {
    pub id: u32,
    pub x: f32,
    pub y: f32,
}

/// High-level shell gesture events emitted by [`ThreeFingerTracker`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreeFingerEvent {
    /// 3-finger swipe up: toggle Win-Lite Task View.
    TaskViewToggle,
    /// 3-finger swipe down: close Task View or toggle Show Desktop.
    ShowDesktopOrClose,
    /// 3-finger horizontal swipe initiated Alt+Tab scrubbing.
    AltTabStart { delta: i32 },
    /// Continued 3-finger horizontal drag crossed another step threshold.
    AltTabStep { delta: i32 },
    /// Fingers lifted after horizontal scrubbing: commit selected window.
    AltTabCommit,
}

#[derive(Debug, Clone, Copy)]
enum Phase {
    Idle,
    Tracking3 { start_x: f32, start_y: f32, frames: u8 },
    VerticalFired,
    HorizontalScrub { anchor_x: f32 },
    SuppressedMulti,
}

const MIN_CONFIRM_FRAMES: u8 = 2;
const VERTICAL_LOCK_THRESHOLD: f32 = 0.095;
const HORIZONTAL_LOCK_THRESHOLD: f32 = 0.055;
const HORIZONTAL_STEP_THRESHOLD: f32 = 0.065;
const DIRECTION_DOMINANCE: f32 = 1.25;
const MAX_MISS_FRAMES: u8 = 2;

/// Pure state machine translating normalized multi-touch Precision Touchpad frames
/// into zero-flash Task View and Alt+Tab scrubbing events.
pub struct ThreeFingerTracker {
    phase: Phase,
    miss_frames: u8,
}

impl Default for ThreeFingerTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl ThreeFingerTracker {
    pub fn new() -> Self {
        Self {
            phase: Phase::Idle,
            miss_frames: 0,
        }
    }

    pub fn reset(&mut self) {
        self.phase = Phase::Idle;
        self.miss_frames = 0;
    }

    fn centroid(contacts: &[TouchContact]) -> (f32, f32) {
        let n = contacts.len() as f32;
        if n <= 0.0 {
            return (0.0, 0.0);
        }
        let sx: f32 = contacts.iter().map(|c| c.x).sum();
        let sy: f32 = contacts.iter().map(|c| c.y).sum();
        (sx / n, sy / n)
    }

    /// Feeds one complete touchpad contact frame and returns any emitted events.
    pub fn feed(&mut self, contacts: &[TouchContact]) -> Vec<ThreeFingerEvent> {
        let mut events = Vec::new();
        let count = contacts.len();

        if count == 0 {
            if matches!(self.phase, Phase::HorizontalScrub { .. }) {
                events.push(ThreeFingerEvent::AltTabCommit);
            }
            self.reset();
            return events;
        }

        if count >= 4 {
            if matches!(self.phase, Phase::HorizontalScrub { .. }) {
                events.push(ThreeFingerEvent::AltTabCommit);
            }
            self.phase = Phase::SuppressedMulti;
            self.miss_frames = 0;
            return events;
        }

        if matches!(self.phase, Phase::SuppressedMulti) {
            return events;
        }

        if count < 3 {
            self.miss_frames = self.miss_frames.saturating_add(1);
            if self.miss_frames > MAX_MISS_FRAMES {
                if matches!(self.phase, Phase::HorizontalScrub { .. }) {
                    events.push(ThreeFingerEvent::AltTabCommit);
                }
                self.reset();
            }
            return events;
        }

        // count == 3
        self.miss_frames = 0;
        let (cx, cy) = Self::centroid(contacts);

        match self.phase {
            Phase::Idle => {
                self.phase = Phase::Tracking3 {
                    start_x: cx,
                    start_y: cy,
                    frames: 1,
                };
            }
            Phase::Tracking3 {
                start_x,
                start_y,
                frames,
            } => {
                let next_frames = frames.saturating_add(1);
                let dx = cx - start_x;
                let dy = cy - start_y;
                if next_frames >= MIN_CONFIRM_FRAMES {
                    let adx = dx.abs();
                    let ady = dy.abs();
                    if ady >= VERTICAL_LOCK_THRESHOLD && ady > adx * DIRECTION_DOMINANCE {
                        self.phase = Phase::VerticalFired;
                        if dy < 0.0 {
                            events.push(ThreeFingerEvent::TaskViewToggle);
                        } else {
                            events.push(ThreeFingerEvent::ShowDesktopOrClose);
                        }
                        return events;
                    }
                    if adx >= HORIZONTAL_LOCK_THRESHOLD && adx > ady * DIRECTION_DOMINANCE {
                        let delta = if dx > 0.0 { 1 } else { -1 };
                        self.phase = Phase::HorizontalScrub { anchor_x: cx };
                        events.push(ThreeFingerEvent::AltTabStart { delta });
                        return events;
                    }
                }
                self.phase = Phase::Tracking3 {
                    start_x,
                    start_y,
                    frames: next_frames,
                };
            }
            Phase::VerticalFired => {}
            Phase::HorizontalScrub { mut anchor_x } => {
                while cx - anchor_x >= HORIZONTAL_STEP_THRESHOLD {
                    anchor_x += HORIZONTAL_STEP_THRESHOLD;
                    events.push(ThreeFingerEvent::AltTabStep { delta: 1 });
                }
                while cx - anchor_x <= -HORIZONTAL_STEP_THRESHOLD {
                    anchor_x -= HORIZONTAL_STEP_THRESHOLD;
                    events.push(ThreeFingerEvent::AltTabStep { delta: -1 });
                }
                self.phase = Phase::HorizontalScrub { anchor_x };
            }
            Phase::SuppressedMulti => {}
        }

        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn three(x: f32, y: f32) -> [TouchContact; 3] {
        [
            TouchContact { id: 1, x: x - 0.05, y },
            TouchContact { id: 2, x, y },
            TouchContact { id: 3, x: x + 0.05, y },
        ]
    }

    #[test]
    fn swipe_up_fires_task_view_once_until_lift() {
        let mut t = ThreeFingerTracker::new();
        assert!(t.feed(&three(0.5, 0.7)).is_empty());
        assert!(t.feed(&three(0.5, 0.65)).is_empty());
        assert_eq!(
            t.feed(&three(0.5, 0.55)),
            vec![ThreeFingerEvent::TaskViewToggle]
        );
        // Continuing to hold/swipe further up must not re-fire.
        assert!(t.feed(&three(0.5, 0.40)).is_empty());
        assert!(t.feed(&three(0.5, 0.25)).is_empty());
        assert!(t.feed(&[]).is_empty());
    }

    #[test]
    fn swipe_down_fires_show_desktop_or_close() {
        let mut t = ThreeFingerTracker::new();
        assert!(t.feed(&three(0.5, 0.3)).is_empty());
        assert_eq!(
            t.feed(&three(0.5, 0.45)),
            vec![ThreeFingerEvent::ShowDesktopOrClose]
        );
        assert!(t.feed(&three(0.5, 0.6)).is_empty());
        assert!(t.feed(&[]).is_empty());
    }

    #[test]
    fn horizontal_scrub_right_steps_and_commits_on_lift() {
        let mut t = ThreeFingerTracker::new();
        assert!(t.feed(&three(0.3, 0.5)).is_empty());
        assert_eq!(
            t.feed(&three(0.37, 0.5)),
            vec![ThreeFingerEvent::AltTabStart { delta: 1 }]
        );
        assert_eq!(
            t.feed(&three(0.45, 0.5)),
            vec![ThreeFingerEvent::AltTabStep { delta: 1 }]
        );
        assert_eq!(
            t.feed(&[]),
            vec![ThreeFingerEvent::AltTabCommit]
        );
    }

    #[test]
    fn horizontal_scrub_left_reverses_and_commits() {
        let mut t = ThreeFingerTracker::new();
        assert!(t.feed(&three(0.7, 0.5)).is_empty());
        assert_eq!(
            t.feed(&three(0.62, 0.5)),
            vec![ThreeFingerEvent::AltTabStart { delta: -1 }]
        );
        assert_eq!(
            t.feed(&three(0.54, 0.5)),
            vec![ThreeFingerEvent::AltTabStep { delta: -1 }]
        );
        // Reversing right by > 0.065 steps back forward.
        assert_eq!(
            t.feed(&three(0.64, 0.5)),
            vec![ThreeFingerEvent::AltTabStep { delta: 1 }]
        );
        assert_eq!(t.feed(&[]), vec![ThreeFingerEvent::AltTabCommit]);
    }

    #[test]
    fn two_finger_and_four_finger_emit_no_events() {
        let mut t = ThreeFingerTracker::new();
        let two = [
            TouchContact { id: 1, x: 0.4, y: 0.5 },
            TouchContact { id: 2, x: 0.5, y: 0.5 },
        ];
        assert!(t.feed(&two).is_empty());
        assert!(t.feed(&[
            TouchContact { id: 1, x: 0.4, y: 0.2 },
            TouchContact { id: 2, x: 0.5, y: 0.2 },
        ]).is_empty());

        let four = [
            TouchContact { id: 1, x: 0.2, y: 0.5 },
            TouchContact { id: 2, x: 0.4, y: 0.5 },
            TouchContact { id: 3, x: 0.6, y: 0.5 },
            TouchContact { id: 4, x: 0.8, y: 0.5 },
        ];
        assert!(t.feed(&four).is_empty());
        assert!(t.feed(&three(0.5, 0.2)).is_empty()); // still suppressed until lift
        assert!(t.feed(&[]).is_empty());
    }

    #[test]
    fn brief_contact_drop_during_scrub_does_not_commit_early() {
        let mut t = ThreeFingerTracker::new();
        assert!(t.feed(&three(0.3, 0.5)).is_empty());
        assert_eq!(
            t.feed(&three(0.37, 0.5)),
            vec![ThreeFingerEvent::AltTabStart { delta: 1 }]
        );
        let two = [
            TouchContact { id: 1, x: 0.37, y: 0.5 },
            TouchContact { id: 2, x: 0.42, y: 0.5 },
        ];
        // 1-frame drop tolerated without premature commit
        assert!(t.feed(&two).is_empty());
        assert_eq!(
            t.feed(&three(0.45, 0.5)),
            vec![ThreeFingerEvent::AltTabStep { delta: 1 }]
        );
        assert_eq!(t.feed(&[]), vec![ThreeFingerEvent::AltTabCommit]);
    }
}
