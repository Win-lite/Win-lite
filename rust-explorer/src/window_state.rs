use crate::theme::ThemePreset;
use std::path::{Path, PathBuf};

pub const DEFAULT_WIDTH: i32 = 1080;
pub const DEFAULT_HEIGHT: i32 = 690;
pub const MIN_WIDTH: i32 = 480;
pub const MIN_HEIGHT: i32 = 320;
pub const MIN_ZOOM: f32 = 0.75;
pub const MAX_ZOOM: f32 = 1.75;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowState {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
    pub zoom_scale: f32,
    pub theme: ThemePreset,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            left: 0,
            top: 0,
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            maximized: false,
            zoom_scale: 1.0,
            theme: ThemePreset::default(),
        }
    }
}

impl WindowState {
    pub fn clamp_to_work_area(
        self,
        work_left: i32,
        work_top: i32,
        work_right: i32,
        work_bottom: i32,
    ) -> Self {
        let max_w = (work_right - work_left).max(MIN_WIDTH);
        let max_h = (work_bottom - work_top).max(MIN_HEIGHT);
        let width = self.width.clamp(MIN_WIDTH, max_w);
        let height = self.height.clamp(MIN_HEIGHT, max_h);

        let mut left = self.left;
        if left + width < work_left + 80 || left > work_right - 80 {
            left = left.clamp(work_left, (work_right - width).max(work_left));
        }

        let mut top = self.top;
        if top < work_top || top > work_bottom - 60 {
            top = top.clamp(work_top, (work_bottom - height).max(work_top));
        }

        let zoom_scale = if self.zoom_scale.is_finite() {
            self.zoom_scale.clamp(MIN_ZOOM, MAX_ZOOM)
        } else {
            1.0
        };

        Self {
            left,
            top,
            width,
            height,
            maximized: self.maximized,
            zoom_scale,
            theme: self.theme,
        }
    }

    pub fn to_json(&self) -> String {
        let zoom = if self.zoom_scale.is_finite() {
            self.zoom_scale.clamp(MIN_ZOOM, MAX_ZOOM)
        } else {
            1.0
        };
        format!(
            "{{\n  \"left\": {},\n  \"top\": {},\n  \"width\": {},\n  \"height\": {},\n  \"maximized\": {},\n  \"zoom_scale\": {:.2},\n  \"theme\": \"{}\"\n}}\n",
            self.left, self.top, self.width, self.height, self.maximized, zoom, self.theme.as_str()
        )
    }

    pub fn from_json(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if !trimmed.starts_with('{') || !trimmed.ends_with('}') {
            return None;
        }
        let body = &trimmed[1..trimmed.len() - 1];

        let mut left: Option<i32> = None;
        let mut top: Option<i32> = None;
        let mut width: Option<i32> = None;
        let mut height: Option<i32> = None;
        let mut maximized: Option<bool> = None;
        let mut zoom_scale: Option<f32> = None;
        let mut theme: Option<ThemePreset> = None;

        for pair in body.split(',') {
            let pair = pair.trim();
            if pair.is_empty() {
                continue;
            }
            let (k_raw, v_raw) = pair.split_once(':')?;
            let key = k_raw.trim().strip_prefix('"')?.strip_suffix('"')?;
            let val = v_raw.trim();

            match key {
                "left" => left = Some(val.parse::<i32>().ok()?),
                "top" => top = Some(val.parse::<i32>().ok()?),
                "width" => width = Some(val.parse::<i32>().ok()?),
                "height" => height = Some(val.parse::<i32>().ok()?),
                "maximized" => {
                    maximized = Some(match val {
                        "true" => true,
                        "false" => false,
                        _ => return None,
                    });
                }
                "zoom_scale" => {
                    let z = val.parse::<f32>().ok()?;
                    if !z.is_finite() {
                        return None;
                    }
                    zoom_scale = Some(z.clamp(MIN_ZOOM, MAX_ZOOM));
                }
                "theme" => {
                    if let Some(id) = val.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
                        theme = Some(ThemePreset::parse(id));
                    }
                }
                _ => {}
            }
        }

        let w = width?;
        let h = height?;
        if w <= 0 || h <= 0 {
            return None;
        }

        Some(Self {
            left: left?,
            top: top?,
            width: w,
            height: h,
            maximized: maximized.unwrap_or(false),
            zoom_scale: zoom_scale.unwrap_or(1.0),
            theme: theme.unwrap_or_default(),
        })
    }
}

pub fn window_state_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|base| base.join("RustExplorer").join("window.json"))
}

pub fn load_from_path(path: &Path) -> Option<WindowState> {
    let raw = std::fs::read_to_string(path).ok()?;
    WindowState::from_json(&raw)
}

pub fn save_to_path(path: &Path, state: &WindowState) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = state.to_json();
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, json.as_bytes()).is_ok() {
        if std::fs::rename(&tmp, path).is_ok() {
            return Ok(());
        }
        let _ = std::fs::remove_file(&tmp);
    }
    std::fs::write(path, json.as_bytes())
}

pub fn load_window_state() -> Option<WindowState> {
    window_state_path().and_then(|p| load_from_path(&p))
}

pub fn save_window_state(state: &WindowState) {
    if let Some(path) = window_state_path() {
        let _ = save_to_path(&path, state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_roundtrip() {
        let ws = WindowState {
            left: -120,
            top: 48,
            width: 1280,
            height: 820,
            maximized: true,
            zoom_scale: 1.25,
            theme: ThemePreset::TokyoNight,
        };
        let encoded = ws.to_json();
        let decoded = WindowState::from_json(&encoded).expect("valid json");
        assert_eq!(decoded, ws);
    }

    #[test]
    fn missing_zoom_and_theme_default() {
        let raw = r#"{"left":100,"top":120,"width":900,"height":600,"maximized":false}"#;
        let decoded = WindowState::from_json(raw).expect("valid json without zoom/theme");
        assert_eq!(decoded.zoom_scale, 1.0);
        assert_eq!(decoded.theme, ThemePreset::AdaptiveLiquidGlass);
        assert_eq!(decoded.width, 900);
        assert!(!decoded.maximized);
    }

    #[test]
    fn malformed_json_rejected() {
        assert!(WindowState::from_json("").is_none());
        assert!(WindowState::from_json("not json").is_none());
        assert!(WindowState::from_json(r#"{"left":10,"top":20}"#).is_none());
        assert!(WindowState::from_json(r#"{"left":10,"top":20,"width":0,"height":400}"#).is_none());
        assert!(WindowState::from_json(r#"{"left":10,"top":20,"width":800,"height":-5}"#).is_none());
        assert!(WindowState::from_json(r#"{"left":10,"top":20,"width":800,"height":500,"maximized":123}"#).is_none());
    }

    #[test]
    fn clamp_to_work_area_handles_offscreen_and_limits() {
        let ws = WindowState {
            left: 5000,
            top: -400,
            width: 200,
            height: 4000,
            maximized: false,
            zoom_scale: 4.0,
            theme: ThemePreset::CatppuccinMocha,
        };
        let clamped = ws.clamp_to_work_area(0, 0, 1920, 1040);
        assert_eq!(clamped.width, MIN_WIDTH);
        assert_eq!(clamped.height, 1040);
        assert_eq!(clamped.left, 1920 - MIN_WIDTH);
        assert_eq!(clamped.top, 0);
        assert_eq!(clamped.zoom_scale, MAX_ZOOM);
        assert_eq!(clamped.theme, ThemePreset::CatppuccinMocha);

        let too_left = WindowState {
            left: -2000,
            top: 9000,
            width: 1000,
            height: 700,
            maximized: true,
            zoom_scale: f32::NAN,
            theme: ThemePreset::OledObsidian,
        }
        .clamp_to_work_area(0, 0, 1920, 1040);
        assert_eq!(too_left.left, 0);
        assert_eq!(too_left.top, 1040 - 700);
        assert_eq!(too_left.zoom_scale, 1.0);
        assert!(too_left.maximized);
        assert_eq!(too_left.theme, ThemePreset::OledObsidian);
    }

    #[test]
    fn file_save_and_load_roundtrip() {
        let path = std::env::temp_dir().join(format!(
            "rust_explorer_window_state_test_{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let ws = WindowState {
            left: 240,
            top: 110,
            width: 1320,
            height: 780,
            maximized: false,
            zoom_scale: 1.15,
            theme: ThemePreset::LinearDark,
        };
        save_to_path(&path, &ws).expect("save succeeds");
        let loaded = load_from_path(&path).expect("load succeeds");
        assert_eq!(loaded, ws);
        let _ = std::fs::remove_file(&path);
    }
}
