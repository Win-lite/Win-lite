//! Explorer-specific palette layered on top of `win_lite_core::theme`.

pub use win_lite_core::theme::{
    cached_custom_theme, derive_accent_colors, dwm_colors, dwm_window_config,
    is_theme_setting_change, load_shared_theme_from_path, load_shared_theme_preset,
    parse_apps_use_light_theme_dword, parse_colorization_argb, reload_custom_theme,
    save_shared_theme_preset, save_shared_theme_to_path, shared_theme_file_path, BackdropKind,
    CustomThemeConfig, DwmThemeColors, DwmWindowConfig, RgbColor, Rgba, ThemeMeta, ThemeMode,
    ThemePreset, DEFAULT_ACCENT_RGB, SQUIRCLE_N4, WINLITE_CONFIG_BROADCAST_MSG,
    WINLITE_THEME_BROADCAST_MSG,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExplorerPalette {
    pub mica_base: Rgba,
    pub nav_bg: Rgba,
    pub cmd_bg: Rgba,
    pub sidebar_bg: Rgba,
    pub content_bg: Rgba,
    pub tab_active: Rgba,
    pub pill_bg: Rgba,
    pub card_bg: Rgba,
    pub hover: Rgba,
    pub selected: Rgba,
    pub drop_fill: Rgba,
    pub hairline: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub disabled: Rgba,
    pub accent: Rgba,
    pub accent_deep: Rgba,
    pub warn: Rgba,
    pub bar_track: Rgba,
    pub scrollbar: Rgba,
    pub modal_backdrop: Rgba,
    pub modal_bg: Rgba,
    // Adaptive Liquid Glass surface, sheen, and specular rim tokens
    pub glass_top: Rgba,
    pub glass_bot: Rgba,
    pub sidebar_top: Rgba,
    pub sidebar_bot: Rgba,
    pub content_top: Rgba,
    pub content_bot: Rgba,
    pub card_top: Rgba,
    pub card_bot: Rgba,
    pub input_bg: Rgba,
    pub selected_top: Rgba,
    pub selected_bot: Rgba,
    pub sheen_top: Rgba,
    pub rim_top: Rgba,
    pub rim_mid: Rgba,
    pub rim_bot: Rgba,
    pub modal_top: Rgba,
    pub modal_bot: Rgba,
}

impl ExplorerPalette {
    pub fn from_system(mode: ThemeMode, base_accent: RgbColor) -> Self {
        Self::from_preset(ThemePreset::AdaptiveLiquidGlass, mode, base_accent)
    }

    pub fn from_preset(preset: ThemePreset, system_mode: ThemeMode, base_accent: RgbColor) -> Self {
        let mode = preset.effective_mode(system_mode);
        let (accent_rgb, deep_rgb) = derive_accent_colors(base_accent, mode);
        match preset {
            ThemePreset::AdaptiveLiquidGlass => Self::adaptive_liquid_glass(mode, accent_rgb, deep_rgb),
            ThemePreset::OriginalFluentMica => Self::original_fluent_mica(mode, accent_rgb, deep_rgb),
            ThemePreset::OledObsidian => Self::oled_obsidian(),
            ThemePreset::LinearDark => Self::linear_dark(),
            ThemePreset::VisionFrostedGlass => Self::vision_frosted_glass(mode),
            ThemePreset::CatppuccinMocha => Self::catppuccin_mocha(),
            ThemePreset::CatppuccinLatte => Self::catppuccin_latte(),
            ThemePreset::TokyoNight => Self::tokyo_night(),
            ThemePreset::Custom => Self::from_custom(&cached_custom_theme(), base_accent),
        }
    }

    fn from_custom(cfg: &CustomThemeConfig, system_accent: RgbColor) -> Self {
        let mode = cfg.effective_mode();
        let (accent_rgb, deep_rgb) =
            derive_accent_colors(cfg.resolved_accent(system_accent), mode);
        let base = RgbColor::from_hex(cfg.base_hex);
        let panel = RgbColor::from_hex(cfg.panel_hex);
        let is_opaque = cfg.backdrop == BackdropKind::None;
        let full_op = cfg.clamped_opacity();
        // Explorer paints glass_top beneath content_top/sidebar_top; split alpha when translucent.
        let layer_op = if is_opaque {
            1.0
        } else {
            (1.0 - (1.0 - full_op).sqrt()).clamp(0.10, 0.96)
        };
        let layer_bot = if is_opaque {
            1.0
        } else {
            (layer_op + 0.06).clamp(0.12, 0.98)
        };
        let side_op = if is_opaque {
            1.0
        } else {
            (layer_op * 0.78).clamp(0.08, 0.95)
        };
        let modal_op = if is_opaque { 1.0 } else { (full_op + 0.24).clamp(0.56, 0.95) };
        match mode {
            ThemeMode::Dark => {
                let dark_bot = base.blend(RgbColor::new(0, 0, 0), 0.28);
                let rim_a = if is_opaque { 0.20 } else { 0.44 };
                Self {
                    mica_base: Rgba::from_rgb(base, layer_op),
                    nav_bg: Rgba::from_rgb(panel.blend(base, 0.50), layer_op),
                    cmd_bg: Rgba::from_rgb(panel.blend(base, 0.50), layer_op),
                    sidebar_bg: Rgba::from_rgb(panel, side_op),
                    content_bg: Rgba::from_rgb(dark_bot, layer_op),
                    tab_active: Rgba::rgb_u8(255, 255, 255, 0.14),
                    pill_bg: Rgba::rgb_u8(255, 255, 255, 0.08),
                    card_bg: Rgba::from_rgb(panel, (full_op * 0.55).clamp(0.08, 0.92)),
                    hover: Rgba::rgb_u8(255, 255, 255, 0.14),
                    selected: Rgba::from_rgb(accent_rgb, 0.26),
                    drop_fill: Rgba::from_rgb(accent_rgb, 0.30),
                    hairline: Rgba::rgb_u8(255, 255, 255, 0.14),
                    text: Rgba::hex_alpha(0xF7F9FC, 0.98),
                    muted: Rgba::hex_alpha(0xCBD5E8, 0.88),
                    disabled: Rgba::rgb_u8(142, 150, 168, 0.50),
                    accent: Rgba::from_rgb(accent_rgb, 1.0),
                    accent_deep: Rgba::from_rgb(deep_rgb, 1.0),
                    warn: Rgba::hex_alpha(0xFF5F57, 1.0),
                    bar_track: Rgba::rgb_u8(255, 255, 255, 0.14),
                    scrollbar: Rgba::rgb_u8(255, 255, 255, 0.28),
                    modal_backdrop: Rgba::rgb_u8(8, 10, 15, 0.38),
                    modal_bg: Rgba::from_rgb(panel, modal_op),
                    glass_top: Rgba::from_rgb(base, layer_op),
                    glass_bot: Rgba::from_rgb(dark_bot, layer_bot),
                    sidebar_top: Rgba::from_rgb(panel, side_op),
                    sidebar_bot: Rgba::from_rgb(base, (side_op + 0.05).clamp(0.10, 0.96)),
                    content_top: Rgba::from_rgb(dark_bot, layer_op),
                    content_bot: Rgba::from_rgb(dark_bot.blend(RgbColor::new(0, 0, 0), 0.15), layer_bot),
                    card_top: Rgba::from_rgb(panel, (full_op * 0.55).clamp(0.08, 0.92)),
                    card_bot: Rgba::from_rgb(base, (full_op * 0.40).clamp(0.04, 0.88)),
                    input_bg: Rgba::from_rgb(dark_bot, (full_op * 0.72).clamp(0.20, 0.95)),
                    selected_top: Rgba::from_rgb(accent_rgb, 0.34),
                    selected_bot: Rgba::from_rgb(deep_rgb, 0.20),
                    sheen_top: Rgba::rgb_u8(255, 255, 255, if is_opaque { 0.03 } else { 0.14 }),
                    rim_top: Rgba::rgb_u8(255, 255, 255, rim_a),
                    rim_mid: Rgba::rgb_u8(255, 255, 255, 0.16),
                    rim_bot: Rgba::rgb_u8(255, 255, 255, 0.06),
                    modal_top: Rgba::from_rgb(panel, modal_op),
                    modal_bot: Rgba::from_rgb(base, (modal_op + 0.06).clamp(0.60, 1.0)),
                }
            }
            ThemeMode::Light => {
                let light_bot = base.blend(RgbColor::new(210, 220, 236), 0.35);
                Self {
                    mica_base: Rgba::from_rgb(base, layer_op),
                    nav_bg: Rgba::from_rgb(base, layer_op),
                    cmd_bg: Rgba::from_rgb(base, layer_op),
                    sidebar_bg: Rgba::from_rgb(panel, side_op),
                    content_bg: Rgba::from_rgb(RgbColor::new(255, 255, 255), layer_op),
                    tab_active: Rgba::hex_alpha(0xFFFFFF, 0.70),
                    pill_bg: Rgba::hex_alpha(0xFFFFFF, 0.42),
                    card_bg: Rgba::from_rgb(panel, (full_op * 0.65).clamp(0.18, 0.94)),
                    hover: Rgba::hex_alpha(0x141C2B, 0.08),
                    selected: Rgba::from_rgb(accent_rgb, 0.22),
                    drop_fill: Rgba::from_rgb(accent_rgb, 0.28),
                    hairline: Rgba::hex_alpha(0x141C2B, 0.14),
                    text: Rgba::hex_alpha(0x11151E, 0.97),
                    muted: Rgba::hex_alpha(0x3B4457, 0.88),
                    disabled: Rgba::rgb_u8(120, 130, 148, 0.60),
                    accent: Rgba::from_rgb(accent_rgb, 1.0),
                    accent_deep: Rgba::from_rgb(deep_rgb, 1.0),
                    warn: Rgba::hex_alpha(0xD93832, 1.0),
                    bar_track: Rgba::hex_alpha(0x141C2B, 0.12),
                    scrollbar: Rgba::hex_alpha(0x141C2B, 0.28),
                    modal_backdrop: Rgba::rgb_u8(20, 26, 38, 0.26),
                    modal_bg: Rgba::from_rgb(base, modal_op),
                    glass_top: Rgba::from_rgb(base, layer_op),
                    glass_bot: Rgba::from_rgb(light_bot, layer_bot),
                    sidebar_top: Rgba::from_rgb(panel, side_op),
                    sidebar_bot: Rgba::from_rgb(light_bot, (side_op + 0.05).clamp(0.12, 0.96)),
                    content_top: Rgba::from_rgb(RgbColor::new(255, 255, 255), layer_op),
                    content_bot: Rgba::from_rgb(base, layer_bot),
                    card_top: Rgba::hex_alpha(0xFFFFFF, (full_op * 0.65).clamp(0.28, 0.92)),
                    card_bot: Rgba::from_rgb(panel, (full_op * 0.48).clamp(0.18, 0.86)),
                    input_bg: Rgba::hex_alpha(0xFFFFFF, (full_op * 0.78).clamp(0.28, 0.95)),
                    selected_top: Rgba::from_rgb(accent_rgb, 0.26),
                    selected_bot: Rgba::from_rgb(deep_rgb, 0.16),
                    sheen_top: Rgba::hex_alpha(0xFFFFFF, if is_opaque { 0.20 } else { 0.46 }),
                    rim_top: Rgba::hex_alpha(0xFFFFFF, 0.88),
                    rim_mid: Rgba::hex_alpha(0xFFFFFF, 0.46),
                    rim_bot: Rgba::hex_alpha(0x141C2B, 0.14),
                    modal_top: Rgba::from_rgb(base, modal_op),
                    modal_bot: Rgba::from_rgb(light_bot, (modal_op + 0.06).clamp(0.60, 1.0)),
                }
            }
        }
    }

    fn adaptive_liquid_glass(mode: ThemeMode, accent_rgb: RgbColor, deep_rgb: RgbColor) -> Self {
        match mode {
            ThemeMode::Dark => Self {
                mica_base: Rgba::hex_alpha(0x0E131E, 0.22),
                nav_bg: Rgba::hex_alpha(0x141A28, 0.20),
                cmd_bg: Rgba::hex_alpha(0x141A28, 0.22),
                sidebar_bg: Rgba::hex_alpha(0x1A2233, 0.16),
                content_bg: Rgba::hex_alpha(0x0B0F18, 0.22),
                tab_active: Rgba::rgb_u8(255, 255, 255, 0.14),
                pill_bg: Rgba::rgb_u8(255, 255, 255, 0.08),
                card_bg: Rgba::rgb_u8(255, 255, 255, 0.08),
                hover: Rgba::rgb_u8(255, 255, 255, 0.14),
                selected: Rgba::from_rgb(accent_rgb, 0.26),
                drop_fill: Rgba::from_rgb(accent_rgb, 0.30),
                hairline: Rgba::rgb_u8(255, 255, 255, 0.14),
                text: Rgba::hex_alpha(0xF7F9FC, 0.98),
                muted: Rgba::hex_alpha(0xCBD5E8, 0.88),
                disabled: Rgba::rgb_u8(142, 150, 168, 0.50),
                accent: Rgba::from_rgb(accent_rgb, 1.0),
                accent_deep: Rgba::from_rgb(deep_rgb, 1.0),
                warn: Rgba::hex_alpha(0xFF5F57, 1.0),
                bar_track: Rgba::rgb_u8(255, 255, 255, 0.14),
                scrollbar: Rgba::rgb_u8(255, 255, 255, 0.28),
                modal_backdrop: Rgba::rgb_u8(8, 10, 15, 0.38),
                modal_bg: Rgba::hex_alpha(0x121826, 0.62),
                glass_top: Rgba::hex_alpha(0x0E131E, 0.22),
                glass_bot: Rgba::hex_alpha(0x080B12, 0.28),
                sidebar_top: Rgba::hex_alpha(0x1A2233, 0.16),
                sidebar_bot: Rgba::hex_alpha(0x101522, 0.22),
                content_top: Rgba::hex_alpha(0x0B0F18, 0.22),
                content_bot: Rgba::hex_alpha(0x070A11, 0.28),
                card_top: Rgba::rgb_u8(255, 255, 255, 0.10),
                card_bot: Rgba::rgb_u8(255, 255, 255, 0.04),
                input_bg: Rgba::hex_alpha(0x080B10, 0.28),
                selected_top: Rgba::from_rgb(accent_rgb, 0.34),
                selected_bot: Rgba::from_rgb(deep_rgb, 0.20),
                sheen_top: Rgba::rgb_u8(255, 255, 255, 0.14),
                rim_top: Rgba::rgb_u8(255, 255, 255, 0.46),
                rim_mid: Rgba::rgb_u8(255, 255, 255, 0.16),
                rim_bot: Rgba::rgb_u8(255, 255, 255, 0.06),
                modal_top: Rgba::hex_alpha(0x121826, 0.58),
                modal_bot: Rgba::hex_alpha(0x0B0F18, 0.68),
            },
            ThemeMode::Light => Self {
                mica_base: Rgba::hex_alpha(0xF2F7FF, 0.30),
                nav_bg: Rgba::hex_alpha(0xF8FAFE, 0.26),
                cmd_bg: Rgba::hex_alpha(0xF8FAFE, 0.28),
                sidebar_bg: Rgba::hex_alpha(0xFFFFFF, 0.24),
                content_bg: Rgba::hex_alpha(0xFFFFFF, 0.32),
                tab_active: Rgba::hex_alpha(0xFFFFFF, 0.66),
                pill_bg: Rgba::rgb_u8(255, 255, 255, 0.40),
                card_bg: Rgba::hex_alpha(0xFFFFFF, 0.40),
                hover: Rgba::hex_alpha(0xFFFFFF, 0.66),
                selected: Rgba::from_rgb(accent_rgb, 0.22),
                drop_fill: Rgba::from_rgb(accent_rgb, 0.28),
                hairline: Rgba::hex_alpha(0x141C2B, 0.13),
                text: Rgba::hex_alpha(0x11151E, 0.97),
                muted: Rgba::hex_alpha(0x3B4457, 0.88),
                disabled: Rgba::rgb_u8(120, 130, 148, 0.60),
                accent: Rgba::from_rgb(accent_rgb, 1.0),
                accent_deep: Rgba::from_rgb(deep_rgb, 1.0),
                warn: Rgba::hex_alpha(0xD93832, 1.0),
                bar_track: Rgba::hex_alpha(0x141C2B, 0.12),
                scrollbar: Rgba::hex_alpha(0x141C2B, 0.28),
                modal_backdrop: Rgba::rgb_u8(20, 26, 38, 0.26),
                modal_bg: Rgba::hex_alpha(0xF8FAFE, 0.70),
                glass_top: Rgba::hex_alpha(0xF2F7FF, 0.30),
                glass_bot: Rgba::hex_alpha(0xE4ECF8, 0.38),
                sidebar_top: Rgba::hex_alpha(0xFFFFFF, 0.24),
                sidebar_bot: Rgba::hex_alpha(0xEDF2FA, 0.30),
                content_top: Rgba::hex_alpha(0xFFFFFF, 0.32),
                content_bot: Rgba::hex_alpha(0xF4F8FF, 0.40),
                card_top: Rgba::hex_alpha(0xFFFFFF, 0.44),
                card_bot: Rgba::hex_alpha(0xF4F7FC, 0.28),
                input_bg: Rgba::hex_alpha(0xFFFFFF, 0.40),
                selected_top: Rgba::from_rgb(accent_rgb, 0.26),
                selected_bot: Rgba::from_rgb(deep_rgb, 0.16),
                sheen_top: Rgba::hex_alpha(0xFFFFFF, 0.46),
                rim_top: Rgba::hex_alpha(0xFFFFFF, 0.88),
                rim_mid: Rgba::hex_alpha(0xFFFFFF, 0.46),
                rim_bot: Rgba::hex_alpha(0x141C2B, 0.14),
                modal_top: Rgba::hex_alpha(0xF8FAFE, 0.66),
                modal_bot: Rgba::hex_alpha(0xEBF0F8, 0.74),
            },
        }
    }

    fn original_fluent_mica(mode: ThemeMode, accent_rgb: RgbColor, deep_rgb: RgbColor) -> Self {
        match mode {
            ThemeMode::Dark => {
                let rim = Rgba::rgb_u8(255, 255, 255, 0.10);
                let base = Rgba::hex_alpha(0x1C1818, 0.72);
                let nav = Rgba::hex_alpha(0x1E1B1A, 0.80);
                let side = Rgba::hex_alpha(0x221F1E, 0.72);
                let content = Rgba::hex_alpha(0x181615, 0.88);
                let card = Rgba::hex_alpha(0x2A2726, 0.86);
                let modal = Rgba::hex_alpha(0x201D1C, 0.96);
                Self {
                    mica_base: base,
                    nav_bg: nav,
                    cmd_bg: nav,
                    sidebar_bg: side,
                    content_bg: content,
                    tab_active: Rgba::hex_alpha(0x2D2928, 0.94),
                    pill_bg: Rgba::hex_alpha(0x2C2827, 0.82),
                    card_bg: card,
                    hover: Rgba::rgb_u8(255, 255, 255, 0.09),
                    selected: Rgba::from_rgb(accent_rgb, 0.25),
                    drop_fill: Rgba::from_rgb(accent_rgb, 0.28),
                    hairline: rim,
                    text: Rgba::hex_alpha(0xF5F5F5, 0.97),
                    muted: Rgba::hex_alpha(0xB8B5B2, 0.88),
                    disabled: Rgba::rgb_u8(140, 136, 134, 0.50),
                    accent: Rgba::from_rgb(accent_rgb, 1.0),
                    accent_deep: Rgba::from_rgb(deep_rgb, 1.0),
                    warn: Rgba::hex_alpha(0xF87171, 1.0),
                    bar_track: Rgba::rgb_u8(255, 255, 255, 0.12),
                    scrollbar: Rgba::rgb_u8(255, 255, 255, 0.26),
                    modal_backdrop: Rgba::rgb_u8(0, 0, 0, 0.55),
                    modal_bg: modal,
                    glass_top: base,
                    glass_bot: base,
                    sidebar_top: side,
                    sidebar_bot: side,
                    content_top: content,
                    content_bot: content,
                    card_top: card,
                    card_bot: card,
                    input_bg: Rgba::hex_alpha(0x141211, 0.90),
                    selected_top: Rgba::from_rgb(accent_rgb, 0.26),
                    selected_bot: Rgba::from_rgb(accent_rgb, 0.26),
                    sheen_top: Rgba::rgb_u8(255, 255, 255, 0.0),
                    rim_top: rim,
                    rim_mid: rim,
                    rim_bot: rim,
                    modal_top: modal,
                    modal_bot: modal,
                }
            }
            ThemeMode::Light => {
                let rim = Rgba::rgb_u8(0, 0, 0, 0.09);
                let base = Rgba::hex_alpha(0xF3F3F3, 0.78);
                let nav = Rgba::hex_alpha(0xF8F8F8, 0.86);
                let side = Rgba::hex_alpha(0xF5F5F5, 0.78);
                let content = Rgba::hex_alpha(0xFFFFFF, 0.92);
                let card = Rgba::hex_alpha(0xFFFFFF, 0.90);
                let modal = Rgba::hex_alpha(0xF9F9F9, 0.97);
                Self {
                    mica_base: base,
                    nav_bg: nav,
                    cmd_bg: nav,
                    sidebar_bg: side,
                    content_bg: content,
                    tab_active: Rgba::hex_alpha(0xFFFFFF, 0.96),
                    pill_bg: Rgba::hex_alpha(0xECECEC, 0.85),
                    card_bg: card,
                    hover: Rgba::rgb_u8(0, 0, 0, 0.055),
                    selected: Rgba::from_rgb(accent_rgb, 0.16),
                    drop_fill: Rgba::from_rgb(accent_rgb, 0.22),
                    hairline: rim,
                    text: Rgba::hex_alpha(0x1A1A1A, 0.96),
                    muted: Rgba::hex_alpha(0x5C5C5C, 0.88),
                    disabled: Rgba::rgb_u8(130, 130, 130, 0.55),
                    accent: Rgba::from_rgb(accent_rgb, 1.0),
                    accent_deep: Rgba::from_rgb(deep_rgb, 1.0),
                    warn: Rgba::hex_alpha(0xC42B1C, 1.0),
                    bar_track: Rgba::rgb_u8(0, 0, 0, 0.10),
                    scrollbar: Rgba::rgb_u8(0, 0, 0, 0.24),
                    modal_backdrop: Rgba::rgb_u8(0, 0, 0, 0.30),
                    modal_bg: modal,
                    glass_top: base,
                    glass_bot: base,
                    sidebar_top: side,
                    sidebar_bot: side,
                    content_top: content,
                    content_bot: content,
                    card_top: card,
                    card_bot: card,
                    input_bg: Rgba::hex_alpha(0xFFFFFF, 0.94),
                    selected_top: Rgba::from_rgb(accent_rgb, 0.18),
                    selected_bot: Rgba::from_rgb(accent_rgb, 0.18),
                    sheen_top: Rgba::rgb_u8(255, 255, 255, 0.0),
                    rim_top: rim,
                    rim_mid: rim,
                    rim_bot: rim,
                    modal_top: modal,
                    modal_bot: modal,
                }
            }
        }
    }

    fn oled_obsidian() -> Self {
        let accent = RgbColor::from_hex(0x38BDF8);
        let deep = RgbColor::from_hex(0x0284C7);
        let rim = Rgba::hex_alpha(0x27272A, 1.0);
        let base = Rgba::hex_alpha(0x000000, 1.0);
        let nav = Rgba::hex_alpha(0x08080A, 1.0);
        let card = Rgba::hex_alpha(0x111114, 1.0);
        let modal = Rgba::hex_alpha(0x0B0B0E, 1.0);
        Self {
            mica_base: base,
            nav_bg: nav,
            cmd_bg: nav,
            sidebar_bg: nav,
            content_bg: base,
            tab_active: Rgba::hex_alpha(0x18181D, 1.0),
            pill_bg: card,
            card_bg: card,
            hover: Rgba::hex_alpha(0x1A1A20, 1.0),
            selected: Rgba::from_rgb(accent, 0.22),
            drop_fill: Rgba::from_rgb(accent, 0.28),
            hairline: rim,
            text: Rgba::hex_alpha(0xFAFAFA, 1.0),
            muted: Rgba::hex_alpha(0xA1A1AA, 1.0),
            disabled: Rgba::hex_alpha(0x52525B, 1.0),
            accent: Rgba::from_rgb(accent, 1.0),
            accent_deep: Rgba::from_rgb(deep, 1.0),
            warn: Rgba::hex_alpha(0xEF4444, 1.0),
            bar_track: Rgba::hex_alpha(0x27272A, 1.0),
            scrollbar: Rgba::hex_alpha(0x3F3F46, 1.0),
            modal_backdrop: Rgba::rgb_u8(0, 0, 0, 0.72),
            modal_bg: modal,
            glass_top: base,
            glass_bot: base,
            sidebar_top: nav,
            sidebar_bot: nav,
            content_top: base,
            content_bot: base,
            card_top: card,
            card_bot: card,
            input_bg: Rgba::hex_alpha(0x09090B, 1.0),
            selected_top: Rgba::from_rgb(accent, 0.24),
            selected_bot: Rgba::from_rgb(accent, 0.24),
            sheen_top: Rgba::rgb_u8(255, 255, 255, 0.0),
            rim_top: rim,
            rim_mid: rim,
            rim_bot: rim,
            modal_top: modal,
            modal_bot: modal,
        }
    }

    fn linear_dark() -> Self {
        let accent = RgbColor::from_hex(0x6366F1);
        let deep = RgbColor::from_hex(0x4F46E5);
        let rim = Rgba::rgb_u8(255, 255, 255, 0.09);
        let base = Rgba::hex_alpha(0x0D1017, 1.0);
        let nav = Rgba::hex_alpha(0x11141C, 1.0);
        let card = Rgba::hex_alpha(0x171B26, 1.0);
        let modal = Rgba::hex_alpha(0x131722, 1.0);
        Self {
            mica_base: base,
            nav_bg: nav,
            cmd_bg: nav,
            sidebar_bg: nav,
            content_bg: base,
            tab_active: Rgba::hex_alpha(0x1F2536, 1.0),
            pill_bg: card,
            card_bg: card,
            hover: Rgba::hex_alpha(0x1F2536, 1.0),
            selected: Rgba::from_rgb(accent, 0.24),
            drop_fill: Rgba::from_rgb(accent, 0.30),
            hairline: rim,
            text: Rgba::hex_alpha(0xF1F5F9, 1.0),
            muted: Rgba::hex_alpha(0x94A3B8, 1.0),
            disabled: Rgba::hex_alpha(0x64748B, 0.70),
            accent: Rgba::from_rgb(accent, 1.0),
            accent_deep: Rgba::from_rgb(deep, 1.0),
            warn: Rgba::hex_alpha(0xF43F5E, 1.0),
            bar_track: Rgba::hex_alpha(0x1E2433, 1.0),
            scrollbar: Rgba::hex_alpha(0x334155, 1.0),
            modal_backdrop: Rgba::rgb_u8(6, 8, 14, 0.68),
            modal_bg: modal,
            glass_top: base,
            glass_bot: base,
            sidebar_top: nav,
            sidebar_bot: nav,
            content_top: base,
            content_bot: base,
            card_top: card,
            card_bot: card,
            input_bg: Rgba::hex_alpha(0x0A0C12, 1.0),
            selected_top: Rgba::from_rgb(accent, 0.26),
            selected_bot: Rgba::from_rgb(accent, 0.26),
            sheen_top: Rgba::rgb_u8(255, 255, 255, 0.0),
            rim_top: rim,
            rim_mid: rim,
            rim_bot: rim,
            modal_top: modal,
            modal_bot: modal,
        }
    }

    fn vision_frosted_glass(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => {
                let accent = RgbColor::from_hex(0x60A5FA);
                let deep = RgbColor::from_hex(0x2563EB);
                Self {
                    mica_base: Rgba::hex_alpha(0x1D2433, 0.30),
                    nav_bg: Rgba::hex_alpha(0x252E42, 0.38),
                    cmd_bg: Rgba::hex_alpha(0x252E42, 0.44),
                    sidebar_bg: Rgba::hex_alpha(0x2A354B, 0.34),
                    content_bg: Rgba::hex_alpha(0x141924, 0.50),
                    tab_active: Rgba::rgb_u8(255, 255, 255, 0.20),
                    pill_bg: Rgba::rgb_u8(255, 255, 255, 0.12),
                    card_bg: Rgba::rgb_u8(255, 255, 255, 0.09),
                    hover: Rgba::rgb_u8(255, 255, 255, 0.18),
                    selected: Rgba::from_rgb(accent, 0.28),
                    drop_fill: Rgba::from_rgb(accent, 0.34),
                    hairline: Rgba::rgb_u8(255, 255, 255, 0.18),
                    text: Rgba::hex_alpha(0xF8FAFC, 0.98),
                    muted: Rgba::hex_alpha(0xCBD5E1, 0.88),
                    disabled: Rgba::rgb_u8(148, 163, 184, 0.50),
                    accent: Rgba::from_rgb(accent, 1.0),
                    accent_deep: Rgba::from_rgb(deep, 1.0),
                    warn: Rgba::hex_alpha(0xFB7185, 1.0),
                    bar_track: Rgba::rgb_u8(255, 255, 255, 0.15),
                    scrollbar: Rgba::rgb_u8(255, 255, 255, 0.32),
                    modal_backdrop: Rgba::rgb_u8(10, 14, 24, 0.46),
                    modal_bg: Rgba::hex_alpha(0x1D2536, 0.72),
                    glass_top: Rgba::hex_alpha(0x283247, 0.34),
                    glass_bot: Rgba::hex_alpha(0x151B28, 0.44),
                    sidebar_top: Rgba::hex_alpha(0x2D384F, 0.36),
                    sidebar_bot: Rgba::hex_alpha(0x1B2232, 0.44),
                    content_top: Rgba::hex_alpha(0x161C28, 0.48),
                    content_bot: Rgba::hex_alpha(0x101520, 0.56),
                    card_top: Rgba::rgb_u8(255, 255, 255, 0.12),
                    card_bot: Rgba::rgb_u8(255, 255, 255, 0.05),
                    input_bg: Rgba::hex_alpha(0x0E131D, 0.36),
                    selected_top: Rgba::from_rgb(accent, 0.36),
                    selected_bot: Rgba::from_rgb(deep, 0.24),
                    sheen_top: Rgba::rgb_u8(255, 255, 255, 0.22),
                    rim_top: Rgba::rgb_u8(255, 255, 255, 0.52),
                    rim_mid: Rgba::rgb_u8(255, 255, 255, 0.20),
                    rim_bot: Rgba::rgb_u8(255, 255, 255, 0.08),
                    modal_top: Rgba::hex_alpha(0x232C3F, 0.70),
                    modal_bot: Rgba::hex_alpha(0x161C2A, 0.80),
                }
            }
            ThemeMode::Light => {
                let accent = RgbColor::from_hex(0x0A84FF);
                let deep = RgbColor::from_hex(0x0066CC);
                Self {
                    mica_base: Rgba::hex_alpha(0xFFFFFF, 0.52),
                    nav_bg: Rgba::hex_alpha(0xFFFFFF, 0.60),
                    cmd_bg: Rgba::hex_alpha(0xFFFFFF, 0.64),
                    sidebar_bg: Rgba::hex_alpha(0xFFFFFF, 0.48),
                    content_bg: Rgba::hex_alpha(0xFFFFFF, 0.66),
                    tab_active: Rgba::hex_alpha(0xFFFFFF, 0.86),
                    pill_bg: Rgba::hex_alpha(0xFFFFFF, 0.68),
                    card_bg: Rgba::hex_alpha(0xFFFFFF, 0.74),
                    hover: Rgba::hex_alpha(0xFFFFFF, 0.92),
                    selected: Rgba::from_rgb(accent, 0.20),
                    drop_fill: Rgba::from_rgb(accent, 0.26),
                    hairline: Rgba::hex_alpha(0x141C2B, 0.12),
                    text: Rgba::hex_alpha(0x0F172A, 0.96),
                    muted: Rgba::hex_alpha(0x475569, 0.88),
                    disabled: Rgba::hex_alpha(0x94A3B8, 0.60),
                    accent: Rgba::from_rgb(accent, 1.0),
                    accent_deep: Rgba::from_rgb(deep, 1.0),
                    warn: Rgba::hex_alpha(0xE11D48, 1.0),
                    bar_track: Rgba::hex_alpha(0x141C2B, 0.10),
                    scrollbar: Rgba::hex_alpha(0x141C2B, 0.26),
                    modal_backdrop: Rgba::rgb_u8(20, 28, 42, 0.30),
                    modal_bg: Rgba::hex_alpha(0xFFFFFF, 0.84),
                    glass_top: Rgba::hex_alpha(0xFFFFFF, 0.56),
                    glass_bot: Rgba::hex_alpha(0xEFF4FB, 0.64),
                    sidebar_top: Rgba::hex_alpha(0xFFFFFF, 0.52),
                    sidebar_bot: Rgba::hex_alpha(0xF1F5FC, 0.60),
                    content_top: Rgba::hex_alpha(0xFFFFFF, 0.66),
                    content_bot: Rgba::hex_alpha(0xF5F8FD, 0.72),
                    card_top: Rgba::hex_alpha(0xFFFFFF, 0.78),
                    card_bot: Rgba::hex_alpha(0xF4F7FC, 0.56),
                    input_bg: Rgba::hex_alpha(0xFFFFFF, 0.68),
                    selected_top: Rgba::from_rgb(accent, 0.24),
                    selected_bot: Rgba::from_rgb(deep, 0.15),
                    sheen_top: Rgba::hex_alpha(0xFFFFFF, 0.66),
                    rim_top: Rgba::hex_alpha(0xFFFFFF, 0.94),
                    rim_mid: Rgba::hex_alpha(0xFFFFFF, 0.52),
                    rim_bot: Rgba::hex_alpha(0x141C2B, 0.14),
                    modal_top: Rgba::hex_alpha(0xFFFFFF, 0.82),
                    modal_bot: Rgba::hex_alpha(0xF1F5FC, 0.88),
                }
            }
        }
    }

    fn catppuccin_mocha() -> Self {
        let accent = RgbColor::from_hex(0xCBA6F7);
        let deep = RgbColor::from_hex(0xB4BEFE);
        let rim = Rgba::hex_alpha(0x45475A, 0.90);
        let base = Rgba::hex_alpha(0x1E1E2E, 0.88);
        let mantle = Rgba::hex_alpha(0x181825, 0.86);
        let crust = Rgba::hex_alpha(0x11111B, 0.86);
        let surface0 = Rgba::hex_alpha(0x313244, 0.92);
        let modal = Rgba::hex_alpha(0x1E1E2E, 0.96);
        Self {
            mica_base: base,
            nav_bg: crust,
            cmd_bg: mantle,
            sidebar_bg: mantle,
            content_bg: base,
            tab_active: surface0,
            pill_bg: surface0,
            card_bg: surface0,
            hover: Rgba::hex_alpha(0x45475A, 0.94),
            selected: Rgba::from_rgb(accent, 0.24),
            drop_fill: Rgba::from_rgb(accent, 0.30),
            hairline: rim,
            text: Rgba::hex_alpha(0xCDD6F4, 1.0),
            muted: Rgba::hex_alpha(0xA6ADC8, 1.0),
            disabled: Rgba::hex_alpha(0x6C7086, 0.85),
            accent: Rgba::from_rgb(accent, 1.0),
            accent_deep: Rgba::from_rgb(deep, 1.0),
            warn: Rgba::hex_alpha(0xF38BA8, 1.0),
            bar_track: Rgba::hex_alpha(0x45475A, 0.80),
            scrollbar: Rgba::hex_alpha(0x585B70, 0.90),
            modal_backdrop: Rgba::rgb_u8(12, 12, 20, 0.62),
            modal_bg: modal,
            glass_top: base,
            glass_bot: base,
            sidebar_top: mantle,
            sidebar_bot: mantle,
            content_top: base,
            content_bot: base,
            card_top: surface0,
            card_bot: surface0,
            input_bg: crust,
            selected_top: Rgba::from_rgb(accent, 0.25),
            selected_bot: Rgba::from_rgb(accent, 0.25),
            sheen_top: Rgba::rgb_u8(255, 255, 255, 0.0),
            rim_top: rim,
            rim_mid: rim,
            rim_bot: rim,
            modal_top: modal,
            modal_bot: modal,
        }
    }

    fn catppuccin_latte() -> Self {
        let accent = RgbColor::from_hex(0x8839EF);
        let deep = RgbColor::from_hex(0x7287FD);
        let rim = Rgba::hex_alpha(0xBCC0CC, 0.85);
        let base = Rgba::hex_alpha(0xEFF1F5, 0.90);
        let mantle = Rgba::hex_alpha(0xE6E9EF, 0.88);
        let crust = Rgba::hex_alpha(0xDCE0E8, 0.88);
        let card = Rgba::hex_alpha(0xFFFFFF, 0.88);
        let modal = Rgba::hex_alpha(0xEFF1F5, 0.97);
        Self {
            mica_base: base,
            nav_bg: crust,
            cmd_bg: mantle,
            sidebar_bg: mantle,
            content_bg: base,
            tab_active: card,
            pill_bg: Rgba::hex_alpha(0xCCD0DA, 0.90),
            card_bg: card,
            hover: Rgba::hex_alpha(0xCCD0DA, 0.90),
            selected: Rgba::from_rgb(accent, 0.18),
            drop_fill: Rgba::from_rgb(accent, 0.24),
            hairline: rim,
            text: Rgba::hex_alpha(0x4C4F69, 1.0),
            muted: Rgba::hex_alpha(0x6C6F85, 1.0),
            disabled: Rgba::hex_alpha(0x9CA0B0, 0.85),
            accent: Rgba::from_rgb(accent, 1.0),
            accent_deep: Rgba::from_rgb(deep, 1.0),
            warn: Rgba::hex_alpha(0xD20F39, 1.0),
            bar_track: Rgba::hex_alpha(0xBCC0CC, 0.70),
            scrollbar: Rgba::hex_alpha(0x9CA0B0, 0.85),
            modal_backdrop: Rgba::rgb_u8(40, 44, 62, 0.30),
            modal_bg: modal,
            glass_top: base,
            glass_bot: base,
            sidebar_top: mantle,
            sidebar_bot: mantle,
            content_top: base,
            content_bot: base,
            card_top: card,
            card_bot: card,
            input_bg: card,
            selected_top: Rgba::from_rgb(accent, 0.18),
            selected_bot: Rgba::from_rgb(accent, 0.18),
            sheen_top: Rgba::rgb_u8(255, 255, 255, 0.0),
            rim_top: rim,
            rim_mid: rim,
            rim_bot: rim,
            modal_top: modal,
            modal_bot: modal,
        }
    }

    fn tokyo_night() -> Self {
        let accent = RgbColor::from_hex(0x7AA2F7);
        let deep = RgbColor::from_hex(0x3D59A1);
        let rim = Rgba::hex_alpha(0x414868, 0.72);
        let bg = Rgba::hex_alpha(0x1A1B26, 0.88);
        let bg_dark = Rgba::hex_alpha(0x16161E, 0.86);
        let card = Rgba::hex_alpha(0x24283B, 0.92);
        let modal = Rgba::hex_alpha(0x1A1B26, 0.96);
        Self {
            mica_base: bg,
            nav_bg: bg_dark,
            cmd_bg: bg_dark,
            sidebar_bg: bg_dark,
            content_bg: bg,
            tab_active: card,
            pill_bg: card,
            card_bg: card,
            hover: Rgba::hex_alpha(0x292E42, 0.95),
            selected: Rgba::from_rgb(accent, 0.25),
            drop_fill: Rgba::from_rgb(accent, 0.30),
            hairline: rim,
            text: Rgba::hex_alpha(0xC0CAF5, 1.0),
            muted: Rgba::hex_alpha(0x787C99, 1.0),
            disabled: Rgba::hex_alpha(0x565F89, 0.85),
            accent: Rgba::from_rgb(accent, 1.0),
            accent_deep: Rgba::from_rgb(deep, 1.0),
            warn: Rgba::hex_alpha(0xF7768E, 1.0),
            bar_track: Rgba::hex_alpha(0x292E42, 0.90),
            scrollbar: Rgba::hex_alpha(0x414868, 0.90),
            modal_backdrop: Rgba::rgb_u8(10, 12, 20, 0.62),
            modal_bg: modal,
            glass_top: bg,
            glass_bot: bg,
            sidebar_top: bg_dark,
            sidebar_bot: bg_dark,
            content_top: bg,
            content_bot: bg,
            card_top: card,
            card_bot: card,
            input_bg: bg_dark,
            selected_top: Rgba::from_rgb(accent, 0.26),
            selected_bot: Rgba::from_rgb(accent, 0.26),
            sheen_top: Rgba::rgb_u8(255, 255, 255, 0.0),
            rim_top: rim,
            rim_mid: rim,
            rim_bot: rim,
            modal_top: modal,
            modal_bot: modal,
        }
    }
}


#[cfg(windows)]
pub mod win {
    use super::{ExplorerPalette, ThemeMode};
    pub use win_lite_core::theme::win::{
        apply_native_menu_theme, broadcast_config_changed, broadcast_theme_changed,
        init_native_menu_theme, read_dwm_accent_color, read_system_theme_mode,
    };

    /// Reads the current system theme mode and accent color and constructs `ExplorerPalette`.
    pub fn read_system_palette() -> (ThemeMode, ExplorerPalette) {
        let mode = read_system_theme_mode();
        let accent = read_dwm_accent_color();
        (mode, ExplorerPalette::from_system(mode, accent))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_apps_use_light_theme_dword() {
        assert_eq!(parse_apps_use_light_theme_dword(Some(0)), ThemeMode::Dark);
        assert_eq!(parse_apps_use_light_theme_dword(Some(1)), ThemeMode::Light);
        assert_eq!(parse_apps_use_light_theme_dword(None), ThemeMode::Dark);
    }

    #[test]
    fn parses_dwm_colorization_argb() {
        assert_eq!(
            parse_colorization_argb(0xC400_78D4),
            RgbColor::new(0x00, 0x78, 0xD4)
        );
        assert_eq!(
            parse_colorization_argb(0xFF10_7C10),
            RgbColor::new(0x10, 0x7C, 0x10)
        );
    }

    #[test]
    fn dwm_colors_reflect_light_and_dark_modes() {
        let dark = dwm_colors(ThemeMode::Dark);
        let light = dwm_colors(ThemeMode::Light);
        assert_eq!(dark.immersive_dark, 1);
        assert_eq!(light.immersive_dark, 0);
        assert_ne!(dark.border_colorref, light.border_colorref);
        assert_eq!(dark.caption_colorref, 0xFFFF_FFFF);
        assert_eq!(light.caption_colorref, 0xFFFF_FFFF);
    }

    #[test]
    fn accent_derivation_maintains_contrast_in_both_modes() {
        let dark_base = RgbColor::from_hex(0x0078D4);
        let (dark_accent, dark_deep) = derive_accent_colors(dark_base, ThemeMode::Dark);
        assert!(dark_accent.relative_luminance() > dark_base.relative_luminance());
        assert_eq!(dark_deep, dark_base);

        let bright_base = RgbColor::from_hex(0xA6E3FF);
        let (light_accent, light_deep) = derive_accent_colors(bright_base, ThemeMode::Light);
        assert!(light_accent.relative_luminance() < bright_base.relative_luminance());
        assert!(light_deep.relative_luminance() <= light_accent.relative_luminance());
    }

    #[test]
    fn explorer_palettes_adapt_surfaces_for_light_and_dark() {
        let accent = RgbColor::from_hex(0x0078D4);
        let dark = ExplorerPalette::from_system(ThemeMode::Dark, accent);
        let light = ExplorerPalette::from_system(ThemeMode::Light, accent);

        assert!(dark.content_bg.r < 0.2 && dark.text.r > 0.8);
        assert!(light.content_bg.r > 0.9 && light.text.r < 0.2);
        assert!(dark.modal_bg.r < 0.2 && light.modal_bg.r > 0.9);
        assert!(dark.glass_top.r < 0.2 && light.glass_top.r > 0.9);
        assert!(dark.rim_top.a > dark.rim_bot.a);
        assert!(light.rim_top.a > light.rim_bot.a);
        assert!(dark.selected_top.a > dark.selected_bot.a);
    }

    #[test]
    fn squircle_lut_satisfies_superellipse_n4() {
        for &(dx, dy) in &SQUIRCLE_N4 {
            let u = 1.0 - dx;
            let v = 1.0 - dy;
            let norm = u.powi(4) + v.powi(4);
            assert!(
                (norm - 1.0).abs() < 0.015,
                "SQUIRCLE_N4 point ({dx}, {dy}) deviated from n=4 superellipse: {norm}"
            );
        }
    }

    #[test]
    fn theme_presets_have_unique_ids_and_roundtrip() {
        assert_eq!(ThemePreset::ALL.len(), 9);
        let mut seen = std::collections::HashSet::new();
        for &preset in ThemePreset::ALL {
            let id = preset.as_str();
            assert!(seen.insert(id), "duplicate preset id {id}");
            assert_eq!(ThemePreset::parse(id), preset);
            assert_eq!(preset.meta().id, id);
        }
        assert_eq!(ThemePreset::parse("unknown_theme"), ThemePreset::AdaptiveLiquidGlass);
    }

    #[test]
    fn all_presets_have_valid_contrast_and_dwm_config() {
        let accent = RgbColor::from_hex(0x0078D4);
        for &preset in ThemePreset::ALL {
            for sys_mode in [ThemeMode::Dark, ThemeMode::Light] {
                let pal = ExplorerPalette::from_preset(preset, sys_mode, accent);
                let eff = preset.effective_mode(sys_mode);
                match eff {
                    ThemeMode::Dark => {
                        assert!(
                            pal.text.r > pal.content_bg.r + 0.35,
                            "{:?} dark mode lacked contrast",
                            preset
                        );
                    }
                    ThemeMode::Light => {
                        assert!(
                            pal.content_bg.r > pal.text.r + 0.35,
                            "{:?} light mode lacked contrast",
                            preset
                        );
                    }
                }
                let dwm = dwm_window_config(preset, sys_mode);
                assert_eq!(dwm.backdrop, preset.meta().backdrop);
                let val = dwm.backdrop.dwm_system_backdrop_value();
                assert!((1..=4).contains(&val));
            }
        }
        assert_eq!(
            dwm_window_config(ThemePreset::OledObsidian, ThemeMode::Light).backdrop,
            BackdropKind::None
        );
        assert_eq!(
            dwm_window_config(ThemePreset::OriginalFluentMica, ThemeMode::Dark)
                .backdrop
                .dwm_system_backdrop_value(),
            2
        );
        assert_eq!(
            dwm_window_config(ThemePreset::CatppuccinMocha, ThemeMode::Light)
                .backdrop
                .dwm_system_backdrop_value(),
            4
        );
    }

    #[test]
    fn shared_theme_file_roundtrips() {
        let path = std::env::temp_dir().join(format!(
            "winlite_shared_theme_test_{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        save_shared_theme_to_path(&path, ThemePreset::TokyoNight).expect("save succeeds");
        assert_eq!(load_shared_theme_from_path(&path), Some(ThemePreset::TokyoNight));
        let _ = std::fs::remove_file(&path);
    }
}
