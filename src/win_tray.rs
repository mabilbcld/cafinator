#![cfg(windows)]

use crate::autostart;
use crate::config::{AppConfig, AwakeMode};
use crate::duration::{format_minutes_label, parse_duration};
use crate::icon::{render_icon_rgba, ICON_SIZE};
use crate::power::PowerGuard;
use crate::state::{CaffeineState, IconState};
use crate::win_dialog;
use std::cell::RefCell;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, GetDC, ReleaseDC, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HBITMAP,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DispatchMessageW, GetCursorPos, GetMessageW, KillTimer,
    PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow,
    SetTimer, TrackPopupMenu, TranslateMessage, HICON, HMENU, ICONINFO, MF_CHECKED, MF_DISABLED,
    MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MSG, SW_SHOWNORMAL, TPM_BOTTOMALIGN,
    TPM_LEFTALIGN, TPM_RIGHTBUTTON, WM_APP, WM_COMMAND, WM_CONTEXTMENU, WM_DESTROY,
    WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WM_TIMER, WNDCLASSW,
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
const CMD_EXIT: usize = 1011;

// Dynamic preset ranges
const CMD_PRESET_BASE: usize = 2000;
const CMD_DEFAULT_PRESET_BASE: usize = 3000;

struct TrayIcons {
    inactive: HICON,
    active_indefinite: HICON,
    active_timed: HICON,
}

impl TrayIcons {
    unsafe fn create() -> Self {
        Self {
            inactive: rgba_to_hicon(&render_icon_rgba(IconState::Inactive)),
            active_indefinite: rgba_to_hicon(&render_icon_rgba(IconState::ActiveIndefinite)),
            active_timed: rgba_to_hicon(&render_icon_rgba(IconState::ActiveTimed)),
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
    taskbar_created_msg: u32,
}

thread_local! {
    static RUNTIME: RefCell<Option<AppRuntime>> = const { RefCell::new(None) };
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

    let mask_bmp: HBITMAP = CreateBitmap(ICON_SIZE as i32, ICON_SIZE as i32, 1, 1, ptr::null());

    let icon_info = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask_bmp,
        hbmColor: color_bmp,
    };

    let hicon = CreateIconIndirect(&icon_info);

    DeleteObject(color_bmp as _);
    if !mask_bmp.is_null() {
        DeleteObject(mask_bmp as _);
    }

    hicon
}

impl AppRuntime {
    unsafe fn make_nid(&self, now: Instant) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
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

    unsafe fn add_tray_icon(&self) {
        let nid = self.make_nid(Instant::now());
        Shell_NotifyIconW(NIM_ADD, &nid);
    }

    unsafe fn update_tray_icon(&self) {
        let nid = self.make_nid(Instant::now());
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }

    unsafe fn remove_tray_icon(&self) {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = TRAY_ICON_ID;
        Shell_NotifyIconW(NIM_DELETE, &nid);
    }

    unsafe fn sync_power_and_tray(&mut self) {
        self.power.apply(self.state.active, self.state.mode);
        self.update_tray_icon();
    }

    unsafe fn show_context_menu(&self) {
        let now = Instant::now();
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }

        // Status header (disabled)
        let status_w = to_wide(&self.state.status_line(now));
        AppendMenuW(menu, MF_STRING | MF_DISABLED | MF_GRAYED, 0, status_w.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());

        // Primary toggle
        let toggle_label = if self.state.active {
            "Pause (Release Wake Lock)"
        } else {
            "Keep Awake Now"
        };
        let toggle_w = to_wide(toggle_label);
        AppendMenuW(menu, MF_STRING, CMD_TOGGLE, toggle_w.as_ptr());

        // Indefinite option
        let indef_flags = if self.state.active && self.state.expires_at.is_none() {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        let indef_w = to_wide("Keep Awake Indefinitely");
        AppendMenuW(menu, indef_flags, CMD_INDEFINITE, indef_w.as_ptr());

        // "Keep Awake For >" submenu
        let for_menu: HMENU = CreatePopupMenu();
        for (idx, &mins) in self.state.config.preset_minutes.iter().enumerate() {
            let label_w = to_wide(&format_minutes_label(mins));
            AppendMenuW(for_menu, MF_STRING, CMD_PRESET_BASE + idx, label_w.as_ptr());
        }
        AppendMenuW(for_menu, MF_SEPARATOR, 0, ptr::null());
        let custom_w = to_wide("Custom Duration...");
        AppendMenuW(for_menu, MF_STRING, CMD_CUSTOM_DURATION, custom_w.as_ptr());

        let for_title_w = to_wide("Keep Awake For");
        AppendMenuW(menu, MF_POPUP, for_menu as usize, for_title_w.as_ptr());

        AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());

        // "Mode >" submenu
        let mode_menu: HMENU = CreatePopupMenu();
        let display_flags = if self.state.mode == AwakeMode::Display {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        let system_flags = if self.state.mode == AwakeMode::System {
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

        // "Default Left-Click Duration >" submenu
        let def_menu: HMENU = CreatePopupMenu();
        let def_indef_flags = if self.state.config.default_duration_minutes.is_none() {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        let def_indef_w = to_wide("Indefinite");
        AppendMenuW(def_menu, def_indef_flags, CMD_DEFAULT_INDEFINITE, def_indef_w.as_ptr());
        for (idx, &mins) in self.state.config.preset_minutes.iter().enumerate() {
            let flags = if self.state.config.default_duration_minutes == Some(mins) {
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

        AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());

        // Start Active on Launch
        let start_active_flags = if self.state.config.start_active {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        let start_active_w = to_wide("Start Active on Launch");
        AppendMenuW(menu, start_active_flags, CMD_START_ACTIVE, start_active_w.as_ptr());

        // Start with Windows
        let autostart_flags = if autostart::is_enabled() {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        let autostart_w = to_wide("Start with Windows");
        AppendMenuW(menu, autostart_flags, CMD_AUTOSTART, autostart_w.as_ptr());

        // Open Config File
        let open_cfg_w = to_wide("Open Config File");
        AppendMenuW(menu, MF_STRING, CMD_OPEN_CONFIG, open_cfg_w.as_ptr());

        AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());

        // Exit
        let exit_w = to_wide("Exit");
        AppendMenuW(menu, MF_STRING, CMD_EXIT, exit_w.as_ptr());

        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(self.hwnd);
        TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            self.hwnd,
            ptr::null(),
        );
        PostMessageW(self.hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
    }
}

/// Runs the Windows system tray application message loop.
pub fn run(initial_state: CaffeineState) -> Result<(), String> {
    unsafe {
        let hinstance = GetModuleHandleW(ptr::null());
        let class_name = to_wide("CaffeineRSTrayWindowClass");
        let window_title = to_wide("Caffeine-RS");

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
            return Err("Failed to register Windows tray window class.".to_string());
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
            return Err("Failed to create hidden tray window.".to_string());
        }

        let taskbar_msg_name = to_wide("TaskbarCreated");
        let taskbar_created_msg = RegisterWindowMessageW(taskbar_msg_name.as_ptr());

        let mut runtime = AppRuntime {
            hwnd,
            state: initial_state,
            power: PowerGuard::new(),
            icons: TrayIcons::create(),
            taskbar_created_msg,
        };

        runtime.power.apply(runtime.state.active, runtime.state.mode);
        runtime.add_tray_icon();

        RUNTIME.with(|cell| {
            *cell.borrow_mut() = Some(runtime);
        });

        // 1-second timer to update remaining countdown tooltip and expire timers
        SetTimer(hwnd, TICK_TIMER_ID, 1000, None);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        KillTimer(hwnd, TICK_TIMER_ID);
        RUNTIME.with(|cell| {
            if let Some(mut rt) = cell.borrow_mut().take() {
                rt.power.release();
                rt.remove_tray_icon();
            }
        });

        Ok(())
    }
}

fn handle_command(cmd: usize) {
    // Actions that open modal dialogs must run outside the RUNTIME RefCell borrow
    if cmd == CMD_CUSTOM_DURATION {
        let input = win_dialog::prompt_duration(
            "Caffeine — Keep Awake For",
            "Enter duration (e.g. 30, 45m, 1h 30m, 2h, or 0 for indefinite):",
            "30m",
        );
        if let Some(text) = input {
            match parse_duration(&text) {
                Ok(Some(dur)) => {
                    RUNTIME.with(|cell| {
                        if let Some(ref mut rt) = *cell.borrow_mut() {
                            rt.state.activate_for(dur, Instant::now());
                            unsafe { rt.sync_power_and_tray() };
                        }
                    });
                }
                Ok(None) => {
                    RUNTIME.with(|cell| {
                        if let Some(ref mut rt) = *cell.borrow_mut() {
                            rt.state.activate_indefinite();
                            unsafe { rt.sync_power_and_tray() };
                        }
                    });
                }
                Err(err) => {
                    win_dialog::show_error("Invalid Duration", &err);
                }
            }
        }
        return;
    }

    if cmd == CMD_DEFAULT_CUSTOM {
        let initial = RUNTIME.with(|cell| {
            cell.borrow()
                .as_ref()
                .and_then(|rt| rt.state.config.default_duration_minutes)
                .map(|m| format!("{}m", m))
                .unwrap_or_else(|| "60m".to_string())
        });
        let input = win_dialog::prompt_duration(
            "Caffeine — Default Click Duration",
            "Enter default duration for left-click (e.g. 30m, 2h, or 0 for indefinite):",
            &initial,
        );
        if let Some(text) = input {
            match parse_duration(&text) {
                Ok(Some(dur)) => {
                    let mins = (dur.as_secs() + 59) / 60;
                    RUNTIME.with(|cell| {
                        if let Some(ref mut rt) = *cell.borrow_mut() {
                            rt.state.set_default_duration(Some(mins.max(1)));
                            let _ = rt.state.config.save();
                            unsafe { rt.update_tray_icon() };
                        }
                    });
                }
                Ok(None) => {
                    RUNTIME.with(|cell| {
                        if let Some(ref mut rt) = *cell.borrow_mut() {
                            rt.state.set_default_duration(None);
                            let _ = rt.state.config.save();
                            unsafe { rt.update_tray_icon() };
                        }
                    });
                }
                Err(err) => {
                    win_dialog::show_error("Invalid Duration", &err);
                }
            }
        }
        return;
    }

    RUNTIME.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(ref mut rt) = *borrow else {
            return;
        };

        unsafe {
            match cmd {
                CMD_TOGGLE => {
                    rt.state.toggle(Instant::now());
                    rt.sync_power_and_tray();
                }
                CMD_INDEFINITE => {
                    rt.state.activate_indefinite();
                    rt.sync_power_and_tray();
                }
                CMD_MODE_DISPLAY => {
                    rt.state.set_mode(AwakeMode::Display);
                    let _ = rt.state.config.save();
                    rt.sync_power_and_tray();
                }
                CMD_MODE_SYSTEM => {
                    rt.state.set_mode(AwakeMode::System);
                    let _ = rt.state.config.save();
                    rt.sync_power_and_tray();
                }
                CMD_DEFAULT_INDEFINITE => {
                    rt.state.set_default_duration(None);
                    let _ = rt.state.config.save();
                    rt.update_tray_icon();
                }
                CMD_START_ACTIVE => {
                    rt.state.config.start_active = !rt.state.config.start_active;
                    let _ = rt.state.config.save();
                }
                CMD_AUTOSTART => {
                    let next = !autostart::is_enabled();
                    if let Err(err) = autostart::set_enabled(next) {
                        win_dialog::show_error("Startup Setting Error", &err);
                    }
                }
                CMD_OPEN_CONFIG => {
                    let _ = rt.state.config.save();
                    let path = AppConfig::config_path();
                    let op = to_wide("open");
                    let file = to_wide(&path.to_string_lossy());
                    ShellExecuteW(
                        ptr::null_mut(),
                        op.as_ptr(),
                        file.as_ptr(),
                        ptr::null(),
                        ptr::null(),
                        SW_SHOWNORMAL,
                    );
                }
                CMD_EXIT => {
                    rt.power.release();
                    rt.remove_tray_icon();
                    PostQuitMessage(0);
                }
                c if c >= CMD_PRESET_BASE && c < CMD_DEFAULT_PRESET_BASE => {
                    let idx = c - CMD_PRESET_BASE;
                    if let Some(&mins) = rt.state.config.preset_minutes.get(idx) {
                        rt.state
                            .activate_for(Duration::from_secs(mins * 60), Instant::now());
                        rt.sync_power_and_tray();
                    }
                }
                c if c >= CMD_DEFAULT_PRESET_BASE => {
                    let idx = c - CMD_DEFAULT_PRESET_BASE;
                    if let Some(&mins) = rt.state.config.preset_minutes.get(idx) {
                        rt.state.set_default_duration(Some(mins));
                        let _ = rt.state.config.save();
                        rt.update_tray_icon();
                    }
                }
                _ => {}
            }
        }
    });
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Handle explorer.exe restart (TaskbarCreated)
    let is_taskbar_created = RUNTIME.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|rt| rt.taskbar_created_msg != 0 && msg == rt.taskbar_created_msg)
            .unwrap_or(false)
    });
    if is_taskbar_created {
        RUNTIME.with(|cell| {
            if let Some(ref rt) = *cell.borrow() {
                rt.add_tray_icon();
            }
        });
        return 0;
    }

    match msg {
        WM_TRAY_ICON => {
            let event = lparam as u32;
            match event {
                WM_LBUTTONUP => {
                    RUNTIME.with(|cell| {
                        if let Some(ref mut rt) = *cell.borrow_mut() {
                            rt.state.toggle(Instant::now());
                            rt.sync_power_and_tray();
                        }
                    });
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    RUNTIME.with(|cell| {
                        if let Some(ref rt) = *cell.borrow() {
                            rt.show_context_menu();
                        }
                    });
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
            RUNTIME.with(|cell| {
                if let Some(ref mut rt) = *cell.borrow_mut() {
                    let now = Instant::now();
                    let expired = rt.state.tick(now);
                    if expired {
                        rt.sync_power_and_tray();
                    } else if rt.state.active && rt.state.expires_at.is_some() {
                        rt.update_tray_icon();
                    }
                }
            });
            return 0;
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            return 0;
        }
        _ => {}
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}
