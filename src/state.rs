use crate::config::{AppConfig, AwakeMode};
use crate::duration::{format_countdown, format_minutes_label};
use std::time::{Duration, Instant};

/// Visual state of the tray icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconState {
    Inactive,
    ActiveIndefinite,
    ActiveTimed,
}

/// Core runtime state machine for Caffeine.
#[derive(Debug, Clone)]
pub struct CaffeineState {
    pub active: bool,
    pub mode: AwakeMode,
    pub expires_at: Option<Instant>,
    pub config: AppConfig,
}

impl CaffeineState {
    pub fn new(config: AppConfig) -> Self {
        let mode = config.mode;
        Self {
            active: false,
            mode,
            expires_at: None,
            config,
        }
    }

    /// Toggles keep-awake on/off using the configured default duration.
    pub fn toggle(&mut self, now: Instant) {
        if self.active {
            self.deactivate();
        } else {
            match self.config.default_duration_minutes {
                Some(mins) if mins > 0 => {
                    self.activate_for(Duration::from_secs(mins * 60), now);
                }
                _ => self.activate_indefinite(),
            }
        }
    }

    /// Activates keep-awake indefinitely.
    pub fn activate_indefinite(&mut self) {
        self.active = true;
        self.expires_at = None;
    }

    /// Activates keep-awake for a specific finite duration.
    pub fn activate_for(&mut self, duration: Duration, now: Instant) {
        if duration.is_zero() {
            self.activate_indefinite();
        } else {
            self.active = true;
            self.expires_at = Some(now + duration);
        }
    }

    /// Deactivates keep-awake and restores default OS power settings.
    pub fn deactivate(&mut self) {
        self.active = false;
        self.expires_at = None;
    }

    /// Changes the awake level (`Display` or `System`) and updates config.
    pub fn set_mode(&mut self, mode: AwakeMode) {
        self.mode = mode;
        self.config.mode = mode;
    }

    /// Updates the default duration used when toggling on via left-click.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn set_default_duration(&mut self, minutes: Option<u64>) {
        self.config.default_duration_minutes = minutes.filter(|&m| m > 0);
    }

    /// Advances timer state. Returns `true` if a running timer just expired.
    pub fn tick(&mut self, now: Instant) -> bool {
        if !self.active {
            return false;
        }
        if let Some(deadline) = self.expires_at {
            if now >= deadline {
                self.deactivate();
                return true;
            }
        }
        false
    }

    /// Returns the remaining duration if active with a timer.
    pub fn remaining(&self, now: Instant) -> Option<Duration> {
        if !self.active {
            return None;
        }
        self.expires_at.map(|deadline| deadline.saturating_duration_since(now))
    }

    /// Returns the current icon state.
    pub fn icon_state(&self) -> IconState {
        if !self.active {
            IconState::Inactive
        } else if self.expires_at.is_some() {
            IconState::ActiveTimed
        } else {
            IconState::ActiveIndefinite
        }
    }

    /// Human-readable status string for the context menu header.
    pub fn status_line(&self, now: Instant) -> String {
        if !self.active {
            let default_label = match self.config.default_duration_minutes {
                Some(m) => format_minutes_label(m),
                None => "Indefinite".to_string(),
            };
            return format!("Inactive ({}, default: {})", self.mode.label(), default_label);
        }
        match self.remaining(now) {
            Some(rem) => format!(
                "Active ({}) — {} left",
                self.mode.label(),
                format_countdown(rem)
            ),
            None => format!("Active ({}) — Indefinite", self.mode.label()),
        }
    }

    /// Tooltip string for the Windows system tray icon (kept under 127 UTF-16 chars).
    pub fn tooltip(&self, now: Instant) -> String {
        if !self.active {
            return "Cafinator: Inactive (Click to keep awake)".to_string();
        }
        match self.remaining(now) {
            Some(rem) => format!(
                "Cafinator: Active ({}) - {} left",
                self.mode.label(),
                format_countdown(rem)
            ),
            None => format!("Cafinator: Active ({}) - Indefinite", self.mode.label()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_uses_default_duration() {
        let now = Instant::now();
        let mut cfg = AppConfig::default();
        cfg.default_duration_minutes = Some(30);
        let mut state = CaffeineState::new(cfg);

        assert!(!state.active);
        assert_eq!(state.icon_state(), IconState::Inactive);

        state.toggle(now);
        assert!(state.active);
        assert_eq!(state.icon_state(), IconState::ActiveTimed);
        assert_eq!(state.remaining(now), Some(Duration::from_secs(1800)));

        state.toggle(now);
        assert!(!state.active);
        assert_eq!(state.icon_state(), IconState::Inactive);
    }

    #[test]
    fn timer_expires_cleanly_on_tick() {
        let start = Instant::now();
        let mut state = CaffeineState::new(AppConfig::default());
        state.activate_for(Duration::from_secs(60), start);

        assert!(!state.tick(start + Duration::from_secs(30)));
        assert!(state.active);
        assert_eq!(
            state.remaining(start + Duration::from_secs(30)),
            Some(Duration::from_secs(30))
        );

        assert!(state.tick(start + Duration::from_secs(60)));
        assert!(!state.active);
        assert_eq!(state.expires_at, None);
        assert_eq!(state.icon_state(), IconState::Inactive);
    }

    #[test]
    fn indefinite_never_expires() {
        let start = Instant::now();
        let mut state = CaffeineState::new(AppConfig::default());
        state.activate_indefinite();

        assert_eq!(state.icon_state(), IconState::ActiveIndefinite);
        assert!(!state.tick(start + Duration::from_secs(999_999)));
        assert!(state.active);
    }

    #[test]
    fn tooltip_reflects_mode_and_remaining_time() {
        let start = Instant::now();
        let mut state = CaffeineState::new(AppConfig::default());
        assert_eq!(
            state.tooltip(start),
            "Cafinator: Inactive (Click to keep awake)"
        );

        state.set_mode(AwakeMode::System);
        state.activate_for(Duration::from_secs(125), start);
        assert_eq!(
            state.tooltip(start),
            "Cafinator: Active (System) - 02:05 left"
        );
    }
}
