#![cfg(windows)]

use crate::logger;
use std::cell::RefCell;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;
use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, DeleteObject, GetStockObject, COLOR_BTNFACE, DEFAULT_CHARSET, DEFAULT_GUI_FONT,
    HFONT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::EM_SETSEL;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, GetWindowTextLengthW, GetWindowTextW, IsDialogMessageW, LoadCursorW,
    MessageBoxW, PostQuitMessage, RegisterClassW, SendMessageW, SetForegroundWindow, ShowWindow,
    TranslateMessage, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CS_HREDRAW, CS_VREDRAW, ES_AUTOHSCROLL,
    ES_LEFT, IDCANCEL, IDC_ARROW, IDOK, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MSG, SM_CXSCREEN,
    SM_CYSCREEN, SW_SHOW, WM_CLOSE, WM_COMMAND, WM_SETFONT, WNDCLASSW, WS_BORDER, WS_CAPTION,
    WS_CHILD, WS_EX_DLGMODALFRAME, WS_EX_TOPMOST, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE,
};

const EDIT_ID: usize = 101;
const DLG_CLASS: &str = "CafinatorDurationDialogClass";

struct DialogState {
    hwnd: HWND,
    done: bool,
    accepted: bool,
    result_text: String,
    edit_hwnd: HWND,
}

thread_local! {
    static DIALOG_STATE: RefCell<Option<DialogState>> = const { RefCell::new(None) };
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// Shows a native Windows modal input dialog for entering a custom duration string.
/// Returns `Some(text)` if the user clicked OK / pressed Enter, or `None` if cancelled.
pub fn prompt_duration(title: &str, prompt: &str, initial_value: &str) -> Option<String> {
    // Prevent re-entrant stacked dialogs: if one is already open, focus it instead.
    let existing_hwnd = DIALOG_STATE.with(|cell| {
        cell.try_borrow()
            .ok()
            .and_then(|opt| opt.as_ref().map(|s| s.hwnd))
    });
    if let Some(existing) = existing_hwnd {
        unsafe {
            SetForegroundWindow(existing);
        }
        return None;
    }

    unsafe {
        let hinstance = GetModuleHandleW(ptr::null());
        let class_name = to_wide(DLG_CLASS);

        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(dialog_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_BTNFACE + 1) as _,
            lpszMenuName: ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        RegisterClassW(&wc);

        let width = 380;
        let height = 165;
        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        let x = ((screen_w - width) / 2).max(0);
        let y = ((screen_h - height) / 2).max(0);

        let title_w = to_wide(title);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_DLGMODALFRAME,
            class_name.as_ptr(),
            title_w.as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
            x,
            y,
            width,
            height,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance,
            ptr::null(),
        );
        if hwnd.is_null() {
            logger::error(&format!(
                "CreateWindowExW for duration dialog failed (GetLastError={})",
                GetLastError()
            ));
            return None;
        }

        // Create a clean Segoe UI font (fall back to DEFAULT_GUI_FONT if creation fails)
        let font_face = to_wide("Segoe UI");
        let custom_font: HFONT = CreateFontW(
            -14,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            0,
            0,
            font_face.as_ptr(),
        );
        let font = if custom_font.is_null() {
            GetStockObject(DEFAULT_GUI_FONT) as HFONT
        } else {
            custom_font
        };

        let static_cls = to_wide("STATIC");
        let prompt_w = to_wide(prompt);
        let label = CreateWindowExW(
            0,
            static_cls.as_ptr(),
            prompt_w.as_ptr(),
            WS_CHILD | WS_VISIBLE,
            16,
            14,
            336,
            36,
            hwnd,
            ptr::null_mut(),
            hinstance,
            ptr::null(),
        );
        if !label.is_null() {
            SendMessageW(label, WM_SETFONT, font as WPARAM, 1);
        }

        let edit_cls = to_wide("EDIT");
        let init_w = to_wide(initial_value);
        let edit_hwnd = CreateWindowExW(
            0,
            edit_cls.as_ptr(),
            init_w.as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_LEFT as u32 | ES_AUTOHSCROLL as u32,
            16,
            56,
            336,
            26,
            hwnd,
            EDIT_ID as _,
            hinstance,
            ptr::null(),
        );
        if edit_hwnd.is_null() {
            logger::error(&format!(
                "CreateWindowExW for EDIT control failed (GetLastError={})",
                GetLastError()
            ));
            DestroyWindow(hwnd);
            if !custom_font.is_null() {
                DeleteObject(custom_font as _);
            }
            return None;
        }
        SendMessageW(edit_hwnd, WM_SETFONT, font as WPARAM, 1);

        let btn_cls = to_wide("BUTTON");
        let ok_w = to_wide("OK");
        let ok_btn = CreateWindowExW(
            0,
            btn_cls.as_ptr(),
            ok_w.as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
            184,
            94,
            80,
            28,
            hwnd,
            IDOK as _,
            hinstance,
            ptr::null(),
        );
        if !ok_btn.is_null() {
            SendMessageW(ok_btn, WM_SETFONT, font as WPARAM, 1);
        }

        let cancel_w = to_wide("Cancel");
        let cancel_btn = CreateWindowExW(
            0,
            btn_cls.as_ptr(),
            cancel_w.as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
            272,
            94,
            80,
            28,
            hwnd,
            IDCANCEL as _,
            hinstance,
            ptr::null(),
        );
        if !cancel_btn.is_null() {
            SendMessageW(cancel_btn, WM_SETFONT, font as WPARAM, 1);
        }

        DIALOG_STATE.with(|cell| {
            if let Ok(mut slot) = cell.try_borrow_mut() {
                *slot = Some(DialogState {
                    hwnd,
                    done: false,
                    accepted: false,
                    result_text: String::new(),
                    edit_hwnd,
                });
            }
        });

        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(edit_hwnd);
        SendMessageW(edit_hwnd, EM_SETSEL, 0, -1);

        let mut msg: MSG = std::mem::zeroed();
        loop {
            let is_done = DIALOG_STATE.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|opt| opt.as_ref().map(|s| s.done))
                    .unwrap_or(true)
            });
            if is_done {
                break;
            }
            let ret = GetMessageW(&mut msg, ptr::null_mut(), 0, 0);
            if ret == 0 {
                // Re-post WM_QUIT so the main tray loop also exits cleanly
                PostQuitMessage(msg.wParam as i32);
                break;
            }
            if ret < 0 {
                logger::error(&format!(
                    "GetMessageW in dialog failed (GetLastError={})",
                    GetLastError()
                ));
                break;
            }
            if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        DestroyWindow(hwnd);
        if !custom_font.is_null() {
            DeleteObject(custom_font as _);
        }

        DIALOG_STATE.with(|cell| {
            cell.try_borrow_mut()
                .ok()
                .and_then(|mut slot| slot.take())
                .and_then(|s| if s.accepted { Some(s.result_text) } else { None })
        })
    }
}

/// Shows a native Windows error message box.
pub fn show_error(title: &str, message: &str) {
    let title_w = to_wide(title);
    let msg_w = to_wide(message);
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            msg_w.as_ptr(),
            title_w.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

/// Shows a native Windows informational message box.
pub fn show_info(title: &str, message: &str) {
    let title_w = to_wide(title);
    let msg_w = to_wide(message);
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            msg_w.as_ptr(),
            title_w.as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

unsafe extern "system" fn dialog_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let result = catch_unwind(AssertUnwindSafe(|| {
        match msg {
            WM_COMMAND => {
                let id = (wparam & 0xFFFF) as i32;
                if id == IDOK {
                    DIALOG_STATE.with(|cell| {
                        if let Ok(mut slot) = cell.try_borrow_mut() {
                            if let Some(ref mut state) = *slot {
                                let len = GetWindowTextLengthW(state.edit_hwnd).max(0) as usize;
                                let mut buf = vec![0u16; len + 1];
                                let written = GetWindowTextW(
                                    state.edit_hwnd,
                                    buf.as_mut_ptr(),
                                    buf.len() as i32,
                                )
                                .max(0) as usize;
                                let text = String::from_utf16_lossy(&buf[..written.min(buf.len())]);
                                state.result_text = text;
                                state.accepted = true;
                                state.done = true;
                            }
                        }
                    });
                    return 0;
                } else if id == IDCANCEL {
                    DIALOG_STATE.with(|cell| {
                        if let Ok(mut slot) = cell.try_borrow_mut() {
                            if let Some(ref mut state) = *slot {
                                state.accepted = false;
                                state.done = true;
                            }
                        }
                    });
                    return 0;
                }
            }
            WM_CLOSE => {
                DIALOG_STATE.with(|cell| {
                    if let Ok(mut slot) = cell.try_borrow_mut() {
                        if let Some(ref mut state) = *slot {
                            state.accepted = false;
                            state.done = true;
                        }
                    }
                });
                return 0;
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }));

    match result {
        Ok(val) => val,
        Err(_) => {
            logger::error("Caught panic inside dialog_wnd_proc");
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
    }
}
