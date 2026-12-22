#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod appbar;
#[cfg(windows)]
mod bar_ui;
#[cfg(windows)]
mod d2d;
#[cfg(windows)]
mod flyouts;
#[cfg(windows)]
mod media;
#[cfg(windows)]
mod notifications;
#[cfg(windows)]
mod shell_guardian;
#[cfg(windows)]
mod sys_info;
#[cfg(windows)]
mod sys_worker;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod tray_server;
#[cfg(windows)]
mod touchpad_win;
#[cfg(windows)]
mod win_util;
#[cfg(windows)]
mod window_tracker;

#[cfg(windows)]
fn main() {
    std::panic::set_hook(Box::new(|info| {
        sys_info::restore_night_light_if_active();
        appbar::ensure_native_taskbars_restored();
        shell_guardian::resume_all();
        let log_dir = rust_taskbar::config::Config::data_dir();
        let _ = std::fs::create_dir_all(&log_dir);
        let _ = std::fs::write(log_dir.join("last_panic.log"), format!("{info}\n"));
    }));

    use rust_taskbar::calendar::build_month_grid;
    use rust_taskbar::config::{load_pinned, AppAlignment, Config};
    use rust_taskbar::layout::{BarLayout, LayoutOptions};
    use rust_taskbar::model::merge_pins_and_windows;
    use std::collections::HashSet;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let args: Vec<String> = std::env::args().collect();

    if args.iter().any(|a| a == "--restore-native") {
        sys_info::restore_night_light_if_active();
        touchpad_win::restore_native_three_finger_setting();
        shell_guardian::resume_all();
        appbar::force_restore_native_taskbars();
        return;
    }

    if args.iter().any(|a| a == "--self-test") {
        unsafe {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
        let out_path = args
            .windows(2)
            .find(|w| w[0] == "--self-test-out")
            .map(|w| w[1].clone());
        let cfg = Config::load_or_create();
        let pins = load_pinned();
        let own_pid = unsafe { GetCurrentProcessId() };
        let windows = window_tracker::enumerate_taskbar_windows(own_pid, &HashSet::new());
        let items = merge_pins_and_windows(&pins, &windows);
        let layout = BarLayout::compute(
            1920.0,
            cfg.height_px as f32,
            1.0,
            items.len(),
            LayoutOptions {
                alignment: AppAlignment::Center,
                show_task_view: cfg.show_task_view,
                show_tray_chevron: cfg.show_tray_chevron,
                show_keyboard_layout: cfg.show_keyboard_layout,
                show_clock_seconds: cfg.show_clock_seconds,
                has_battery: true,
                promoted_tray_count: 0,
                show_media_player: false,
                media_compact: false,
            },
        );
        let cal = build_month_grid(2026, 12, (2026, 12, 17));
        let audio = sys_info::query_audio();
        let wifi = sys_info::query_wifi();
        let bat = sys_info::query_battery();
        let bright = sys_info::query_brightness(windows::Win32::Foundation::HWND::default());
        let bt = sys_info::query_bluetooth_enabled();
        let airplane = sys_info::query_airplane_mode();
        let kb = sys_info::query_active_keyboard_layout();
        let (ws_mb, priv_mb) = win_util::get_memory_usage_mb();
        let report = format!(
            "RustTaskbar self-test OK\n\
             Pins: {} | Open Windows: {} | Merged Items: {} | Layout Slots: {}\n\
             Calendar Cells: {}\n\
             Audio: {}% (muted={}) | Brightness: {:?} | Wi-Fi: {} ({}) | BT: {} | Airplane: {} | Battery: {}% | KB: {}/{}\n\
             Memory: {:.2} MB WS / {:.2} MB Private\n",
            pins.len(),
            windows.len(),
            items.len(),
            layout.app_rects.len(),
            cal.len(),
            audio.volume_pct,
            audio.muted,
            bright,
            wifi.connected,
            wifi.ssid,
            bt,
            airplane,
            bat.percent,
            kb.lang_short,
            kb.region_short,
            ws_mb,
            priv_mb,
        );
        if let Some(p) = out_path {
            let _ = std::fs::write(p, &report);
        }
        print!("{report}");
        return;
    }

    let mutex_name = win_util::to_wide("Local\\RustTaskbarSingleInstanceMutex");
    let _mutex_handle = unsafe { CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr())) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return;
    }

    bar_ui::run_taskbar();
}

#[cfg(not(windows))]
fn main() {
    println!("rust-taskbar is a Windows desktop shell binary; run `cargo test --lib` on Linux or cross-compile with scripts/build.sh.");
}
