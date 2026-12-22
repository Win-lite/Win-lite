//! Taskbar-specific palette layered on top of `win_lite_core::theme`.

pub use win_lite_core::theme::{
    cached_custom_theme, derive_accent_colors, dwm_colors, dwm_window_config,
    is_theme_setting_change, load_shared_theme_from_path, load_shared_theme_preset,
    parse_apps_use_light_theme_dword, parse_colorization_argb, reload_custom_theme,
    save_shared_theme_preset, save_shared_theme_to_path, shared_theme_file_path, BackdropKind,
    CustomThemeConfig, DwmThemeColors, DwmWindowConfig, RgbColor, Rgba, ThemeMeta, ThemeMode,
    ThemePreset, DEFAULT_ACCENT_RGB, SQUIRCLE_N4, WIN11_CYAN_RGB, WINLITE_CONFIG_BROADCAST_MSG,
    WINLITE_THEME_BROADCAST_MSG,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TaskbarPalette {
    pub mode: ThemeMode,
    pub backdrop: BackdropKind,
    pub use_squircles: bool,
    pub bar_tint: Rgba,
    pub bar_hairline: Rgba,
    pub hover_tile: Rgba,
    pub active_tile: Rgba,
    pub active_tile_border: Rgba,
    pub pill_active: Rgba,
    pub pill_inactive: Rgba,
    pub pill_flash: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub accent: Rgba,
    pub accent_deep: Rgba,
    pub accent_text: Rgba,
    pub flyout_bg: Rgba,
    pub flyout_card: Rgba,
    pub flyout_card_hover: Rgba,
    pub flyout_border: Rgba,
    pub slider_track: Rgba,
    pub danger: Rgba,
    pub dwm_border_colorref: u32,
    pub bar_top: Rgba,
    pub bar_bot: Rgba,
    pub flyout_top: Rgba,
    pub flyout_bot: Rgba,
    pub card_top: Rgba,
    pub card_bot: Rgba,
    pub selected_top: Rgba,
    pub selected_bot: Rgba,
    pub sheen_top: Rgba,
    pub rim_top: Rgba,
    pub rim_mid: Rgba,
    pub rim_bot: Rgba,
}

impl TaskbarPalette {
    pub fn for_mode(mode: ThemeMode, raw_accent: RgbColor) -> Self {
        Self::from_preset(ThemePreset::AdaptiveLiquidGlass, mode, raw_accent)
    }

    pub fn from_preset(preset: ThemePreset, system_mode: ThemeMode, raw_accent: RgbColor) -> Self {
        let mode = preset.effective_mode(system_mode);
        let lum = raw_accent.relative_luminance();
        let (sys_accent_rgb, sys_deep_rgb) = match mode {
            ThemeMode::Dark => {
                let primary = if lum < 0.35 {
                    raw_accent.blend(WIN11_CYAN_RGB, 0.45)
                } else {
                    raw_accent
                };
                let deep = primary.blend(RgbColor::new(0, 0, 0), 0.25);
                (primary, deep)
            }
            ThemeMode::Light => {
                let primary = if lum > 0.55 {
                    raw_accent.blend(RgbColor::from_hex(0x005A9E), 0.5)
                } else {
                    raw_accent
                };
                let deep = primary.blend(RgbColor::new(0, 0, 0), 0.16);
                (primary, deep)
            }
        };

        let (accent_rgb, deep_rgb) = match preset {
            ThemePreset::AdaptiveLiquidGlass | ThemePreset::OriginalFluentMica => {
                (sys_accent_rgb, sys_deep_rgb)
            }
            ThemePreset::OledObsidian => (
                RgbColor::from_hex(0x38BDF8),
                RgbColor::from_hex(0x0284C7),
            ),
            ThemePreset::LinearDark => (
                RgbColor::from_hex(0x6366F1),
                RgbColor::from_hex(0x4F46E5),
            ),
            ThemePreset::VisionFrostedGlass => match mode {
                ThemeMode::Dark => (
                    RgbColor::from_hex(0x60A5FA),
                    RgbColor::from_hex(0x2563EB),
                ),
                ThemeMode::Light => (
                    RgbColor::from_hex(0x0A84FF),
                    RgbColor::from_hex(0x0066CC),
                ),
            },
            ThemePreset::CatppuccinMocha => (
                RgbColor::from_hex(0xCBA6F7),
                RgbColor::from_hex(0xB4BEFE),
            ),
            ThemePreset::CatppuccinLatte => (
                RgbColor::from_hex(0x8839EF),
                RgbColor::from_hex(0x7287FD),
            ),
            ThemePreset::TokyoNight => (
                RgbColor::from_hex(0x7AA2F7),
                RgbColor::from_hex(0x3D59A1),
            ),
            ThemePreset::Custom => {
                let c = cached_custom_theme();
                derive_accent_colors(c.resolved_accent(raw_accent), mode)
            }
        };

        let accent_text = if accent_rgb.relative_luminance() > 0.45 {
            Rgba::rgb_u8(16, 18, 22, 1.0)
        } else {
            Rgba::rgb_u8(255, 255, 255, 1.0)
        };

        let backdrop = preset.backdrop();
        let use_squircles = preset.use_squircles();

        match preset {
            ThemePreset::AdaptiveLiquidGlass => match mode {
                ThemeMode::Dark => Self {
                    mode,
                    backdrop,
                    use_squircles,
                    bar_tint: Rgba::hex_alpha(0x101520, 0.32),
                    bar_hairline: Rgba::rgb_u8(255, 255, 255, 0.22),
                    hover_tile: Rgba::rgb_u8(255, 255, 255, 0.13),
                    active_tile: Rgba::rgb_u8(255, 255, 255, 0.18),
                    active_tile_border: Rgba::rgb_u8(255, 255, 255, 0.28),
                    pill_active: Rgba::from_rgb(accent_rgb, 1.0),
                    pill_inactive: Rgba::rgb_u8(255, 255, 255, 0.50),
                    pill_flash: Rgba::hex_alpha(0xF59E0B, 1.0),
                    text: Rgba::hex_alpha(0xF7F9FC, 0.98),
                    muted: Rgba::hex_alpha(0xCBD5E8, 0.88),
                    accent: Rgba::from_rgb(accent_rgb, 1.0),
                    accent_deep: Rgba::from_rgb(deep_rgb, 1.0),
                    accent_text,
                    flyout_bg: Rgba::hex_alpha(0x121826, 0.40),
                    flyout_card: Rgba::rgb_u8(255, 255, 255, 0.09),
                    flyout_card_hover: Rgba::rgb_u8(255, 255, 255, 0.15),
                    flyout_border: Rgba::rgb_u8(255, 255, 255, 0.20),
                    slider_track: Rgba::rgb_u8(255, 255, 255, 0.26),
                    danger: Rgba::hex_alpha(0xFF453A, 0.95),
                    dwm_border_colorref: 0xFFFF_FFFE,
                    bar_top: Rgba::hex_alpha(0x161D2C, 0.30),
                    bar_bot: Rgba::hex_alpha(0x0B0F18, 0.38),
                    flyout_top: Rgba::hex_alpha(0x141B29, 0.38),
                    flyout_bot: Rgba::hex_alpha(0x0A0E17, 0.46),
                    card_top: Rgba::rgb_u8(255, 255, 255, 0.10),
                    card_bot: Rgba::rgb_u8(255, 255, 255, 0.04),
                    selected_top: Rgba::from_rgb(accent_rgb, 0.34),
                    selected_bot: Rgba::from_rgb(deep_rgb, 0.20),
                    sheen_top: Rgba::rgb_u8(255, 255, 255, 0.14),
                    rim_top: Rgba::rgb_u8(255, 255, 255, 0.46),
                    rim_mid: Rgba::rgb_u8(255, 255, 255, 0.16),
                    rim_bot: Rgba::rgb_u8(255, 255, 255, 0.06),
                },
                ThemeMode::Light => Self {
                    mode,
                    backdrop,
                    use_squircles,
                    bar_tint: Rgba::hex_alpha(0xF6F8FC, 0.46),
                    bar_hairline: Rgba::hex_alpha(0xFFFFFF, 0.80),
                    hover_tile: Rgba::hex_alpha(0xFFFFFF, 0.56),
                    active_tile: Rgba::hex_alpha(0xFFFFFF, 0.72),
                    active_tile_border: Rgba::hex_alpha(0xFFFFFF, 0.86),
                    pill_active: Rgba::from_rgb(accent_rgb, 1.0),
                    pill_inactive: Rgba::rgb_u8(0, 0, 0, 0.38),
                    pill_flash: Rgba::hex_alpha(0xD97706, 1.0),
                    text: Rgba::hex_alpha(0x11151E, 0.97),
                    muted: Rgba::hex_alpha(0x3B4457, 0.88),
                    accent: Rgba::from_rgb(accent_rgb, 1.0),
                    accent_deep: Rgba::from_rgb(deep_rgb, 1.0),
                    accent_text,
                    flyout_bg: Rgba::hex_alpha(0xF8FAFE, 0.52),
                    flyout_card: Rgba::hex_alpha(0xFFFFFF, 0.42),
                    flyout_card_hover: Rgba::hex_alpha(0xFFFFFF, 0.68),
                    flyout_border: Rgba::hex_alpha(0xFFFFFF, 0.78),
                    slider_track: Rgba::hex_alpha(0x141C2B, 0.18),
                    danger: Rgba::hex_alpha(0xD8302A, 0.95),
                    dwm_border_colorref: 0xFFFF_FFFE,
                    bar_top: Rgba::hex_alpha(0xFAFBFD, 0.44),
                    bar_bot: Rgba::hex_alpha(0xEDF2F8, 0.54),
                    flyout_top: Rgba::hex_alpha(0xF8FAFE, 0.50),
                    flyout_bot: Rgba::hex_alpha(0xEBF0F8, 0.60),
                    card_top: Rgba::hex_alpha(0xFFFFFF, 0.46),
                    card_bot: Rgba::hex_alpha(0xF4F7FC, 0.30),
                    selected_top: Rgba::from_rgb(accent_rgb, 0.26),
                    selected_bot: Rgba::from_rgb(deep_rgb, 0.16),
                    sheen_top: Rgba::hex_alpha(0xFFFFFF, 0.48),
                    rim_top: Rgba::hex_alpha(0xFFFFFF, 0.88),
                    rim_mid: Rgba::hex_alpha(0xFFFFFF, 0.46),
                    rim_bot: Rgba::hex_alpha(0x141C2B, 0.14),
                },
            },
            ThemePreset::OriginalFluentMica => match mode {
                ThemeMode::Dark => {
                    let rim = Rgba::rgb_u8(255, 255, 255, 0.12);
                    let base = Rgba::hex_alpha(0x1C1818, 0.84);
                    let card = Rgba::hex_alpha(0x2A2726, 0.88);
                    Self {
                        mode,
                        backdrop,
                        use_squircles,
                        bar_tint: base,
                        bar_hairline: rim,
                        hover_tile: Rgba::rgb_u8(255, 255, 255, 0.10),
                        active_tile: Rgba::rgb_u8(255, 255, 255, 0.14),
                        active_tile_border: Rgba::rgb_u8(255, 255, 255, 0.18),
                        pill_active: Rgba::from_rgb(accent_rgb, 1.0),
                        pill_inactive: Rgba::rgb_u8(255, 255, 255, 0.42),
                        pill_flash: Rgba::hex_alpha(0xF59E0B, 1.0),
                        text: Rgba::hex_alpha(0xF5F5F5, 0.97),
                        muted: Rgba::hex_alpha(0xB8B5B2, 0.88),
                        accent: Rgba::from_rgb(accent_rgb, 1.0),
                        accent_deep: Rgba::from_rgb(deep_rgb, 1.0),
                        accent_text,
                        flyout_bg: base,
                        flyout_card: card,
                        flyout_card_hover: Rgba::hex_alpha(0x363231, 0.92),
                        flyout_border: rim,
                        slider_track: Rgba::rgb_u8(255, 255, 255, 0.22),
                        danger: Rgba::hex_alpha(0xF87171, 0.95),
                        dwm_border_colorref: 0xFFFF_FFFE,
                        bar_top: base,
                        bar_bot: base,
                        flyout_top: base,
                        flyout_bot: base,
                        card_top: card,
                        card_bot: card,
                        selected_top: Rgba::from_rgb(accent_rgb, 0.26),
                        selected_bot: Rgba::from_rgb(accent_rgb, 0.26),
                        sheen_top: Rgba::rgb_u8(255, 255, 255, 0.0),
                        rim_top: rim,
                        rim_mid: rim,
                        rim_bot: rim,
                    }
                }
                ThemeMode::Light => {
                    let rim = Rgba::rgb_u8(0, 0, 0, 0.09);
                    let base = Rgba::hex_alpha(0xF3F3F3, 0.88);
                    let card = Rgba::hex_alpha(0xFFFFFF, 0.92);
                    Self {
                        mode,
                        backdrop,
                        use_squircles,
                        bar_tint: base,
                        bar_hairline: rim,
                        hover_tile: Rgba::rgb_u8(0, 0, 0, 0.06),
                        active_tile: Rgba::rgb_u8(0, 0, 0, 0.09),
                        active_tile_border: Rgba::rgb_u8(0, 0, 0, 0.14),
                        pill_active: Rgba::from_rgb(accent_rgb, 1.0),
                        pill_inactive: Rgba::rgb_u8(0, 0, 0, 0.34),
                        pill_flash: Rgba::hex_alpha(0xD97706, 1.0),
                        text: Rgba::hex_alpha(0x1A1A1A, 0.96),
                        muted: Rgba::hex_alpha(0x5C5C5C, 0.88),
                        accent: Rgba::from_rgb(accent_rgb, 1.0),
                        accent_deep: Rgba::from_rgb(deep_rgb, 1.0),
                        accent_text,
                        flyout_bg: base,
                        flyout_card: card,
                        flyout_card_hover: Rgba::hex_alpha(0xFFFFFF, 0.98),
                        flyout_border: rim,
                        slider_track: Rgba::rgb_u8(0, 0, 0, 0.16),
                        danger: Rgba::hex_alpha(0xC42B1C, 0.95),
                        dwm_border_colorref: 0xFFFF_FFFE,
                        bar_top: base,
                        bar_bot: base,
                        flyout_top: base,
                        flyout_bot: base,
                        card_top: card,
                        card_bot: card,
                        selected_top: Rgba::from_rgb(accent_rgb, 0.18),
                        selected_bot: Rgba::from_rgb(accent_rgb, 0.18),
                        sheen_top: Rgba::rgb_u8(255, 255, 255, 0.0),
                        rim_top: rim,
                        rim_mid: rim,
                        rim_bot: rim,
                    }
                }
            },
            ThemePreset::OledObsidian => {
                let rim = Rgba::hex_alpha(0x27272A, 1.0);
                let base = Rgba::hex_alpha(0x000000, 1.0);
                let card = Rgba::hex_alpha(0x111114, 1.0);
                Self {
                    mode,
                    backdrop,
                    use_squircles,
                    bar_tint: base,
                    bar_hairline: rim,
                    hover_tile: Rgba::hex_alpha(0x18181D, 1.0),
                    active_tile: Rgba::hex_alpha(0x202027, 1.0),
                    active_tile_border: rim,
                    pill_active: Rgba::from_rgb(accent_rgb, 1.0),
                    pill_inactive: Rgba::hex_alpha(0x52525B, 1.0),
                    pill_flash: Rgba::hex_alpha(0xF59E0B, 1.0),
                    text: Rgba::hex_alpha(0xFAFAFA, 1.0),
                    muted: Rgba::hex_alpha(0xA1A1AA, 1.0),
                    accent: Rgba::from_rgb(accent_rgb, 1.0),
                    accent_deep: Rgba::from_rgb(deep_rgb, 1.0),
                    accent_text,
                    flyout_bg: Rgba::hex_alpha(0x070709, 1.0),
                    flyout_card: card,
                    flyout_card_hover: Rgba::hex_alpha(0x1A1A20, 1.0),
                    flyout_border: rim,
                    slider_track: Rgba::hex_alpha(0x27272A, 1.0),
                    danger: Rgba::hex_alpha(0xEF4444, 1.0),
                    dwm_border_colorref: 0x002A_2727,
                    bar_top: base,
                    bar_bot: base,
                    flyout_top: Rgba::hex_alpha(0x070709, 1.0),
                    flyout_bot: Rgba::hex_alpha(0x070709, 1.0),
                    card_top: card,
                    card_bot: card,
                    selected_top: Rgba::from_rgb(accent_rgb, 0.24),
                    selected_bot: Rgba::from_rgb(accent_rgb, 0.24),
                    sheen_top: Rgba::rgb_u8(255, 255, 255, 0.0),
                    rim_top: rim,
                    rim_mid: rim,
                    rim_bot: rim,
                }
            }
            ThemePreset::LinearDark => {
                let rim = Rgba::rgb_u8(255, 255, 255, 0.09);
                let base = Rgba::hex_alpha(0x0D1017, 1.0);
                let card = Rgba::hex_alpha(0x171B26, 1.0);
                Self {
                    mode,
                    backdrop,
                    use_squircles,
                    bar_tint: base,
                    bar_hairline: rim,
                    hover_tile: Rgba::hex_alpha(0x1B202E, 1.0),
                    active_tile: Rgba::hex_alpha(0x22293B, 1.0),
                    active_tile_border: Rgba::rgb_u8(255, 255, 255, 0.14),
                    pill_active: Rgba::from_rgb(accent_rgb, 1.0),
                    pill_inactive: Rgba::hex_alpha(0x64748B, 0.80),
                    pill_flash: Rgba::hex_alpha(0xF59E0B, 1.0),
                    text: Rgba::hex_alpha(0xF1F5F9, 1.0),
                    muted: Rgba::hex_alpha(0x94A3B8, 1.0),
                    accent: Rgba::from_rgb(accent_rgb, 1.0),
                    accent_deep: Rgba::from_rgb(deep_rgb, 1.0),
                    accent_text,
                    flyout_bg: Rgba::hex_alpha(0x11141C, 1.0),
                    flyout_card: card,
                    flyout_card_hover: Rgba::hex_alpha(0x1F2536, 1.0),
                    flyout_border: rim,
                    slider_track: Rgba::hex_alpha(0x1E2433, 1.0),
                    danger: Rgba::hex_alpha(0xF43F5E, 1.0),
                    dwm_border_colorref: 0x0033_241E,
                    bar_top: base,
                    bar_bot: base,
                    flyout_top: Rgba::hex_alpha(0x11141C, 1.0),
                    flyout_bot: Rgba::hex_alpha(0x11141C, 1.0),
                    card_top: card,
                    card_bot: card,
                    selected_top: Rgba::from_rgb(accent_rgb, 0.26),
                    selected_bot: Rgba::from_rgb(accent_rgb, 0.26),
                    sheen_top: Rgba::rgb_u8(255, 255, 255, 0.0),
                    rim_top: rim,
                    rim_mid: rim,
                    rim_bot: rim,
                }
            }
            ThemePreset::VisionFrostedGlass => match mode {
                ThemeMode::Dark => Self {
                    mode,
                    backdrop,
                    use_squircles,
                    bar_tint: Rgba::hex_alpha(0x1E2638, 0.28),
                    bar_hairline: Rgba::rgb_u8(255, 255, 255, 0.24),
                    hover_tile: Rgba::rgb_u8(255, 255, 255, 0.16),
                    active_tile: Rgba::rgb_u8(255, 255, 255, 0.22),
                    active_tile_border: Rgba::rgb_u8(255, 255, 255, 0.34),
                    pill_active: Rgba::from_rgb(accent_rgb, 1.0),
                    pill_inactive: Rgba::rgb_u8(255, 255, 255, 0.52),
                    pill_flash: Rgba::hex_alpha(0xF59E0B, 1.0),
                    text: Rgba::hex_alpha(0xF8FAFC, 0.98),
                    muted: Rgba::hex_alpha(0xCBD5E1, 0.90),
                    accent: Rgba::from_rgb(accent_rgb, 1.0),
                    accent_deep: Rgba::from_rgb(deep_rgb, 1.0),
                    accent_text,
                    flyout_bg: Rgba::hex_alpha(0x1E2638, 0.30),
                    flyout_card: Rgba::rgb_u8(255, 255, 255, 0.10),
                    flyout_card_hover: Rgba::rgb_u8(255, 255, 255, 0.19),
                    flyout_border: Rgba::rgb_u8(255, 255, 255, 0.24),
                    slider_track: Rgba::rgb_u8(255, 255, 255, 0.28),
                    danger: Rgba::hex_alpha(0xFB7185, 1.0),
                    dwm_border_colorref: 0xFFFF_FFFE,
                    bar_top: Rgba::hex_alpha(0x222C40, 0.28),
                    bar_bot: Rgba::hex_alpha(0x141A26, 0.38),
                    flyout_top: Rgba::hex_alpha(0x222C40, 0.28),
                    flyout_bot: Rgba::hex_alpha(0x141A26, 0.38),
                    card_top: Rgba::rgb_u8(255, 255, 255, 0.13),
                    card_bot: Rgba::rgb_u8(255, 255, 255, 0.05),
                    selected_top: Rgba::from_rgb(accent_rgb, 0.36),
                    selected_bot: Rgba::from_rgb(deep_rgb, 0.24),
                    sheen_top: Rgba::rgb_u8(255, 255, 255, 0.24),
                    rim_top: Rgba::rgb_u8(255, 255, 255, 0.56),
                    rim_mid: Rgba::rgb_u8(255, 255, 255, 0.22),
                    rim_bot: Rgba::rgb_u8(255, 255, 255, 0.08),
                },
                ThemeMode::Light => Self {
                    mode,
                    backdrop,
                    use_squircles,
                    bar_tint: Rgba::hex_alpha(0xFFFFFF, 0.50),
                    bar_hairline: Rgba::hex_alpha(0xFFFFFF, 0.88),
                    hover_tile: Rgba::hex_alpha(0xFFFFFF, 0.72),
                    active_tile: Rgba::hex_alpha(0xFFFFFF, 0.86),
                    active_tile_border: Rgba::hex_alpha(0xFFFFFF, 0.94),
                    pill_active: Rgba::from_rgb(accent_rgb, 1.0),
                    pill_inactive: Rgba::rgb_u8(0, 0, 0, 0.36),
                    pill_flash: Rgba::hex_alpha(0xD97706, 1.0),
                    text: Rgba::hex_alpha(0x0F172A, 0.96),
                    muted: Rgba::hex_alpha(0x475569, 0.88),
                    accent: Rgba::from_rgb(accent_rgb, 1.0),
                    accent_deep: Rgba::from_rgb(deep_rgb, 1.0),
                    accent_text,
                    flyout_bg: Rgba::hex_alpha(0xFFFFFF, 0.52),
                    flyout_card: Rgba::hex_alpha(0xFFFFFF, 0.64),
                    flyout_card_hover: Rgba::hex_alpha(0xFFFFFF, 0.88),
                    flyout_border: Rgba::hex_alpha(0xFFFFFF, 0.86),
                    slider_track: Rgba::hex_alpha(0x141C2B, 0.16),
                    danger: Rgba::hex_alpha(0xE11D48, 1.0),
                    dwm_border_colorref: 0xFFFF_FFFE,
                    bar_top: Rgba::hex_alpha(0xFFFFFF, 0.50),
                    bar_bot: Rgba::hex_alpha(0xEEF4FC, 0.60),
                    flyout_top: Rgba::hex_alpha(0xFFFFFF, 0.50),
                    flyout_bot: Rgba::hex_alpha(0xEEF4FC, 0.60),
                    card_top: Rgba::hex_alpha(0xFFFFFF, 0.72),
                    card_bot: Rgba::hex_alpha(0xF4F7FC, 0.50),
                    selected_top: Rgba::from_rgb(accent_rgb, 0.24),
                    selected_bot: Rgba::from_rgb(deep_rgb, 0.15),
                    sheen_top: Rgba::hex_alpha(0xFFFFFF, 0.68),
                    rim_top: Rgba::hex_alpha(0xFFFFFF, 0.95),
                    rim_mid: Rgba::hex_alpha(0xFFFFFF, 0.54),
                    rim_bot: Rgba::hex_alpha(0x141C2B, 0.14),
                },
            },
            ThemePreset::CatppuccinMocha => {
                let rim = Rgba::hex_alpha(0x45475A, 0.92);
                let base = Rgba::hex_alpha(0x1E1E2E, 0.88);
                let surface0 = Rgba::hex_alpha(0x313244, 0.92);
                Self {
                    mode,
                    backdrop,
                    use_squircles,
                    bar_tint: base,
                    bar_hairline: rim,
                    hover_tile: surface0,
                    active_tile: Rgba::hex_alpha(0x45475A, 0.94),
                    active_tile_border: Rgba::hex_alpha(0x585B70, 0.96),
                    pill_active: Rgba::from_rgb(accent_rgb, 1.0),
                    pill_inactive: Rgba::hex_alpha(0x6C7086, 0.90),
                    pill_flash: Rgba::hex_alpha(0xFAB387, 1.0),
                    text: Rgba::hex_alpha(0xCDD6F4, 1.0),
                    muted: Rgba::hex_alpha(0xA6ADC8, 1.0),
                    accent: Rgba::from_rgb(accent_rgb, 1.0),
                    accent_deep: Rgba::from_rgb(deep_rgb, 1.0),
                    accent_text,
                    flyout_bg: base,
                    flyout_card: surface0,
                    flyout_card_hover: Rgba::hex_alpha(0x45475A, 0.94),
                    flyout_border: rim,
                    slider_track: Rgba::hex_alpha(0x45475A, 0.90),
                    danger: Rgba::hex_alpha(0xF38BA8, 1.0),
                    dwm_border_colorref: 0xFFFF_FFFE,
                    bar_top: base,
                    bar_bot: base,
                    flyout_top: base,
                    flyout_bot: base,
                    card_top: surface0,
                    card_bot: surface0,
                    selected_top: Rgba::from_rgb(accent_rgb, 0.25),
                    selected_bot: Rgba::from_rgb(accent_rgb, 0.25),
                    sheen_top: Rgba::rgb_u8(255, 255, 255, 0.0),
                    rim_top: rim,
                    rim_mid: rim,
                    rim_bot: rim,
                }
            }
            ThemePreset::CatppuccinLatte => {
                let rim = Rgba::hex_alpha(0xBCC0CC, 0.85);
                let base = Rgba::hex_alpha(0xEFF1F5, 0.90);
                let card = Rgba::hex_alpha(0xFFFFFF, 0.88);
                Self {
                    mode,
                    backdrop,
                    use_squircles,
                    bar_tint: base,
                    bar_hairline: rim,
                    hover_tile: Rgba::hex_alpha(0xCCD0DA, 0.90),
                    active_tile: card,
                    active_tile_border: rim,
                    pill_active: Rgba::from_rgb(accent_rgb, 1.0),
                    pill_inactive: Rgba::hex_alpha(0x9CA0B0, 0.90),
                    pill_flash: Rgba::hex_alpha(0xFE640B, 1.0),
                    text: Rgba::hex_alpha(0x4C4F69, 1.0),
                    muted: Rgba::hex_alpha(0x6C6F85, 1.0),
                    accent: Rgba::from_rgb(accent_rgb, 1.0),
                    accent_deep: Rgba::from_rgb(deep_rgb, 1.0),
                    accent_text,
                    flyout_bg: base,
                    flyout_card: card,
                    flyout_card_hover: Rgba::hex_alpha(0xCCD0DA, 0.90),
                    flyout_border: rim,
                    slider_track: Rgba::hex_alpha(0xBCC0CC, 0.80),
                    danger: Rgba::hex_alpha(0xD20F39, 1.0),
                    dwm_border_colorref: 0xFFFF_FFFE,
                    bar_top: base,
                    bar_bot: base,
                    flyout_top: base,
                    flyout_bot: base,
                    card_top: card,
                    card_bot: card,
                    selected_top: Rgba::from_rgb(accent_rgb, 0.18),
                    selected_bot: Rgba::from_rgb(accent_rgb, 0.18),
                    sheen_top: Rgba::rgb_u8(255, 255, 255, 0.0),
                    rim_top: rim,
                    rim_mid: rim,
                    rim_bot: rim,
                }
            }
            ThemePreset::TokyoNight => {
                let rim = Rgba::hex_alpha(0x414868, 0.78);
                let bg = Rgba::hex_alpha(0x1A1B26, 0.88);
                let card = Rgba::hex_alpha(0x24283B, 0.92);
                Self {
                    mode,
                    backdrop,
                    use_squircles,
                    bar_tint: bg,
                    bar_hairline: rim,
                    hover_tile: card,
                    active_tile: Rgba::hex_alpha(0x292E42, 0.95),
                    active_tile_border: rim,
                    pill_active: Rgba::from_rgb(accent_rgb, 1.0),
                    pill_inactive: Rgba::hex_alpha(0x565F89, 0.90),
                    pill_flash: Rgba::hex_alpha(0xE0AF68, 1.0),
                    text: Rgba::hex_alpha(0xC0CAF5, 1.0),
                    muted: Rgba::hex_alpha(0x787C99, 1.0),
                    accent: Rgba::from_rgb(accent_rgb, 1.0),
                    accent_deep: Rgba::from_rgb(deep_rgb, 1.0),
                    accent_text,
                    flyout_bg: bg,
                    flyout_card: card,
                    flyout_card_hover: Rgba::hex_alpha(0x292E42, 0.95),
                    flyout_border: rim,
                    slider_track: Rgba::hex_alpha(0x292E42, 0.90),
                    danger: Rgba::hex_alpha(0xF7768E, 1.0),
                    dwm_border_colorref: 0xFFFF_FFFE,
                    bar_top: bg,
                    bar_bot: bg,
                    flyout_top: bg,
                    flyout_bot: bg,
                    card_top: card,
                    card_bot: card,
                    selected_top: Rgba::from_rgb(accent_rgb, 0.26),
                    selected_bot: Rgba::from_rgb(accent_rgb, 0.26),
                    sheen_top: Rgba::rgb_u8(255, 255, 255, 0.0),
                    rim_top: rim,
                    rim_mid: rim,
                    rim_bot: rim,
                }
            }
            ThemePreset::Custom => {
                let c = cached_custom_theme();
                let base = RgbColor::from_hex(c.base_hex);
                let panel = RgbColor::from_hex(c.panel_hex);
                let op = c.clamped_opacity();
                let bot_op = (op + 0.08).clamp(0.10, 1.0);
                let is_opaque = c.backdrop == BackdropKind::None;
                match mode {
                    ThemeMode::Dark => {
                        let dark_bot = base.blend(RgbColor::new(0, 0, 0), 0.25);
                        let rim_a = if is_opaque { 0.20 } else { 0.44 };
                        Self {
                            mode,
                            backdrop,
                            use_squircles,
                            bar_tint: Rgba::from_rgb(base, op),
                            bar_hairline: Rgba::rgb_u8(255, 255, 255, 0.22),
                            hover_tile: Rgba::rgb_u8(255, 255, 255, 0.13),
                            active_tile: Rgba::rgb_u8(255, 255, 255, 0.18),
                            active_tile_border: Rgba::rgb_u8(255, 255, 255, 0.28),
                            pill_active: Rgba::from_rgb(accent_rgb, 1.0),
                            pill_inactive: Rgba::rgb_u8(255, 255, 255, 0.50),
                            pill_flash: Rgba::hex_alpha(0xF59E0B, 1.0),
                            text: Rgba::hex_alpha(0xF7F9FC, 0.98),
                            muted: Rgba::hex_alpha(0xCBD5E8, 0.88),
                            accent: Rgba::from_rgb(accent_rgb, 1.0),
                            accent_deep: Rgba::from_rgb(deep_rgb, 1.0),
                            accent_text,
                            flyout_bg: Rgba::from_rgb(panel, bot_op),
                            flyout_card: Rgba::rgb_u8(255, 255, 255, 0.09),
                            flyout_card_hover: Rgba::rgb_u8(255, 255, 255, 0.15),
                            flyout_border: Rgba::rgb_u8(255, 255, 255, 0.20),
                            slider_track: Rgba::rgb_u8(255, 255, 255, 0.26),
                            danger: Rgba::hex_alpha(0xFF453A, 0.95),
                            dwm_border_colorref: 0xFFFF_FFFE,
                            bar_top: Rgba::from_rgb(base, op),
                            bar_bot: Rgba::from_rgb(dark_bot, bot_op),
                            flyout_top: Rgba::from_rgb(panel.blend(base, 0.45), bot_op),
                            flyout_bot: Rgba::from_rgb(dark_bot, (bot_op + 0.08).clamp(0.20, 1.0)),
                            card_top: Rgba::rgb_u8(255, 255, 255, 0.10),
                            card_bot: Rgba::rgb_u8(255, 255, 255, 0.04),
                            selected_top: Rgba::from_rgb(accent_rgb, 0.34),
                            selected_bot: Rgba::from_rgb(deep_rgb, 0.20),
                            sheen_top: Rgba::rgb_u8(255, 255, 255, if is_opaque { 0.04 } else { 0.14 }),
                            rim_top: Rgba::rgb_u8(255, 255, 255, rim_a),
                            rim_mid: Rgba::rgb_u8(255, 255, 255, 0.16),
                            rim_bot: Rgba::rgb_u8(255, 255, 255, 0.06),
                        }
                    }
                    ThemeMode::Light => {
                        let light_bot = base.blend(RgbColor::new(210, 220, 236), 0.35);
                        Self {
                            mode,
                            backdrop,
                            use_squircles,
                            bar_tint: Rgba::from_rgb(base, op),
                            bar_hairline: Rgba::hex_alpha(0xFFFFFF, 0.80),
                            hover_tile: Rgba::hex_alpha(0xFFFFFF, 0.56),
                            active_tile: Rgba::hex_alpha(0xFFFFFF, 0.72),
                            active_tile_border: Rgba::hex_alpha(0xFFFFFF, 0.86),
                            pill_active: Rgba::from_rgb(accent_rgb, 1.0),
                            pill_inactive: Rgba::rgb_u8(0, 0, 0, 0.38),
                            pill_flash: Rgba::hex_alpha(0xD97706, 1.0),
                            text: Rgba::hex_alpha(0x11151E, 0.97),
                            muted: Rgba::hex_alpha(0x3B4457, 0.88),
                            accent: Rgba::from_rgb(accent_rgb, 1.0),
                            accent_deep: Rgba::from_rgb(deep_rgb, 1.0),
                            accent_text,
                            flyout_bg: Rgba::from_rgb(panel, bot_op),
                            flyout_card: Rgba::hex_alpha(0xFFFFFF, 0.44),
                            flyout_card_hover: Rgba::hex_alpha(0xFFFFFF, 0.68),
                            flyout_border: Rgba::hex_alpha(0xFFFFFF, 0.78),
                            slider_track: Rgba::hex_alpha(0x141C2B, 0.18),
                            danger: Rgba::hex_alpha(0xD8302A, 0.95),
                            dwm_border_colorref: 0xFFFF_FFFE,
                            bar_top: Rgba::from_rgb(base, op),
                            bar_bot: Rgba::from_rgb(light_bot, bot_op),
                            flyout_top: Rgba::from_rgb(base, bot_op),
                            flyout_bot: Rgba::from_rgb(light_bot, (bot_op + 0.08).clamp(0.24, 1.0)),
                            card_top: Rgba::hex_alpha(0xFFFFFF, 0.46),
                            card_bot: Rgba::hex_alpha(0xF4F7FC, 0.30),
                            selected_top: Rgba::from_rgb(accent_rgb, 0.26),
                            selected_bot: Rgba::from_rgb(deep_rgb, 0.16),
                            sheen_top: Rgba::hex_alpha(0xFFFFFF, if is_opaque { 0.20 } else { 0.48 }),
                            rim_top: Rgba::hex_alpha(0xFFFFFF, 0.88),
                            rim_mid: Rgba::hex_alpha(0xFFFFFF, 0.46),
                            rim_bot: Rgba::hex_alpha(0x141C2B, 0.14),
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_theme_mode_dword() {
        assert_eq!(parse_apps_use_light_theme_dword(None), ThemeMode::Dark);
        assert_eq!(parse_apps_use_light_theme_dword(Some(0)), ThemeMode::Dark);
        assert_eq!(parse_apps_use_light_theme_dword(Some(1)), ThemeMode::Light);
    }

    #[test]
    fn parses_colorization_argb() {
        assert_eq!(
            parse_colorization_argb(0xC4_12_34_56),
            RgbColor::new(0x12, 0x34, 0x56)
        );
    }

    #[test]
    fn dark_and_light_palettes_have_distinct_contrast() {
        let dark = TaskbarPalette::for_mode(ThemeMode::Dark, DEFAULT_ACCENT_RGB);
        let light = TaskbarPalette::for_mode(ThemeMode::Light, DEFAULT_ACCENT_RGB);
        assert!(dark.bar_tint.r < 0.25);
        assert!(dark.text.r > 0.85);
        assert!(light.bar_tint.r > 0.85);
        assert!(light.text.r < 0.20);
    }

    #[test]
    fn extreme_accents_remain_legible_in_dark_and_light() {
        let dark_pal = TaskbarPalette::for_mode(ThemeMode::Dark, RgbColor::new(0, 0, 0));
        let light_pal = TaskbarPalette::for_mode(ThemeMode::Light, RgbColor::new(255, 255, 255));
        assert!(dark_pal.accent.b > 0.35);
        assert!(light_pal.accent.b < 0.90);
        assert!(dark_pal.rim_top.a > dark_pal.rim_bot.a);
        assert!(light_pal.rim_top.a > light_pal.rim_bot.a);
    }

    #[test]
    fn squircle_lut_satisfies_superellipse_n4() {
        for &(dx, dy) in &SQUIRCLE_N4 {
            let u = 1.0 - dx;
            let v = 1.0 - dy;
            let norm = u.powi(4) + v.powi(4);
            assert!(
                (norm - 1.0).abs() < 0.015,
                "SQUIRCLE_N4 point ({dx}, {dy}) deviated: {norm}"
            );
        }
    }

    #[test]
    fn all_presets_roundtrip_and_maintain_contrast() {
        assert_eq!(ThemePreset::ALL.len(), 9);
        for &preset in ThemePreset::ALL {
            assert_eq!(ThemePreset::parse(preset.as_str()), preset);
            for sys_mode in [ThemeMode::Dark, ThemeMode::Light] {
                let pal = TaskbarPalette::from_preset(preset, sys_mode, DEFAULT_ACCENT_RGB);
                assert_eq!(pal.backdrop, preset.backdrop());
                match preset.effective_mode(sys_mode) {
                    ThemeMode::Dark => assert!(pal.text.r > pal.bar_top.r + 0.35),
                    ThemeMode::Light => assert!(pal.bar_top.r > pal.text.r + 0.35),
                }
            }
        }
    }

    #[test]
    fn shared_theme_file_roundtrips_all_presets() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir()
            .join(format!("rust-taskbar-theme-{nanos}"))
            .join("theme.json");
        for &preset in ThemePreset::ALL {
            save_shared_theme_to_path(&path, preset).expect("save succeeds");
            assert_eq!(load_shared_theme_from_path(&path), Some(preset));
        }
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
