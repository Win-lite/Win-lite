#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod d2d;
#[cfg(windows)]
mod fs_win;
#[cfg(windows)]
mod shell_menu;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod vectors;

#[cfg(windows)]
fn main() {
    std::panic::set_hook(Box::new(|info| {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let dir = std::path::PathBuf::from(local).join("rust-explorer");
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(dir.join("last_panic.log"), format!("{info}\n"));
        }
    }));
    use rust_explorer::model::{Location, TabState};
    use rust_explorer::nav::rebuild_filtered_indices;
    use std::ffi::c_void;
    use std::time::Instant;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, LPARAM, WPARAM};
    use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    use windows::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SendMessageW, WM_COPYDATA};

    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--self-test") {
        unsafe {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
        let out_path = args
            .windows(2)
            .find(|w| w[0] == "--self-test-out")
            .map(|w| w[1].clone());

        let t0 = Instant::now();
        let drives = fs_win::enumerate_drives();
        let sample_dir = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".to_string());
        let mut tab = TabState::new(Location::Dir(sample_dir.clone()));
        tab.entries = fs_win::read_dir_entries(&sample_dir, false).unwrap_or_default();
        rebuild_filtered_indices(&mut tab);
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let (ws_mb, priv_mb) = fs_win::get_memory_usage_mb();

        let report = format!(
            "RustExplorer self-test OK\n\
             Drives detected: {}\n\
             Sample dir entries: {}\n\
             Enum + read + sort time: {:.2} ms\n\
             Memory: {:.2} MB WorkingSet / {:.2} MB Private\n",
            drives.len(),
            tab.filtered_indices.len(),
            elapsed_ms,
            ws_mb,
            priv_mb
        );
        if let Some(p) = out_path {
            let _ = std::fs::write(p, &report);
        }
        print!("{report}");
        return;
    }

    let new_window = args.iter().any(|a| a == "--new-window");
    let select_file = args
        .windows(2)
        .find(|w| w[0] == "--select")
        .map(|w| w[1].trim().trim_matches('"').to_string())
        .filter(|s| !s.is_empty());

    let mut initial_dir = None;
    let mut skip_next = false;
    for arg in args.iter().skip(1) {
        if skip_next {
            skip_next = false;
            continue;
        }
        if arg == "--select" || arg == "--self-test-out" {
            skip_next = true;
            continue;
        }
        if arg.starts_with("--") {
            continue;
        }
        let cleaned = arg.trim().trim_matches('"').to_string();
        if !cleaned.is_empty() {
            initial_dir = Some(cleaned);
            break;
        }
    }

    if !new_window {
        let mutex_name = fs_win::to_wide("Local\\RustExplorerSingleInstanceMutex");
        let _mutex = unsafe { CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr())) };
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            let class_w = fs_win::to_wide(ui::WINDOW_CLASS_NAME);
            if let Ok(existing) = unsafe { FindWindowW(PCWSTR(class_w.as_ptr()), PCWSTR::null()) } {
                if !existing.0.is_null() {
                    let (dw_data, payload) = if let Some(sel) = select_file {
                        (ui::COPYDATA_SELECT_PATH, sel)
                    } else {
                        (
                            ui::COPYDATA_OPEN_PATH,
                            initial_dir.unwrap_or_else(|| "This PC".to_string()),
                        )
                    };
                    let bytes = payload.as_bytes();
                    let cds = COPYDATASTRUCT {
                        dwData: dw_data,
                        cbData: bytes.len() as u32,
                        lpData: bytes.as_ptr() as *mut c_void,
                    };
                    unsafe {
                        let _ = SendMessageW(
                            existing,
                            WM_COPYDATA,
                            WPARAM(0),
                            LPARAM(&cds as *const _ as isize),
                        );
                    }
                    return;
                }
            }
        }
    }

    if let Err(err) = ui::run_explorer(initial_dir, select_file) {
        eprintln!("RustExplorer error: {err}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    println!("rust-explorer binary targets Windows (x86_64-pc-windows-gnu). Run `cargo test --lib` on Linux.");
}
