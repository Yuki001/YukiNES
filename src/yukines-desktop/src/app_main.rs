use yukines_desktop::app_session;
mod audio;
mod desktop;
mod desktop_view;
mod emu_thread;
mod output;
mod probe;
mod recording;
mod video;

fn main() {
    let args: Vec<String> = std::env::args().collect();

    let console_mode = args.iter().any(|arg| {
        arg.starts_with("--probe") || matches!(arg.as_str(), "--help" | "-h" | "--version")
    });
    if console_mode {
        yukines_native_ui::system::prepare_console();
    }

    if args
        .iter()
        .any(|a| a.starts_with("--probe") || a == "--offscreen")
    {
        if let Err(error) = probe::run(&args[1..]) {
            eprintln!("PROBE FAILED: {error}");
            std::process::exit(1);
        }
        return;
    }

    if let Err(e) = desktop::Startup::parse(&args[1..]).and_then(desktop::run) {
        eprintln!("YukiNES Desktop error: {e}");
        std::process::exit(1);
    }
}
