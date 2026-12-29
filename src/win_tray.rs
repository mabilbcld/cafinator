#![cfg(windows)]

use crate::autostart;
use crate::config::{AppConfig, AwakeMode};
use crate::duration::{format_minutes_label, parse_duration};
use crate::icon::{render_icon_rgba, ICON_SIZE};
use crate::logger;
use crate::power::PowerGuard;
use crate::state::{CaffeineState, IconState};
use crate::win_dialog;
use std::cell::RefCell;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, GdiFlush, GetDC, ReleaseDC, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DispatchMessageW, GetCursorPos, GetMessageW, KillTimer, LoadIconW,
    PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow,
    SetTimer, TrackPopupMenu, TranslateMessage, HICON, HMENU, ICONINFO, IDI_APPLICATION,
    MF_CHECKED, MF_DISABLED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MSG, SW_SHOWNORMAL,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP,
    WM_COMMAND, WM_CONTEXTMENU, WM_DESTROY, WM_ENDSESSION, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP,
    WM_TIMER, WNDCLASSW,
};

const WM_TRAY_ICON: u32 = WM_APP + 1;
const TRAY_ICON_ID: u32 = 1;
const TICK_TIMER_ID: usize = 1;

// Static menu command IDs
const CMD_TOGGLE: usize = 1001;
const CMD_INDEFINITE: usize = 1002;
const CMD_CUSTOM_DURATION: usize = 1003;
const CMD_MODE_DISPLAY: usize = 1004;
const CMD_MODE_SYSTEM: usize = 1005;
const CMD_DEFAULT_INDEFINITE: usize = 1006;
const CMD_DEFAULT_CUSTOM: usize = 1007;
const CMD_START_ACTIVE: usize = 1008;
const CMD_AUTOSTART: usize = 1009;
const CMD_OPEN_CONFIG: usize = 1010;
const CMD_OPEN_LOG: usize = 1011;
const CMD_EXIT: usize = 1012;

// Dynamic preset ranges
const CMD_PRESET_BASE: usize = 2000;
const CMD_DEFAULT_PRESET_BASE: usize = 3000;

/// Stored outside `RUNTIME` so `tray_wnd_proc` never needs a `RefCell` borrow on unrelated messages.
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);
/// Prevents re-entrant stacked context menus if the user right-clicks while a menu is open.
static MENU_OPEN: AtomicBool = AtomicBool::new(false);

struct MenuOpenGuard;

impl Drop for MenuOpenGuard {
    fn drop(&mut self) {
        MENU_OPEN.store(false, Ordering::SeqCst);
    }
}

struct TrayIcons {
    inactive: HICON,
    active_indefinite: HICON,
    active_timed: HICON,
    owns_handles: bool,
}

impl TrayIcons {
    unsafe fn create() -> Self {
        let inactive = rgba_to_hicon(&render_icon_rgba(IconState::Inactive));
        let active_indefinite = rgba_to_hicon(&render_icon_rgba(IconState::ActiveIndefinite));
        let active_timed = rgba_to_hicon(&render_icon_rgba(IconState::ActiveTimed));

        if inactive.is_null() || active_indefinite.is_null() || active_timed.is_null() {
            logger::warn("Custom tray icon creation failed; falling back to default Windows icon");
            if !inactive.is_null() {
                DestroyIcon(inactive);
            }
            if !active_indefinite.is_null() {
                DestroyIcon(active_indefinite);
            }
            if !active_timed.is_null() {
                DestroyIcon(active_timed);
            }
            let fallback = LoadIconW(ptr::null_mut(), IDI_APPLICATION);
            return Self {
                inactive: fallback,
                active_indefinite: fallback,
                active_timed: fallback,
                owns_handles: false,
            };
        }

        Self {
            inactive,
            active_indefinite,
            active_timed,
            owns_handles: true,
        }
    }

    fn get(&self, state: IconState) -> HICON {
        match state {
            IconState::Inactive => self.inactive,
            IconState::ActiveIndefinite => self.active_indefinite,
            IconState::ActiveTimed => self.active_timed,
        }
    }
}

impl Drop for TrayIcons {
    fn drop(&mut self) {
        if !self.owns_handles {
            return;
        }
        unsafe {
            if !self.inactive.is_null() {
                DestroyIcon(self.inactive);
            }
            if !self.active_indefinite.is_null() {
                DestroyIcon(self.active_indefinite);
            }
            if !self.active_timed.is_null() {
                DestroyIcon(self.active_timed);
            }
        }
    }
}

struct AppRuntime {
    hwnd: HWND,
    state: CaffeineState,
    power: PowerGuard,
    icons: TrayIcons,
}

/// Pure-Rust snapshot taken briefly from `RUNTIME` so `TrackPopupMenu` never holds a `RefCell` borrow.
struct MenuSnapshot {
    hwnd: HWND,
    status_line: String,
    active: bool,
    is_indefinite: bool,
    mode: AwakeMode,
    default_duration_minutes: Option<u64>,
    preset_minutes: Vec<u64>,
    start_active: bool,
}

thread_local! {
    static RUNTIME: RefCell<Option<AppRuntime>> = const { RefCell::new(None) };
}

/// Borrows `RUNTIME` mutably ONLY for short, pure in-memory operations (never across Win32 calls
/// that can pump or dispatch messages).
fn with_runtime<R>(f: impl FnOnce(&mut AppRuntime) -> R) -> Option<R> {
    RUNTIME.with(|cell| match cell.try_borrow_mut() {
        Ok(mut slot) => slot.as_mut().map(f),
        Err(_) => {
            logger::warn("Skipped re-entrant borrow of RUNTIME");
            None
        }
    })
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// Converts a 32x32 RGBA buffer into a Windows `HICON` with full alpha transparency.
unsafe fn rgba_to_hicon(rgba: &[u8]) -> HICON {
    let mut bmi: BITMAPINFO = std::mem::zeroed();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = ICON_SIZE as i32;
    bmi.bmiHeader.biHeight = -(ICON_SIZE as i32); // top-down DIB
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    let hdc = GetDC(ptr::null_mut());
    let mut bits_ptr: *mut core::ffi::c_void = ptr::null_mut();
    let color_bmp: HBITMAP =
        CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, ptr::null_mut(), 0);
    ReleaseDC(ptr::null_mut(), hdc);

    if color_bmp.is_null() || bits_ptr.is_null() {
        logger::error(&format!(
            "CreateDIBSection failed (GetLastError={})",
            GetLastError()
        ));
        return ptr::null_mut();
    }

    // Copy RGBA -> BGRA
    let dst = std::slice::from_raw_parts_mut(bits_ptr as *mut u8, ICON_SIZE * ICON_SIZE * 4);
    for (src_px, dst_px) in rgba.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
        dst_px[0] = src_px[2]; // B
        dst_px[1] = src_px[1]; // G
        dst_px[2] = src_px[0]; // R
        dst_px[3] = src_px[3]; // A
    }
    GdiFlush();

    // Zero-initialized 1bpp AND mask (32x32 / 8 = 128 bytes)
    let mask_bits = [0u8; (ICON_SIZE * ICON_SIZE) / 8];
    let mask_bmp: HBITMAP = CreateBitmap(
        ICON_SIZE as i32,
        ICON_SIZE as i32,
        1,
        1,
        mask_bits.as_ptr() as *const _,
    );

    let icon_info = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask_bmp,
        hbmColor: color_bmp,
    };

    let hicon = CreateIconIndirect(&icon_info);
    if hicon.is_null() {
        logger::error(&format!(
            "CreateIconIndirect failed (GetLastError={})",
            GetLastError()
        ));
    }

    DeleteObject(color_bmp as _);
    if !mask_bmp.is_null() {
        DeleteObject(mask_bmp as _);
    }

    hicon
}

impl AppRuntime {
    fn make_nid(&self, now: Instant) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = TRAY_ICON_ID;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY_ICON;
        nid.hIcon = self.icons.get(self.state.icon_state());

        let tip = self.state.tooltip(now);
        let tip_wide: Vec<u16> = OsStr::new(&tip).encode_wide().collect();
        let copy_len = tip_wide.len().min(nid.szTip.len() - 1);
        nid.szTip[..copy_len].copy_from_slice(&tip_wide[..copy_len]);
        nid.szTip[copy_len] = 0;

        nid
    }

    fn menu_snapshot(&self, now: Instant) -> MenuSnapshot {
        MenuSnapshot {
            hwnd: self.hwnd,
            status_line: self.state.status_line(now),
            active: self.state.active,
            is_indefinite: self.state.active && self.state.expires_at.is_none(),
            mode: self.state.mode,
            default_duration_minutes: self.state.config.default_duration_minutes,
            preset_minutes: self.state.config.preset_minutes.clone(),
            start_active: self.state.config.start_active,
        }
    }
}

/// Calls `Shell_NotifyIconW(NIM_ADD, ...)` WITHOUT holding a `RUNTIME` borrow.
fn add_tray_icon() {
    let Some(nid) = with_runtime(|rt| rt.make_nid(Instant::now())) else {
        return;
    };
    unsafe {
        if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
            logger::warn(&format!(
                "Shell_NotifyIconW(NIM_ADD) returned FALSE (GetLastError={})",
                GetLastError()
            ));
        }
    }
}

/// Calls `Shell_NotifyIconW(NIM_MODIFY, ...)` WITHOUT holding a `RUNTIME` borrow.
fn update_tray_icon() {
    let Some(nid) = with_runtime(|rt| rt.make_nid(Instant::now())) else {
        return;
    };
    unsafe {
        if Shell_NotifyIconW(NIM_MODIFY, &nid) == 0 {
            // If Explorer restarted or missed the icon, try re-adding once.
            if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
                logger::warn(&format!(
                    "Shell_NotifyIconW(NIM_MODIFY/NIM_ADD) returned FALSE (GetLastError={})",
                    GetLastError()
                ));
            }
        }
    }
}

/// Calls `Shell_NotifyIconW(NIM_DELETE, ...)` for the given window handle.
fn remove_tray_icon_for_hwnd(hwnd: HWND) {
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = TRAY_ICON_ID;
        Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

/// Applies the OS wake lock and updates the tray icon WITHOUT holding `RUNTIME` during Shell IPC.
fn sync_power_and_tray() {
    let Some(nid) = with_runtime(|rt| {
        rt.power.apply(rt.state.active, rt.state.mode);
        rt.make_nid(Instant::now())
    }) else {
        return;
    };
    unsafe {
        if Shell_NotifyIconW(NIM_MODIFY, &nid) == 0 {
            if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
                logger::warn(&format!(
                    "Shell_NotifyIconW(NIM_MODIFY) failed during sync (GetLastError={})",
                    GetLastError()
                ));
            }
        }
    }
}

/// Shows the native Windows popup context menu with ZERO `RefCell` borrows held during
/// `TrackPopupMenu`, preventing re-entrant borrow panics when `WM_TIMER` or clicks fire.
fn show_context_menu() {
    if MENU_OPEN
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    let _guard = MenuOpenGuard;

    let Some(snap) = with_runtime(|rt| rt.menu_snapshot(Instant::now())) else {
        return;
    };

    let autostart_enabled = autostart::is_enabled();

    let selected_cmd = unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            logger::error(&format!(
                "CreatePopupMenu failed (GetLastError={})",
                GetLastError()
            ));
            return;
        }

        // Status header (disabled)
        let status_w = to_wide(&snap.status_line);
        AppendMenuW(menu, MF_STRING | MF_DISABLED | MF_GRAYED, 0, status_w.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());

        // Primary toggle
        let toggle_label = if snap.active {
            "Pause (Release Wake Lock)"
        } else {
            "Keep Awake Now"
        };
        let toggle_w = to_wide(toggle_label);
        AppendMenuW(menu, MF_STRING, CMD_TOGGLE, toggle_w.as_ptr());

        // Indefinite option
        let indef_flags = if snap.is_indefinite {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        let indef_w = to_wide("Keep Awake Indefinitely");
        AppendMenuW(menu, indef_flags, CMD_INDEFINITE, indef_w.as_ptr());

        // "Keep Awake For >" submenu
        let for_menu: HMENU = CreatePopupMenu();
        if !for_menu.is_null() {
            for (idx, &mins) in snap.preset_minutes.iter().enumerate() {
                let label_w = to_wide(&format_minutes_label(mins));
                AppendMenuW(for_menu, MF_STRING, CMD_PRESET_BASE + idx, label_w.as_ptr());
            }
            AppendMenuW(for_menu, MF_SEPARATOR, 0, ptr::null());
            let custom_w = to_wide("Custom Duration...");
            AppendMenuW(for_menu, MF_STRING, CMD_CUSTOM_DURATION, custom_w.as_ptr());

            let for_title_w = to_wide("Keep Awake For");
            AppendMenuW(menu, MF_POPUP, for_menu as usize, for_title_w.as_ptr());
        }

        AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());

        // "Mode >" submenu
        let mode_menu: HMENU = CreatePopupMenu();
        if !mode_menu.is_null() {
            let display_flags = if snap.mode == AwakeMode::Display {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING
            };
            let system_flags = if snap.mode == AwakeMode::System {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING
            };
            let display_w = to_wide("Display (Keep screen & PC awake)");
            let system_w = to_wide("System (Keep PC awake, screen can turn off)");
            AppendMenuW(mode_menu, display_flags, CMD_MODE_DISPLAY, display_w.as_ptr());
            AppendMenuW(mode_menu, system_flags, CMD_MODE_SYSTEM, system_w.as_ptr());

            let mode_title_w = to_wide("Mode");
            AppendMenuW(menu, MF_POPUP, mode_menu as usize, mode_title_w.as_ptr());
        }

        // "Default Left-Click Duration >" submenu
        let def_menu: HMENU = CreatePopupMenu();
        if !def_menu.is_null() {
            let def_indef_flags = if snap.default_duration_minutes.is_none() {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING
            };
            let def_indef_w = to_wide("Indefinite");
            AppendMenuW(def_menu, def_indef_flags, CMD_DEFAULT_INDEFINITE, def_indef_w.as_ptr());
            for (idx, &mins) in snap.preset_minutes.iter().enumerate() {
                let flags = if snap.default_duration_minutes == Some(mins) {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING
                };
                let label_w = to_wide(&format_minutes_label(mins));
                AppendMenuW(def_menu, flags, CMD_DEFAULT_PRESET_BASE + idx, label_w.as_ptr());
            }
            AppendMenuW(def_menu, MF_SEPARATOR, 0, ptr::null());
            let def_custom_w = to_wide("Custom Default...");
            AppendMenuW(def_menu, MF_STRING, CMD_DEFAULT_CUSTOM, def_custom_w.as_ptr());

            let def_title_w = to_wide("Default Click Duration");
            AppendMenuW(menu, MF_POPUP, def_menu as usize, def_title_w.as_ptr());
        }

        AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());

        // Start Active on Launch
        let start_active_flags = if snap.start_active {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        let start_active_w = to_wide("Start Active on Launch");
        AppendMenuW(menu, start_active_flags, CMD_START_ACTIVE, start_active_w.as_ptr());

        // Start with Windows
        let autostart_flags = if autostart_enabled {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        let autostart_w = to_wide("Start with Windows");
        AppendMenuW(menu, autostart_flags, CMD_AUTOSTART, autostart_w.as_ptr());

        // Open Config File & Open Log File
        let open_cfg_w = to_wide("Open Config File");
        AppendMenuW(menu, MF_STRING, CMD_OPEN_CONFIG, open_cfg_w.as_ptr());

        let open_log_w = to_wide("Open Log File");
        AppendMenuW(menu, MF_STRING, CMD_OPEN_LOG, open_log_w.as_ptr());

        AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());

        // Exit
        let exit_w = to_wide("Exit");
        AppendMenuW(menu, MF_STRING, CMD_EXIT, exit_w.as_ptr());

        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(snap.hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_NONOTIFY | TPM_RETURNCMD,
            pt.x,
            pt.y,
            0,
            snap.hwnd,
            ptr::null(),
        );
        PostMessageW(snap.hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        cmd as usize
    };

    drop(_guard);

    if selected_cmd != 0 {
        handle_command(selected_cmd);
    }
}

/// Runs the Windows system tray application message loop.
pub fn run(initial_state: CaffeineState) -> Result<(), String> {
    logger::info(&format!(
        "Starting Cafinator tray loop ({})",
        initial_state.status_line(Instant::now())
    ));

    unsafe {
        let hinstance = GetModuleHandleW(ptr::null());
        let class_name = to_wide("CafinatorTrayWindowClass");
        let window_title = to_wide("Cafinator");

        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(tray_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: ptr::null_mut(),
            hCursor: ptr::null_mut(),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };

        if RegisterClassW(&wc) == 0 {
            let err = GetLastError();
            let msg = format!(
                "Failed to register Windows tray window class (GetLastError={}).",
                err
            );
            logger::error(&msg);
            return Err(msg);
        }

        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            window_title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance,
            ptr::null(),
        );
        if hwnd.is_null() {
            let err = GetLastError();
            let msg = format!("Failed to create hidden tray window (GetLastError={}).", err);
            logger::error(&msg);
            return Err(msg);
        }

        let taskbar_msg_name = to_wide("TaskbarCreated");
        let taskbar_created_msg = RegisterWindowMessageW(taskbar_msg_name.as_ptr());
        TASKBAR_CREATED_MSG.store(taskbar_created_msg, Ordering::SeqCst);

        let mut runtime = AppRuntime {
            hwnd,
            state: initial_state,
            power: PowerGuard::new(),
            icons: TrayIcons::create(),
        };
        runtime.power.apply(runtime.state.active, runtime.state.mode);

        RUNTIME.with(|cell| {
            *cell.borrow_mut() = Some(runtime);
        });

        // Add tray icon AFTER RUNTIME borrow is released
        add_tray_icon();

        // 1-second timer to update remaining countdown tooltip and expire timers
        SetTimer(hwnd, TICK_TIMER_ID, 1000, None);
        logger::info("Tray icon registered and message loop running");

        let mut msg: MSG = std::mem::zeroed();
        loop {
            let ret = GetMessageW(&mut msg, ptr::null_mut(), 0, 0);
            if ret == 0 {
                break;
            }
            if ret < 0 {
                logger::error(&format!(
                    "GetMessageW returned -1 (GetLastError={})",
                    GetLastError()
                ));
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        KillTimer(hwnd, TICK_TIMER_ID);
        let taken = RUNTIME.with(|cell| cell.try_borrow_mut().ok().and_then(|mut s| s.take()));
        if let Some(mut rt) = taken {
            let h = rt.hwnd;
            rt.power.release();
            remove_tray_icon_for_hwnd(h);
        }

        logger::info("Cafinator exited cleanly");
        Ok(())
    }
}

fn save_config_snapshot(cfg: &AppConfig) {
    if let Err(err) = cfg.save() {
        logger::warn(&format!("Failed to save config: {}", err));
    }
}

fn open_path_in_shell(path: &std::path::Path) {
    let op = to_wide("open");
    let file = to_wide(&path.to_string_lossy());
    unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn handle_command(cmd: usize) {
    match cmd {
        CMD_CUSTOM_DURATION => {
            let input = win_dialog::prompt_duration(
                "Cafinator — Keep Awake For",
                "Enter duration (e.g. 30, 45m, 1h 30m, 2h, or 0 for indefinite):",
                "30m",
            );
            if let Some(text) = input {
                match parse_duration(&text) {
                    Ok(Some(dur)) => {
                        with_runtime(|rt| rt.state.activate_for(dur, Instant::now()));
                        sync_power_and_tray();
                        logger::info(&format!("Activated custom duration: {}s", dur.as_secs()));
                    }
                    Ok(None) => {
                        with_runtime(|rt| rt.state.activate_indefinite());
                        sync_power_and_tray();
                        logger::info("Activated indefinite via custom duration dialog");
                    }
                    Err(err) => {
                        win_dialog::show_error("Invalid Duration", &err);
                    }
                }
            }
        }
        CMD_DEFAULT_CUSTOM => {
            let initial = with_runtime(|rt| {
                rt.state
                    .config
                    .default_duration_minutes
                    .map(|m| format!("{}m", m))
                    .unwrap_or_else(|| "60m".to_string())
            })
            .unwrap_or_else(|| "60m".to_string());

            let input = win_dialog::prompt_duration(
                "Cafinator — Default Click Duration",
                "Enter default duration for left-click (e.g. 30m, 2h, or 0 for indefinite):",
                &initial,
            );
            if let Some(text) = input {
                match parse_duration(&text) {
                    Ok(Some(dur)) => {
                        let mins = (dur.as_secs() + 59) / 60;
                        if let Some(cfg) = with_runtime(|rt| {
                            rt.state.set_default_duration(Some(mins.max(1)));
                            rt.state.config.clone()
                        }) {
                            save_config_snapshot(&cfg);
                            update_tray_icon();
                        }
                    }
                    Ok(None) => {
                        if let Some(cfg) = with_runtime(|rt| {
                            rt.state.set_default_duration(None);
                            rt.state.config.clone()
                        }) {
                            save_config_snapshot(&cfg);
                            update_tray_icon();
                        }
                    }
                    Err(err) => {
                        win_dialog::show_error("Invalid Duration", &err);
                    }
                }
            }
        }
        CMD_TOGGLE => {
            if let Some(status) = with_runtime(|rt| {
                let now = Instant::now();
                rt.state.toggle(now);
                rt.state.status_line(now)
            }) {
                sync_power_and_tray();
                logger::info(&format!("Toggled via menu: {}", status));
            }
        }
        CMD_INDEFINITE => {
            with_runtime(|rt| rt.state.activate_indefinite());
            sync_power_and_tray();
            logger::info("Activated indefinite mode");
        }
        CMD_MODE_DISPLAY => {
            if let Some(cfg) = with_runtime(|rt| {
                rt.state.set_mode(AwakeMode::Display);
                rt.state.config.clone()
            }) {
                save_config_snapshot(&cfg);
                sync_power_and_tray();
                logger::info("Mode switched to Display");
            }
        }
        CMD_MODE_SYSTEM => {
            if let Some(cfg) = with_runtime(|rt| {
                rt.state.set_mode(AwakeMode::System);
                rt.state.config.clone()
            }) {
                save_config_snapshot(&cfg);
                sync_power_and_tray();
                logger::info("Mode switched to System");
            }
        }
        CMD_DEFAULT_INDEFINITE => {
            if let Some(cfg) = with_runtime(|rt| {
                rt.state.set_default_duration(None);
                rt.state.config.clone()
            }) {
                save_config_snapshot(&cfg);
                update_tray_icon();
            }
        }
        CMD_START_ACTIVE => {
            if let Some(cfg) = with_runtime(|rt| {
                rt.state.config.start_active = !rt.state.config.start_active;
                rt.state.config.clone()
            }) {
                save_config_snapshot(&cfg);
            }
        }
        CMD_AUTOSTART => {
            let next = !autostart::is_enabled();
            if let Err(err) = autostart::set_enabled(next) {
                logger::error(&format!("Failed to update autostart: {}", err));
                win_dialog::show_error("Startup Setting Error", &err);
            } else {
                logger::info(&format!("Start with Windows set to {}", next));
            }
        }
        CMD_OPEN_CONFIG => {
            if let Some(cfg) = with_runtime(|rt| rt.state.config.clone()) {
                save_config_snapshot(&cfg);
            }
            open_path_in_shell(&AppConfig::config_path());
        }
        CMD_OPEN_LOG => {
            logger::info("Opening log file from tray menu");
            open_path_in_shell(&logger::log_path());
        }
        CMD_EXIT => {
            logger::info("Exit requested from tray menu");
            unsafe {
                PostQuitMessage(0);
            }
        }
        c if c >= CMD_PRESET_BASE && c < CMD_DEFAULT_PRESET_BASE => {
            let idx = c - CMD_PRESET_BASE;
            if let Some(mins) = with_runtime(|rt| {
                rt.state.config.preset_minutes.get(idx).copied().map(|m| {
                    rt.state
                        .activate_for(Duration::from_secs(m * 60), Instant::now());
                    m
                })
            })
            .flatten()
            {
                sync_power_and_tray();
                logger::info(&format!("Activated preset: {} minutes", mins));
            }
        }
        c if c >= CMD_DEFAULT_PRESET_BASE => {
            let idx = c - CMD_DEFAULT_PRESET_BASE;
            if let Some(cfg) = with_runtime(|rt| {
                rt.state.config.preset_minutes.get(idx).copied().map(|m| {
                    rt.state.set_default_duration(Some(m));
                    rt.state.config.clone()
                })
            })
            .flatten()
            {
                save_config_snapshot(&cfg);
                update_tray_icon();
            }
        }
        _ => {}
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let result = catch_unwind(AssertUnwindSafe(|| {
        // Handle explorer.exe restart (TaskbarCreated) without touching RefCell
        let taskbar_msg = TASKBAR_CREATED_MSG.load(Ordering::Relaxed);
        if taskbar_msg != 0 && msg == taskbar_msg {
            logger::info("TaskbarCreated received; re-registering tray icon");
            add_tray_icon();
            return 0;
        }

        match msg {
            WM_TRAY_ICON => {
                let event = (lparam & 0xFFFF) as u32;
                match event {
                    WM_LBUTTONUP => {
                        if let Some(status) = with_runtime(|rt| {
                            let now = Instant::now();
                            rt.state.toggle(now);
                            rt.state.status_line(now)
                        }) {
                            sync_power_and_tray();
                            logger::info(&format!("Left-click toggle: {}", status));
                        }
                    }
                    WM_RBUTTONUP | WM_CONTEXTMENU => {
                        show_context_menu();
                    }
                    _ => {}
                }
                return 0;
            }
            WM_COMMAND => {
                let cmd = wparam & 0xFFFF;
                handle_command(cmd);
                return 0;
            }
            WM_TIMER if wparam == TICK_TIMER_ID => {
                let outcome = with_runtime(|rt| {
                    let now = Instant::now();
                    let expired = rt.state.tick(now);
                    let needs_tooltip_refresh = rt.state.active && rt.state.expires_at.is_some();
                    (expired, needs_tooltip_refresh)
                });
                if let Some((expired, needs_tooltip_refresh)) = outcome {
                    if expired {
                        logger::info("Awake timer expired; releasing wake lock");
                        sync_power_and_tray();
                    } else if needs_tooltip_refresh {
                        update_tray_icon();
                    }
                }
                return 0;
            }
            WM_ENDSESSION => {
                if wparam != 0 {
                    logger::info("Windows session ending; releasing wake lock");
                    with_runtime(|rt| rt.power.release());
                    remove_tray_icon_for_hwnd(hwnd);
                }
                return 0;
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                return 0;
            }
            _ => {}
        }

        DefWindowProcW(hwnd, msg, wparam, lparam)
    }));

    match result {
        Ok(val) => val,
        Err(_) => {
            logger::error("Caught panic inside tray_wnd_proc");
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
    }
}
