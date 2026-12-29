#![cfg_attr(windows, windows_subsystem = "windows")]

mod cli;
mod config;
mod duration;
mod icon;
mod logger;
mod power;
mod state;

#[cfg(windows)]
mod autostart;
#[cfg(windows)]
mod win_dialog;
#[cfg(windows)]
mod win_tray;

use cli::CliOptions;
use config::AppConfig;
use state::CaffeineState;
use std::time::{Duration, Instant};

fn main() {
    logger::install_panic_hook();

    let cli = match CliOptions::parse(std::env::args()) {
        Ok(opts) => opts,
        Err(err) => {
            logger::error(&format!("Invalid CLI arguments: {}", err));
            #[cfg(windows)]
            win_dialog::show_error("Cafinator — Invalid Arguments", &err);
            #[cfg(not(windows))]
            eprintln!("Error: {}", err);
            std::process::exit(1);
        }
    };

    if cli.show_help {
        #[cfg(windows)]
        win_dialog::show_info("Cafinator — Help", CliOptions::help_text());
        #[cfg(not(windows))]
        print!("{}", CliOptions::help_text());
        return;
    }

    if cli.show_version {
        let ver = format!("cafinator {}", env!("CARGO_PKG_VERSION"));
        #[cfg(windows)]
        win_dialog::show_info("Cafinator — Version", &ver);
        #[cfg(not(windows))]
        println!("{}", ver);
        return;
    }

    let config = AppConfig::load();
    let mut state = CaffeineState::new(config);

    if let Some(mode) = cli.mode_override {
        state.mode = mode;
    }

    let now = Instant::now();
    if let Some(duration_override) = cli.duration_override {
        match duration_override {
            Some(dur) => state.activate_for(dur, now),
            None => state.activate_indefinite(),
        }
    } else if cli.start_active || state.config.start_active {
        match state.config.default_duration_minutes {
            Some(mins) if mins > 0 => state.activate_for(Duration::from_secs(mins * 60), now),
            _ => state.activate_indefinite(),
        }
    }

    #[cfg(windows)]
    {
        if let Err(err) = win_tray::run(state) {
            win_dialog::show_error("Cafinator — Startup Error", &err);
            std::process::exit(1);
        }
    }

    #[cfg(not(windows))]
    {
        println!(
            "cafinator is designed for Windows (system tray + SetThreadExecutionState).\n\
             Initial state: {}",
            state.status_line(now)
        );
    }
}
