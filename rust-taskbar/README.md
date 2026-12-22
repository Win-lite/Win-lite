# Rust Taskbar (`rust-taskbar.exe`)

Ultra-lightweight native Win32 + software Direct2D + DirectWrite + DWM Acrylic replacement for the remaining Windows 11 shell components:

- **Taskbar & App Switcher:** Centered or left-aligned pinned & running apps, live `SetWinEventHook` + `DWMWA_CLOAKED` filtering, window grouping, drag-to-reorder pins, fullscreen auto-hide, and `Shell_TrayWnd` / `System_TrayWnd` / `Shell_SecondaryTrayWnd` toggling with automatic restoration on exit or panic.
- **Start Button & Win+X Menu:** Left-click toggles QuickSearch Start Menu (`WM_APP_TOGGLE_START`), right-click opens a dark Win+X Power User menu.
- **Task View & Virtual Desktops:** Window card grid with icons, click-to-focus, close `×`, and `< Prev` / `+ New Desktop` / `Next >` switching.
- **Quick Settings & Volume OSD:** 3×2 toggle tiles (Wi-Fi, Bluetooth, Power Mode, Dark/Light Theme, Audio Mixer, Settings), Core Audio volume slider & mute, DDC/CI monitor brightness slider (when supported), battery status, and scroll-wheel volume HUD.
- **Clock, Calendar & Focus Timer:** Live time/date, interactive 6×7 monthly calendar, 15m/25m/45m Focus Timer, live RAM usage, and Task Manager shortcut.
- **Keyboard Layout Switcher & Tray Overflow:** Live `ENG / US` indicator & switcher, `^` overflow flyout listing active background tray apps from `HKCU\Control Panel\NotifyIconSettings`, plus `Show Desktop` edge sliver.
- **Widgets / Shell Guardian:** Suspends `widgets.exe` / `widgetservice.exe` via `NtSuspendProcess` when enabled and resumes cleanly on exit or `--restore-native`.

## Build & Run

Cross-compile from WSL:
```bash
bash rust-taskbar/scripts/build.sh
```

Run unit tests:
```bash
cargo test --manifest-path rust-taskbar/Cargo.toml --lib
```

CLI flags on Windows:
- `--self-test` — prints pin/window/layout/audio/wifi/battery/RAM diagnostics and exits.
- `--restore-native` — immediately shows the native Windows Taskbar and resumes any suspended shell hosts.

Integrate or restore (`HKCU`-only):
```powershell
powershell -ExecutionPolicy Bypass -File .\rust-taskbar\scripts\integrate_taskbar.ps1
powershell -ExecutionPolicy Bypass -File .\rust-taskbar\scripts\integrate_taskbar.ps1 -Restore
```
