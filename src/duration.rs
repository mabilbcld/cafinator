use std::time::Duration;

/// Parses a human-friendly duration string into `Option<Duration>`.
///
/// Returns:
/// - `Ok(None)` for indefinite values (`"0"`, `"indefinite"`, `"forever"`, `"∞"`).
/// - `Ok(Some(duration))` for positive finite durations.
/// - `Err(message)` for invalid input.
///
/// Supported formats:
/// - Bare numbers are interpreted as minutes: `"30"` -> 30 minutes, `"1.5"` -> 90 seconds.
/// - Unit suffixes: `h` / `hr` / `hrs` / `hour` / `hours`, `m` / `min` / `mins` / `minute` / `minutes`,
///   `s` / `sec` / `secs` / `second` / `seconds`.
/// - Compound expressions: `"1h 30m"`, `"2h15m"`, `"1h 30m 15s"`.
pub fn parse_duration(input: &str) -> Result<Option<Duration>, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Duration cannot be empty.".to_string());
    }

    let lower = trimmed.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "0" | "indefinite" | "indefinitely" | "forever" | "infinite" | "infinity" | "∞" | "none"
    ) {
        return Ok(None);
    }

    // Bare number -> minutes
    if let Ok(mins) = lower.parse::<f64>() {
        if !mins.is_finite() || mins < 0.0 {
            return Err("Duration must be a positive number.".to_string());
        }
        if mins == 0.0 {
            return Ok(None);
        }
        let secs = (mins * 60.0).round() as u64;
        if secs == 0 {
            return Err("Duration is too small (minimum 1 second).".to_string());
        }
        return Ok(Some(Duration::from_secs(secs)));
    }

    // Parse compound tokens like "1h 30m", "2h15m", "45 min"
    let bytes = lower.as_bytes();
    let mut i = 0;
    let mut total_secs: f64 = 0.0;
    let mut parsed_any = false;

    while i < bytes.len() {
        // Skip whitespace and commas
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }

        // Parse numeric part
        let num_start = i;
        let mut has_dot = false;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || (bytes[i] == b'.' && !has_dot)) {
            if bytes[i] == b'.' {
                has_dot = true;
            }
            i += 1;
        }
        if i == num_start {
            return Err(format!(
                "Unexpected character '{}' in duration '{}'. Try e.g. '30', '45m', '2h', or '1h 30m'.",
                trimmed[i..].chars().next().unwrap_or('?'),
                trimmed
            ));
        }

        let value: f64 = lower[num_start..i]
            .parse()
            .map_err(|_| format!("Invalid number '{}'.", &lower[num_start..i]))?;

        // Skip whitespace between number and unit
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }

        // Parse unit part
        let unit_start = i;
        while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
            i += 1;
        }
        let unit = &lower[unit_start..i];
        let multiplier = match unit {
            "h" | "hr" | "hrs" | "hour" | "hours" => 3600.0,
            "m" | "min" | "mins" | "minute" | "minutes" | "" => 60.0,
            "s" | "sec" | "secs" | "second" | "seconds" => 1.0,
            other => {
                return Err(format!(
                    "Unknown unit '{}'. Use h (hours), m (minutes), or s (seconds).",
                    other
                ));
            }
        };

        total_secs += value * multiplier;
        parsed_any = true;
    }

    if !parsed_any {
        return Err(format!("Could not parse duration '{}'.", trimmed));
    }
    if !total_secs.is_finite() || total_secs < 0.0 {
        return Err("Duration must be a positive value.".to_string());
    }
    let rounded = total_secs.round() as u64;
    if rounded == 0 {
        return Ok(None);
    }

    // Cap at 365 days to avoid Instant overflow
    const MAX_SECS: u64 = 365 * 24 * 3600;
    if rounded > MAX_SECS {
        return Err("Duration cannot exceed 365 days.".to_string());
    }

    Ok(Some(Duration::from_secs(rounded)))
}

/// Formats a duration in minutes for display in menus (e.g., `"15 min"`, `"1 hour"`, `"1h 30m"`).
pub fn format_minutes_label(minutes: u64) -> String {
    if minutes == 0 {
        return "Indefinite".to_string();
    }
    let hours = minutes / 60;
    let rem_mins = minutes % 60;
    match (hours, rem_mins) {
        (0, 1) => "1 minute".to_string(),
        (0, m) => format!("{} minutes", m),
        (1, 0) => "1 hour".to_string(),
        (h, 0) => format!("{} hours", h),
        (h, m) => format!("{}h {}m", h, m),
    }
}

/// Formats a remaining countdown duration for the tray tooltip and status line.
pub fn format_countdown(duration: Duration) -> String {
    let total_secs = duration.as_secs();
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;

    if hours > 0 {
        format!("{}:{:02}:{:02}", hours, mins, secs)
    } else {
        format!("{:02}:{:02}", mins, secs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bare_minutes() {
        assert_eq!(parse_duration("30").unwrap(), Some(Duration::from_secs(1800)));
        assert_eq!(parse_duration("1.5").unwrap(), Some(Duration::from_secs(90)));
        assert_eq!(parse_duration("0").unwrap(), None);
    }

    #[test]
    fn parses_indefinite_keywords() {
        assert_eq!(parse_duration("indefinite").unwrap(), None);
        assert_eq!(parse_duration("Forever").unwrap(), None);
        assert_eq!(parse_duration("∞").unwrap(), None);
    }

    #[test]
    fn parses_units_and_compounds() {
        assert_eq!(parse_duration("45m").unwrap(), Some(Duration::from_secs(2700)));
        assert_eq!(parse_duration("2h").unwrap(), Some(Duration::from_secs(7200)));
        assert_eq!(
            parse_duration("1h 30m").unwrap(),
            Some(Duration::from_secs(5400))
        );
        assert_eq!(
            parse_duration("1h30m15s").unwrap(),
            Some(Duration::from_secs(5415))
        );
        assert_eq!(
            parse_duration("90 sec").unwrap(),
            Some(Duration::from_secs(90))
        );
    }

    #[test]
    fn rejects_invalid_inputs() {
        assert!(parse_duration("").is_err());
        assert!(parse_duration("   ").is_err());
        assert!(parse_duration("abc").is_err());
        assert!(parse_duration("10d").is_err());
        assert!(parse_duration("-5").is_err());
    }

    #[test]
    fn formats_labels_and_countdowns() {
        assert_eq!(format_minutes_label(0), "Indefinite");
        assert_eq!(format_minutes_label(1), "1 minute");
        assert_eq!(format_minutes_label(15), "15 minutes");
        assert_eq!(format_minutes_label(60), "1 hour");
        assert_eq!(format_minutes_label(120), "2 hours");
        assert_eq!(format_minutes_label(90), "1h 30m");

        assert_eq!(format_countdown(Duration::from_secs(59)), "00:59");
        assert_eq!(format_countdown(Duration::from_secs(605)), "10:05");
        assert_eq!(format_countdown(Duration::from_secs(3661)), "1:01:01");
    }
}
