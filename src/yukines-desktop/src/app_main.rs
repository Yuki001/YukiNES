use yukines_desktop::app_session;
mod audio;
mod desktop;
mod desktop_view;
mod emu_thread;
mod input;
mod output;
mod probe;
mod recording;
mod video;

use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().collect();

    // The binary is a `windows` subsystem application (no console window when
    // launched from Explorer). Probe/CLI runs re-attach to the calling
    // terminal so their output is still visible.
    let console_mode = args.iter().any(|arg| {
        arg.starts_with("--probe") || matches!(arg.as_str(), "--help" | "-h" | "--version")
    });
    if console_mode {
        yukines_native_ui::win32::platform::attach_parent_console_if_needed();
    }

    if let Some(pos) = args.iter().position(|arg| arg == "--probe-slang-poc") {
        if let Err(error) = probe::slang_poc::run(&args[pos + 1..]) {
            eprintln!("SLANG POC FAILED: {error}");
            std::process::exit(1);
        }
        return;
    }

    if let Some(pos) = args.iter().position(|arg| arg == "--probe-slang") {
        if let Err(error) = probe::slang::run(&args[pos + 1..]) {
            eprintln!("SLANG DESKTOP PROBE FAILED: {error}");
            std::process::exit(1);
        }
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "--probe-m0-target-window") {
        let x: i32 = args
            .get(pos + 1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(100);
        let y: i32 = args
            .get(pos + 2)
            .and_then(|s| s.parse().ok())
            .unwrap_or(100);
        let w: i32 = args
            .get(pos + 3)
            .and_then(|s| s.parse().ok())
            .unwrap_or(400);
        let h: i32 = args
            .get(pos + 4)
            .and_then(|s| s.parse().ok())
            .unwrap_or(300);
        let out = args
            .get(pos + 5)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("target_clicks.txt"));
        if let Err(e) =
            yukines_native_ui::win32::skin_host::run_click_target_window(x, y, w, h, &out)
        {
            eprintln!("target window error: {e}");
            std::process::exit(1);
        }
        return;
    }

    let m1_out_dir = args
        .windows(2)
        .find(|w| w[0] == "--out-dir")
        .map(|w| PathBuf::from(&w[1]))
        .unwrap_or_else(|| PathBuf::from("target/m1-probe"));

    if args.iter().any(|a| a == "--probe-m0") {
        let out_dir = args
            .windows(2)
            .find(|w| w[0] == "--out-dir")
            .map(|w| PathBuf::from(&w[1]))
            .unwrap_or_else(|| PathBuf::from("target/m0-probe"));
        match probe::m0::run_m0_probe(&out_dir) {
            Ok(()) => return,
            Err(e) => {
                eprintln!("M0 PROBE FAILED: {e}");
                std::process::exit(1);
            }
        }
    }
    if args.iter().any(|a| a == "--probe-filters") {
        if let Err(e) = probe::filters::run_filters_probe(&m1_out_dir) {
            eprintln!("M1 FILTERS PROBE FAILED: {e}");
            std::process::exit(1);
        }
        return;
    }
    if args.iter().any(|a| a == "--probe-sampling") {
        if let Err(e) = probe::sampling::run_sampling_probe(&m1_out_dir) {
            eprintln!("M1 SAMPLING PROBE FAILED: {e}");
            std::process::exit(1);
        }
        return;
    }
    if args.iter().any(|a| a == "--probe-avi") {
        if let Err(e) = probe::avi::run_avi_probe(&m1_out_dir) {
            eprintln!("M1 AVI PROBE FAILED: {e}");
            std::process::exit(1);
        }
        return;
    }

    if args.iter().any(|a| a == "--probe-ui") {
        let out_dir = args
            .windows(2)
            .find(|w| w[0] == "--out-dir")
            .map(|w| PathBuf::from(&w[1]))
            .unwrap_or_else(|| PathBuf::from("target/m4-probe"));
        match probe::ui::run_ui_probe(&out_dir) {
            Ok(()) => return,
            Err(e) => {
                eprintln!("M4 UI PROBE FAILED: {e}");
                std::process::exit(1);
            }
        }
    }

    if args.iter().any(|a| a == "--probe-skin") {
        let out_dir = args
            .windows(2)
            .find(|w| w[0] == "--out-dir")
            .map(|w| PathBuf::from(&w[1]))
            .unwrap_or_else(|| PathBuf::from("target/m3-probe"));
        match probe::skin::run(&out_dir) {
            Ok(()) => return,
            Err(e) => {
                eprintln!("M3 SKIN PROBE FAILED: {e}");
                std::process::exit(1);
            }
        }
    }

    if let Some(pos) = args.iter().position(|a| a == "--probe-timing") {
        let result = args
            .get(pos + 1)
            .filter(|arg| !arg.starts_with("--"))
            .ok_or_else(|| "Usage: --probe-timing <rom> [--out-dir <dir>]".to_owned())
            .and_then(|rom| {
                let out = args
                    .windows(2)
                    .find(|w| w[0] == "--out-dir")
                    .map(|w| PathBuf::from(&w[1]))
                    .unwrap_or_else(|| PathBuf::from("target/m2-probe"));
                probe::timing::run(std::path::Path::new(rom), &out)
            });
        if let Err(error) = result {
            eprintln!("M2 TIMING PROBE FAILED: {error}");
            std::process::exit(1);
        }
        return;
    }

    if let Err(e) = desktop::Startup::parse(&args[1..]).and_then(desktop::run) {
        eprintln!("YukiNES Desktop error: {e}");
        std::process::exit(1);
    }
}
