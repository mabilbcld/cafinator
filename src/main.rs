#![cfg_attr(windows, windows_subsystem = "windows")]

mod cli;
mod config;
mod duration;
mod icon;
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
    let cli = match CliOptions::parse(std::env::args()) {
        Ok(opts) => opts,
        Err(err) => {
            #[cfg(windows)]
            win_dialog::show_error("Caffeine-RS — Invalid Arguments", &err);
            #[cfg(not(windows))]
            eprintln!("Error: {}", err);
            std::process::exit(1);
        }
    };

    if cli.show_help {
        #[cfg(windows)]
        win_dialog::show_error("Caffeine-RS — Help", CliOptions::help_text());
        #[cfg(not(windows))]
        print!("{}", CliOptions::help_text());
        return;
    }

    if cli.show_version {
        let ver = format!("caffeine-rs {}", env!("CARGO_PKG_VERSION"));
        #[cfg(windows)]
        win_dialog::show_error("Caffeine-RS — Version", &ver);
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
            win_dialog::show_error("Caffeine-RS — Startup Error", &err);
            std::process::exit(1);
        }
    }

    #[cfg(not(windows))]
    {
        println!(
            "caffeine-rs is designed for Windows (system tray + SetThreadExecutionState).\n\
             Initial state: {}",
            state.status_line(now)
        );
    }
}
