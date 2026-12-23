//! Thin wrappers around the handful of Win32 calls the app needs.

use std::{
    ffi::c_void,
    mem::size_of,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_C,
    VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU,
    VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowTextW, IsWindow, SetForegroundWindow,
};

/// Windows 11 rounded corners (DWMWA_WINDOW_CORNER_PREFERENCE = 33, DWMWCP_ROUND = 2).
/// Silently ignored on older Windows versions.
pub fn apply_rounded_corners(hwnd: *mut c_void) {
    unsafe {
        let pref: i32 = 2;
        let _ = DwmSetWindowAttribute(
            hwnd as HWND,
            33,
            &pref as *const i32 as *const c_void,
            size_of::<i32>() as u32,
        );
    }
}

pub fn foreground_window() -> isize {
    unsafe { GetForegroundWindow() as isize }
}

/// Window title of the current foreground window (diagnostics only).
pub fn foreground_title() -> String {
    unsafe {
        let h = GetForegroundWindow();
        if h.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 256];
        let len = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
        if len <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

pub fn focus_window(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        let h = hwnd as HWND;
        if !h.is_null() && IsWindow(h) != 0 {
            let _ = SetForegroundWindow(h);
        }
    }
}

fn any_modifier_down() -> bool {
    const KEYS: [u16; 11] = [
        VK_MENU, VK_LMENU, VK_RMENU, VK_SHIFT, VK_LSHIFT, VK_RSHIFT, VK_CONTROL, VK_LCONTROL,
        VK_RCONTROL, VK_LWIN, VK_RWIN,
    ];
    KEYS.iter().any(|k| unsafe { (GetAsyncKeyState(*k as i32) as u16 & 0x8000) != 0 })
}

/// After a global hotkey fires, the modifier keys (Alt, Shift, ...) are usually still
/// held down. Sending Ctrl+C at that moment would produce e.g. Ctrl+Alt+C instead.
/// Wait until the user lets go of all modifiers, bounded by `timeout`.
pub fn wait_modifiers_released(timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while any_modifier_down() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(8));
    }
}

fn key_input(vk: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Simulate Ctrl+C in whatever window currently has focus.
pub fn send_ctrl_c() {
    let inputs = [
        key_input(VK_CONTROL, false),
        key_input(VK_C, false),
        key_input(VK_C, true),
        key_input(VK_CONTROL, true),
    ];
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            size_of::<INPUT>() as i32,
        );
    }
}
