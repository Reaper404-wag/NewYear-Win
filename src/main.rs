#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod draw;
mod settings;
mod snow;
mod studio;
#[cfg(windows)]
mod startup;
#[cfg(windows)]
mod windows;

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let result = match args.first().and_then(|arg| arg.to_str()) {
        Some("--preview") => studio::preview(std::path::Path::new(
            args.get(1).expect("specify an output directory"),
        )),
        Some("--benchmark") => studio::benchmark(
            std::path::Path::new(args.get(1).expect("specify a results file")),
        ),
        Some("--effects-benchmark") => studio::benchmark_effects(
            std::path::Path::new(args.get(1).expect("specify a results file")),
        ),
        #[cfg(windows)]
        Some("--smoke") => windows::run(
            Some(std::path::PathBuf::from(args.get(1).expect("specify a results file"))),
            args.get(2).and_then(|rate|rate.to_str()).and_then(|rate|rate.parse().ok()).unwrap_or(30),
        ),
        #[cfg(windows)]
        Some("--install") => startup::install_and_start(),
        #[cfg(windows)]
        _ => windows::run(None,30),
        #[cfg(not(windows))]
        _ => Err(std::io::Error::other("Desktop Snow requires Windows")),
    };
    if let Err(error) = result {
        if let Some(path) = args.get(1) {
            let _ = std::fs::write(path, format!("Desktop Snow: {error}\n"));
        }
        #[cfg(windows)]
        if args.is_empty() || args.first().is_some_and(|argument|argument=="--install") {
            windows::show_error(&error.to_string());
        }
        eprintln!("Desktop Snow: {error}");
        std::process::exit(1);
    }
}
