use crate::config::AppConfig;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_LOG_BYTES: u64 = 512 * 1024;

static LOG_LOCK: Mutex<()> = Mutex::new(());

/// Returns the path to `cafinator.log` (stored alongside `config.toml`).
pub fn log_path() -> PathBuf {
    AppConfig::config_path()
        .parent()
        .map(|dir| dir.join("cafinator.log"))
        .unwrap_or_else(|| PathBuf::from("cafinator.log"))
}

/// Appends a single timestamped line to the log file. Never panics.
pub fn log_line(level: &str, message: &str) {
    let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = log_path();
    let _ = write_log_to_path(&path, level, message);
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn info(message: &str) {
    log_line("INFO", message);
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn warn(message: &str) {
    log_line("WARN", message);
}

pub fn error(message: &str) {
    log_line("ERROR", message);
}

/// Installs a global panic hook that records panics to `cafinator.log`
/// (and shows an error dialog on Windows where stderr is detached).
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|panic_info| {
        let location = panic_info
            .location()
            .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()))
            .unwrap_or_else(|| "unknown location".to_string());

        let payload = if let Some(s) = panic_info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = panic_info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_string()
        };

        let msg = format!("PANIC at {}: {}", location, payload);
        log_line("PANIC", &msg);

        #[cfg(not(windows))]
        eprintln!("{}", msg);
    }));
}

fn format_utc_timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm)
    let days = (secs / 86_400) as i64;
    let time_of_day = secs % 86_400;
    let hour = time_of_day / 3600;
    let minute = (time_of_day % 3600) / 60;
    let second = time_of_day % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if month <= 2 { 1 } else { 0 };

    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        year, month, day, hour, minute, second
    )
}

fn write_log_to_path(path: &PathBuf, level: &str, message: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    // Rotate if log exceeds MAX_LOG_BYTES
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() > MAX_LOG_BYTES {
            let backup = path.with_extension("log.old");
            let _ = fs::remove_file(&backup);
            let _ = fs::rename(path, &backup);
        }
    }

    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    let ts = format_utc_timestamp();
    writeln!(file, "[{}] [{}] {}", ts, level, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_formatted_log_line() {
        let dir = std::env::temp_dir().join(format!("cafinator_log_test_{}", std::process::id()));
        let path = dir.join("cafinator.log");
        let _ = fs::remove_dir_all(&dir);

        write_log_to_path(&path, "INFO", "started").unwrap();
        let contents = fs::read_to_string(&path).unwrap();
        assert!(contents.contains("[INFO] started"));
        assert!(contents.starts_with('['));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn timestamp_format_is_iso8601() {
        let ts = format_utc_timestamp();
        assert_eq!(ts.len(), 20);
        assert!(ts.ends_with('Z'));
        assert_eq!(&ts[4..5], "-");
        assert_eq!(&ts[7..8], "-");
        assert_eq!(&ts[10..11], "T");
    }
}
