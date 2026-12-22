# Win-Lite

Lightweight native Rust replacements for the heaviest Windows 11 shell surfaces — Start Menu, Search, File Explorer, Taskbar, and flyouts — built with Win32, Direct2D/DirectWrite, and DWM backdrops.

![Win-Lite desktop showing Tokyo Night Settings and Rust Taskbar with Lofi Radio](docs/screenshots/desktop-hero.jpg)

## Install

[View all releases](../../releases)

| Platform | Download | Run |
|----------|----------|-----|
| **Windows x64** | [WinLite-x64.7z](../../releases) | Run installer → launch Win-Lite |

- Installs per-user under `%LOCALAPPDATA%\WinLite` (**no admin rights required**).
- During setup, pick the components you want, whether to start with Windows, and optional Desktop shortcuts.
- Uninstall anytime from **Windows Settings → Installed apps → Win-Lite** or the Start Menu **Uninstall Win-Lite** shortcut to restore stock Windows defaults.

## What's Included

- **QuickSearch & Start Menu** — Instant Spotlight launcher (`Alt+Space`), Start Menu (`Win`), built-in calculator, unit conversions, settings palette, and folder-scoped search.
- **Rust Explorer** — Tabbed native File Explorer (`Win+E`) with dual-pane mode, native shell context menus, archive extract/compress, WSL browsing, and OLE drag-and-drop.
- **Rust Taskbar** — Minimal taskbar with smooth Quick Settings, Notification Center, collapsible Calendar & Focus bar, system tray overflow with native app context menus, and multi-monitor support.
- **Win-Lite Settings** — Central settings and theme studio (OLED Obsidian, Adaptive Liquid Glass, Mica, Linear Dark, Catppuccin, Tokyo Night, and Custom themes) synced across all apps.

## Screenshots

**Taskbar & Lofi Radio**

![Rust Taskbar with Lofi Radio player](docs/screenshots/taskbar.png)

| Start Menu & App Folders | Spotlight Search (`Alt+Space`) |
| :---: | :---: |
| ![Start Menu with pinned apps, All Apps, and folder support](docs/screenshots/start-menu.png) | ![Spotlight search bar](docs/screenshots/spotlight-bar.png)<br><br>![Spotlight search results](docs/screenshots/spotlight-search.png) |

| Rust Explorer (Tabs & WSL) | Settings & Theme Studio |
| :---: | :---: |
| ![Rust Explorer with tabs and WSL browsing](docs/screenshots/explorer.png) | ![Win-Lite Settings appearance and theme presets](docs/screenshots/settings-themes.png) |

**Task View & Virtual Desktops**

![Task View overlay with window previews and virtual desktops](docs/screenshots/task-view.png)

## Shortcuts & Quick Usage

- **Start Menu:** Press `Win` or click the taskbar Start button
- **Search / Spotlight:** Press `Alt+Space` or `Win+S`
- **File Explorer:** Press `Win+E` or open any folder (`rust-explorer.exe`)
- **Restore stock taskbar:** Run `rust-taskbar.exe --restore-native` or exit from the tray menu
- **Settings & Themes:** Click the gear icon in Rust Explorer or launch `win-lite-settings.exe`

## Safe & Reversible

- **100% per-user (`HKCU`):** Requires no administrator privileges.
- **Non-destructive:** Never modifies Windows system files or `Winlogon\Shell`.
- **Clean uninstall:** Automatically restores the native Windows taskbar, search box, and folder associations.

## Code Signing & SmartScreen

Release binaries are currently **unsigned** while the project builds community adoption, so Windows Defender SmartScreen may display an *"Unknown publisher"* warning (click **More info → Run anyway** only after verifying your download).

All releases are compiled strictly from this public repository on GitHub-hosted runners and include `SHA256SUMS.txt` plus **GitHub Build Provenance Attestations** (SLSA / Sigstore, starting with the next release after workflow setup). See CODE_SIGNING.md for verification commands (`gh attestation verify` and `Get-FileHash`), build provenance details, and the code-signing roadmap.
