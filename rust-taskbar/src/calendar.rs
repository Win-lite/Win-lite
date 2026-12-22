/// Pure Gregorian calendar math + Focus/Pomodoro timer state for the Clock & Calendar flyout.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalendarCell {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub in_current_month: bool,
    pub is_today: bool,
}

pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// Sakamoto's algorithm: returns `0 = Sunday .. 6 = Saturday`.
pub fn day_of_week(year: i32, month: u32, day: u32) -> u32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let mut y = year;
    let m = month.clamp(1, 12) as usize;
    if m < 3 {
        y -= 1;
    }
    ((y + y / 4 - y / 100 + y / 400 + T[m - 1] + day as i32).rem_euclid(7)) as u32
}

pub fn month_name(month: u32) -> &'static str {
    match month {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "",
    }
}

pub fn weekday_name(dow: u32) -> &'static str {
    match dow % 7 {
        0 => "Sunday",
        1 => "Monday",
        2 => "Tuesday",
        3 => "Wednesday",
        4 => "Thursday",
        5 => "Friday",
        _ => "Saturday",
    }
}

pub fn prev_month(year: i32, month: u32) -> (i32, u32) {
    if month <= 1 {
        (year - 1, 12)
    } else {
        (year, month - 1)
    }
}

pub fn next_month(year: i32, month: u32) -> (i32, u32) {
    if month >= 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    }
}

/// Builds a 6-row × 7-column Sunday-first calendar grid for `(year, month)`.
pub fn build_month_grid(
    year: i32,
    month: u32,
    today: (i32, u32, u32),
) -> [CalendarCell; 42] {
    let first_dow = day_of_week(year, month, 1) as usize;
    let cur_days = days_in_month(year, month);
    let (py, pm) = prev_month(year, month);
    let prev_days = days_in_month(py, pm);
    let (ny, nm) = next_month(year, month);

    let mut cells = [CalendarCell {
        year,
        month,
        day: 1,
        in_current_month: false,
        is_today: false,
    }; 42];

    for (idx, cell) in cells.iter_mut().enumerate() {
        if idx < first_dow {
            let d = prev_days - (first_dow - 1 - idx) as u32;
            *cell = CalendarCell {
                year: py,
                month: pm,
                day: d,
                in_current_month: false,
                is_today: (py, pm, d) == today,
            };
        } else {
            let offset = (idx - first_dow) as u32 + 1;
            if offset <= cur_days {
                *cell = CalendarCell {
                    year,
                    month,
                    day: offset,
                    in_current_month: true,
                    is_today: (year, month, offset) == today,
                };
            } else {
                let d = offset - cur_days;
                *cell = CalendarCell {
                    year: ny,
                    month: nm,
                    day: d,
                    in_current_month: false,
                    is_today: (ny, nm, d) == today,
                };
            }
        }
    }
    cells
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocusTimerState {
    pub preset_mins: u32,
    pub remaining_secs: u32,
    pub running: bool,
    pub completed: bool,
}

impl Default for FocusTimerState {
    fn default() -> Self {
        Self::with_minutes(30)
    }
}

impl FocusTimerState {
    pub fn with_minutes(mins: u32) -> Self {
        let clamped = mins.clamp(1, 180);
        Self {
            preset_mins: clamped,
            remaining_secs: clamped * 60,
            running: false,
            completed: false,
        }
    }

    pub fn set_preset(&mut self, mins: u32) {
        *self = Self::with_minutes(mins);
    }

    pub fn step_mins(&mut self, delta_mins: i32) {
        let next = (self.preset_mins as i32 + delta_mins).clamp(5, 120) as u32;
        let actual_delta = next as i32 - self.preset_mins as i32;
        self.preset_mins = next;
        if !self.running {
            self.remaining_secs = next * 60;
            self.completed = false;
        } else if actual_delta != 0 {
            let max_secs = next * 60;
            self.remaining_secs = (self.remaining_secs as i32 + actual_delta * 60)
                .clamp(0, max_secs as i32) as u32;
        }
    }

    pub fn toggle(&mut self) {
        if self.remaining_secs == 0 {
            self.reset();
        }
        self.completed = false;
        self.running = !self.running;
    }

    pub fn reset(&mut self) {
        self.remaining_secs = self.preset_mins * 60;
        self.running = false;
        self.completed = false;
    }

    /// Advances the timer by 1 second; returns `true` on the tick it hits zero.
    pub fn tick(&mut self) -> bool {
        if !self.running {
            return false;
        }
        if self.remaining_secs > 1 {
            self.remaining_secs -= 1;
            false
        } else {
            self.remaining_secs = 0;
            self.running = false;
            self.completed = true;
            true
        }
    }

    pub fn format_remaining(&self) -> String {
        let m = self.remaining_secs / 60;
        let s = self.remaining_secs % 60;
        format!("{m:02}:{s:02}")
    }

    pub fn progress(&self) -> f32 {
        let total = (self.preset_mins * 60).max(1) as f32;
        (1.0 - self.remaining_secs as f32 / total).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leap_year_and_month_lengths_are_accurate() {
        assert!(is_leap_year(2024));
        assert!(!is_leap_year(2026));
        assert!(!is_leap_year(1900));
        assert!(is_leap_year(2000));
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
    }

    #[test]
    fn december_17_2026_is_thursday() {
        assert_eq!(day_of_week(2026, 12, 17), 4);
        assert_eq!(weekday_name(day_of_week(2026, 12, 17)), "Thursday");
    }

    #[test]
    fn month_grid_marks_today_and_adjacent_days() {
        let grid = build_month_grid(2026, 12, (2026, 12, 17));
        assert_eq!(grid.len(), 42);
        // Dec 1, 2026 is Tuesday (index 2)
        assert_eq!(grid[0].month, 11);
        assert_eq!(grid[0].day, 29);
        assert!(!grid[0].in_current_month);
        assert_eq!(grid[2].day, 1);
        assert!(grid[2].in_current_month);
        let today_cells: Vec<_> = grid.iter().filter(|c| c.is_today).collect();
        assert_eq!(today_cells.len(), 1);
        assert_eq!(today_cells[0].day, 17);
    }

    #[test]
    fn focus_timer_counts_down_and_completes() {
        let mut t = FocusTimerState::with_minutes(1);
        assert_eq!(t.format_remaining(), "01:00");
        t.toggle();
        assert!(t.running);
        for _ in 0..59 {
            assert!(!t.tick());
        }
        assert!(t.tick());
        assert!(!t.running);
        assert!(t.completed);
        assert_eq!(t.format_remaining(), "00:00");
        assert!((t.progress() - 1.0).abs() < 1e-4);
    }

    #[test]
    fn month_navigation_wraps_across_years() {
        assert_eq!(prev_month(2026, 1), (2025, 12));
        assert_eq!(next_month(2026, 12), (2027, 1));
        let mut t = FocusTimerState::with_minutes(25);
        t.toggle();
        t.tick();
        assert_eq!(t.remaining_secs, 25 * 60 - 1);
        t.reset();
        assert!(!t.running);
        assert_eq!(t.remaining_secs, 25 * 60);
    }

    #[test]
    fn focus_timer_defaults_to_30_and_steps_within_bounds() {
        let mut t = FocusTimerState::default();
        assert_eq!(t.preset_mins, 30);
        assert_eq!(t.remaining_secs, 30 * 60);

        t.step_mins(15);
        assert_eq!(t.preset_mins, 45);
        assert_eq!(t.remaining_secs, 45 * 60);

        t.step_mins(-100);
        assert_eq!(t.preset_mins, 5);
        assert_eq!(t.remaining_secs, 5 * 60);

        t.step_mins(200);
        assert_eq!(t.preset_mins, 120);
        assert_eq!(t.remaining_secs, 120 * 60);

        t.toggle();
        t.tick();
        t.step_mins(5); // clamped at 120, remaining must not jump
        assert_eq!(t.preset_mins, 120);
        assert_eq!(t.remaining_secs, 120 * 60 - 1);

        t.step_mins(-5);
        assert_eq!(t.preset_mins, 115);
        assert_eq!(t.remaining_secs, 115 * 60 - 1);
    }
}
