use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// Level of keep-awake operation, matching the Caffeine Chrome extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AwakeMode {
    /// Prevents both the display from dimming/sleeping/screensaver and the system from sleeping.
    Display,
    /// Prevents the system from entering sleep/standby/hibernation while allowing the display to turn off.
    System,
}

impl AwakeMode {
    pub fn label(self) -> &'static str {
        match self {
            AwakeMode::Display => "Display",
            AwakeMode::System => "System",
        }
    }
}

impl Default for AwakeMode {
    fn default() -> Self {
        AwakeMode::Display
    }
}

/// Persistent user configuration stored in `%APPDATA%\caffeine-rs\config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    /// Keep-awake level: `display` (default) or `system`.
    #[serde(default)]
    pub mode: AwakeMode,

    /// Default awake duration in minutes when toggling on via left-click.
    /// `None` means stay awake indefinitely until toggled off.
    #[serde(default)]
    pub default_duration_minutes: Option<u64>,

    /// Quick-select preset durations (in minutes) shown in the tray menu.
    #[serde(default = "default_presets")]
    pub preset_minutes: Vec<u64>,

    /// Whether to activate keep-awake automatically when the application starts.
    #[serde(default)]
    pub start_active: bool,
}

pub fn default_presets() -> Vec<u64> {
    vec![15, 30, 60, 120, 240, 480]
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            mode: AwakeMode::Display,
            default_duration_minutes: None,
            preset_minutes: default_presets(),
            start_active: false,
        }
    }
}

impl AppConfig {
    /// Returns the platform-appropriate path to `config.toml`.
    pub fn config_path() -> PathBuf {
        #[cfg(windows)]
        {
            if let Ok(appdata) = std::env::var("APPDATA") {
                return PathBuf::from(appdata).join("caffeine-rs").join("config.toml");
            }
        }
        #[cfg(not(windows))]
        {
            if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
                return PathBuf::from(xdg).join("caffeine-rs").join("config.toml");
            }
            if let Ok(home) = std::env::var("HOME") {
                return PathBuf::from(home)
                    .join(".config")
                    .join("caffeine-rs")
                    .join("config.toml");
            }
        }
        PathBuf::from("config.toml")
    }

    /// Loads configuration from disk, creating a default config file if none exists.
    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(contents) = fs::read_to_string(&path) {
            if let Ok(mut cfg) = toml::from_str::<AppConfig>(&contents) {
                cfg.sanitize();
                return cfg;
            }
        }
        let cfg = Self::default();
        let _ = cfg.save();
        cfg
    }

    /// Saves the current configuration to disk.
    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create config directory: {}", e))?;
        }
        let header = "# Caffeine-RS configuration\n\
                      # mode: \"display\" (keeps screen & PC awake) or \"system\" (keeps PC awake, screen can turn off)\n\
                      # default_duration_minutes: omit or comment out for indefinite on left-click\n\
                      # preset_minutes: quick-select timer presets in the tray menu\n\
                      # start_active: true to keep awake immediately on launch\n\n";
        let body = toml::to_string_pretty(self)
            .map_err(|e| format!("Failed to serialize config: {}", e))?;
        fs::write(&path, format!("{}{}", header, body))
            .map_err(|e| format!("Failed to write config file: {}", e))
    }

    fn sanitize(&mut self) {
        self.preset_minutes.retain(|&m| m > 0);
        if self.preset_minutes.is_empty() {
            self.preset_minutes = default_presets();
        }
        if self.default_duration_minutes == Some(0) {
            self.default_duration_minutes = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_toml_serialization() {
        let cfg = AppConfig {
            mode: AwakeMode::System,
            default_duration_minutes: Some(45),
            preset_minutes: vec![10, 30, 60],
            start_active: true,
        };
        let encoded = toml::to_string_pretty(&cfg).unwrap();
        let decoded: AppConfig = toml::from_str(&encoded).unwrap();
        assert_eq!(cfg, decoded);
    }

    #[test]
    fn defaults_deserialize_from_empty_toml() {
        let decoded: AppConfig = toml::from_str("").unwrap();
        assert_eq!(decoded, AppConfig::default());
    }

    #[test]
    fn sanitize_cleans_zero_values() {
        let mut cfg = AppConfig {
            mode: AwakeMode::Display,
            default_duration_minutes: Some(0),
            preset_minutes: vec![0],
            start_active: false,
        };
        cfg.sanitize();
        assert_eq!(cfg.default_duration_minutes, None);
        assert_eq!(cfg.preset_minutes, default_presets());
    }
}
