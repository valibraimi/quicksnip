use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::mpsc;
use std::thread;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_MENU, VK_R, VK_RWIN, VK_S, VK_SHIFT,
    VK_SNAPSHOT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, MSG, PostMessageW, SetWindowsHookExW,
    WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};
use windows::core::Result;

use crate::trace;

pub const WM_SNIP: u32 = WM_APP;
pub const WM_CANCEL: u32 = WM_APP + 1;
pub const WM_RECORD: u32 = WM_APP + 2;

const UNASSIGNED_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0xFF);

static TARGET: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static OVERLAY_OPEN: AtomicBool = AtomicBool::new(false);
static RECORD_KEY_HELD: AtomicBool = AtomicBool::new(false);

#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Copy)]
struct Modifiers {
    win: bool,
    shift: bool,
    ctrl: bool,
    alt: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Snip,
    Record,
    Cancel,
}

pub fn set_overlay_open(open: bool) {
    OVERLAY_OPEN.store(open, Ordering::Relaxed);
}

pub fn listen(target: HWND) -> Result<()> {
    TARGET.store(target.0, Ordering::Relaxed);
    let (installed, result) = mpsc::channel();
    thread::spawn(move || unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let hook = GetModuleHandleW(None).and_then(|module| {
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), Some(module.into()), 0)
        });
        let _ = installed.send(hook.map(|_| ()));
        let mut message = MSG::default();
        while GetMessageW(&raw mut message, None, 0, 0).as_bool() {}
    });
    result.recv().expect("hotkey thread reports its result")
}

unsafe extern "system" fn on_key(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let event = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let key = VIRTUAL_KEY(event.vkCode as u16);
        let is_press = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        let is_release = matches!(wparam.0 as u32, WM_KEYUP | WM_SYSKEYUP);
        if is_release && key == VK_R {
            RECORD_KEY_HELD.store(false, Ordering::Relaxed);
        }
        if is_press && matches!(key, VK_S | VK_R | VK_SNAPSHOT | VK_ESCAPE) {
            let modifiers = held_modifiers();
            let open = OVERLAY_OPEN.load(Ordering::Relaxed);
            if let Some(action) = action_for(key, modifiers, open) {
                if modifiers.win {
                    keep_start_menu_closed();
                }
                let is_repeat =
                    action == Action::Record && RECORD_KEY_HELD.swap(true, Ordering::Relaxed);
                if !is_repeat {
                    post(&action);
                }
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn action_for(key: VIRTUAL_KEY, held: Modifiers, overlay_open: bool) -> Option<Action> {
    let Modifiers {
        win,
        shift,
        ctrl,
        alt,
    } = held;
    match key {
        VK_ESCAPE if overlay_open => Some(Action::Cancel),
        VK_S if win && shift && !ctrl && !alt => Some(Action::Snip),
        VK_R if win && shift && !ctrl && !alt => Some(Action::Record),
        VK_SNAPSHOT if !win && !shift && !ctrl && !alt => Some(Action::Snip),
        _ => None,
    }
}

fn held_modifiers() -> Modifiers {
    let held = |key: VIRTUAL_KEY| unsafe { GetAsyncKeyState(i32::from(key.0)) } < 0;
    Modifiers {
        win: held(VK_LWIN) || held(VK_RWIN),
        shift: held(VK_SHIFT),
        ctrl: held(VK_CONTROL),
        alt: held(VK_MENU),
    }
}

fn keep_start_menu_closed() {
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: UNASSIGNED_KEY,
                dwFlags: KEYEVENTF_KEYUP,
                ..Default::default()
            },
        },
    };
    unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
}

fn post(action: &Action) {
    let message = match action {
        Action::Snip => WM_SNIP,
        Action::Record => WM_RECORD,
        Action::Cancel => WM_CANCEL,
    };
    let target = HWND(TARGET.load(Ordering::Relaxed));
    let _ = unsafe {
        PostMessageW(
            Some(target),
            message,
            WPARAM(0),
            LPARAM(trace::now() as isize),
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers {
        win: false,
        shift: false,
        ctrl: false,
        alt: false,
    };
    const WIN_SHIFT: Modifiers = Modifiers {
        win: true,
        shift: true,
        ..NONE
    };

    #[test]
    fn both_shortcuts_start_a_snip() {
        assert_eq!(action_for(VK_S, WIN_SHIFT, false), Some(Action::Snip));
        assert_eq!(action_for(VK_SNAPSHOT, NONE, false), Some(Action::Snip));
    }

    #[test]
    fn only_win_shift_r_records() {
        let win = Modifiers { win: true, ..NONE };
        assert_eq!(action_for(VK_R, WIN_SHIFT, false), Some(Action::Record));
        assert_eq!(action_for(VK_R, win, false), None);
        assert_eq!(action_for(VK_R, NONE, false), None);
    }

    #[test]
    fn other_combinations_pass_through() {
        let win = Modifiers { win: true, ..NONE };
        let alt = Modifiers { alt: true, ..NONE };
        let win_shift_ctrl = Modifiers {
            ctrl: true,
            ..WIN_SHIFT
        };
        assert_eq!(action_for(VK_S, NONE, false), None);
        assert_eq!(action_for(VK_S, win, false), None);
        assert_eq!(action_for(VK_S, win_shift_ctrl, false), None);
        assert_eq!(action_for(VK_SNAPSHOT, win, false), None);
        assert_eq!(action_for(VK_SNAPSHOT, alt, false), None);
    }

    #[test]
    fn escape_is_only_taken_while_the_overlay_is_open() {
        assert_eq!(action_for(VK_ESCAPE, NONE, true), Some(Action::Cancel));
        assert_eq!(action_for(VK_ESCAPE, NONE, false), None);
    }
}
