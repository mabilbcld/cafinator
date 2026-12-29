# cafinator

A lightweight, native Windows system tray application written in Rust that prevents your PC from going to sleep or standby

## Features

- **System Tray Native App**: Runs quietly in the Windows notification area with no console window.
- **One-Click Toggle**: Left-click the coffee cup tray icon to toggle Keep Awake on/off.
  - **Gray cup**: Inactive (Windows default power settings apply).
  - **Warm brown steaming cup**: Active indefinitely.
  - **Warm brown steaming cup + amber clock badge**: Active on a countdown timer.
- **Two Awake Levels** (matching the Caffeine extension):
  - **Display** *(default)*: Prevents display dimming, screen savers, monitor sleep, and system standby/hibernation (`ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED`).
  - **System**: Prevents system standby/hibernation while allowing the display to turn off (`ES_CONTINUOUS | ES_SYSTEM_REQUIRED`).
- **Easily Configurable Awake Time**:
  - **Quick presets** in the right-click menu (`15m`, `30m`, `1h`, `2h`, `4h`, `8h` — customizable in `config.toml`).
  - **Custom Duration dialog** (`30`, `45m`, `1h 30m`, `2h`, or `0` for indefinite).
  - **Configurable Default Click Duration**: Choose whether left-clicking keeps awake indefinitely or for a chosen duration.
  - **Live Countdown**: Hover the tray icon or open the right-click menu to see the exact remaining time; automatically releases when the timer expires.
- **Zero Permanent Power Plan Changes**: Uses Windows' native `SetThreadExecutionState` API. When deactivated or exited, Windows immediately returns to your normal power plan.
- **Start with Windows**: Optional toggle right in the tray menu (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`).
- **Explorer Restart Recovery**: Automatically re-registers the tray icon if `explorer.exe` restarts.

## Building on Windows

Install the [Rust toolchain](https://rustup.rs/), then run:

```powershell
cargo build --release
```

The standalone executable will be at `target\release\cafinator.exe`.

## Cross-Compiling from Linux

```bash
rustup target add x86_64-pc-windows-gnu
sudo apt-get install gcc-mingw-w64-x86-64
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc \
  cargo build --release --target x86_64-pc-windows-gnu
```

The standalone Windows executable will be at `target/x86_64-pc-windows-gnu/release/cafinator.exe`.

## Command-Line Options

You can also create Windows shortcuts with CLI flags:

```text
cafinator [OPTIONS]

OPTIONS:
  -a, --start-active           Start with keep-awake enabled immediately
  -m, --minutes <N>            Start active for N minutes (0 = indefinite)
  -d, --duration <DURATION>    Start active for duration (e.g. "45m", "1h 30m", "indefinite")
      --indefinite             Start active indefinitely
      --mode <display|system>  Override awake mode (default: display)
  -h, --help                   Show help message
  -V, --version                Show version
```

## Configuration & Logs

Settings are saved automatically to `%APPDATA%\cafinator\config.toml` (accessible via **Right-click → Open Config File**):

```toml
mode = "display"
default_duration_minutes = 60
preset_minutes = [15, 30, 60, 120, 240, 480]
start_active = false
```

Diagnostic logs and panic reports are written to `%APPDATA%\cafinator\cafinator.log` (accessible via **Right-click → Open Log File**).

