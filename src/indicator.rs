use std::cell::Cell;
use std::time::Instant;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CombineRgn, CreateFontW, CreateRectRgn,
    CreateSolidBrush, DC_BRUSH, DEFAULT_CHARSET, DT_SINGLELINE, DT_VCENTER, DeleteObject,
    DrawTextW, EndPaint, FW_SEMIBOLD, FillRect, GetStockObject, HBRUSH, InvalidateRect,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, RGN_DIFF, SelectObject, SetBkMode, SetDCBrushColor,
    SetTextColor, SetWindowRgn, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, IDC_HAND, LWA_ALPHA,
    LoadCursorW, MA_NOACTIVATE, PostMessageW, RegisterClassW, SW_SHOWNOACTIVATE,
    SetLayeredWindowAttributes, SetTimer, SetWindowDisplayAffinity, ShowWindow,
    USER_DEFAULT_SCREEN_DPI, WDA_EXCLUDEFROMCAPTURE, WINDOW_EX_STYLE, WM_APP, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_PAINT, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, Result, w};

use crate::geometry::Rect;
use crate::recording;

const COLOR: COLORREF = COLORREF(0x003C_3CE6);

const WM_STARTED: u32 = WM_APP;
const BACKGROUND: COLORREF = COLORREF(0x0020_2020);
const FOREGROUND: COLORREF = COLORREF(0x00FF_FFFF);
const BORDER: i32 = 3;
const BUTTON_SIZE: (i32, i32) = (116, 34);
const BUTTON_GAP: i32 = 8;
const REFRESH_MILLISECONDS: u32 = 250;

thread_local! {
    static PHASE: Cell<Phase> = const { Cell::new(Phase::Starting) };
    static CLASSES_REGISTERED: Cell<bool> = const { Cell::new(false) };
    static BORDER_WINDOW: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
}

#[derive(Clone, Copy)]
enum Phase {
    Starting,
    Running(Instant),
    Saving,
}

impl Phase {
    fn label(self) -> String {
        match self {
            Self::Starting => "Starting…".into(),
            Self::Running(since) => {
                let seconds = since.elapsed().as_secs();
                format!("Stop  {}:{:02}", seconds / 60, seconds % 60)
            }
            Self::Saving => "Saving…".into(),
        }
    }
}

pub struct Indicator {
    border: HWND,
    button: HWND,
}

impl Indicator {
    pub fn show(area: Rect, monitor: Rect, work_area: Rect, dpi: u32) -> Result<Self> {
        register_classes()?;
        PHASE.set(Phase::Starting);
        let border = create_border(area, monitor)?;
        BORDER_WINDOW.set(border);
        let button = create_button(area, work_area, dpi).inspect_err(|_| {
            let _ = unsafe { DestroyWindow(border) };
        })?;
        Ok(Self { border, button })
    }

    pub fn starter(&self) -> impl FnOnce() + Send + use<> {
        let button = self.button.0 as isize;
        move || {
            let button = HWND(button as *mut _);
            let _ = unsafe { PostMessageW(Some(button), WM_STARTED, WPARAM(0), LPARAM(0)) };
        }
    }

    pub fn saving(&self) {
        PHASE.set(Phase::Saving);
        let _ = unsafe { InvalidateRect(Some(self.button), None, false) };
    }
}

impl Drop for Indicator {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.border);
            let _ = DestroyWindow(self.button);
        }
    }
}

fn register_classes() -> Result<()> {
    if CLASSES_REGISTERED.replace(true) {
        return Ok(());
    }
    unsafe {
        let module = GetModuleHandleW(None)?;
        let border = WNDCLASSW {
            lpfnWndProc: Some(on_border_message),
            hInstance: module.into(),
            hbrBackground: CreateSolidBrush(COLOR),
            lpszClassName: w!("QuicksnipRecordingBorder"),
            ..Default::default()
        };
        RegisterClassW(&raw const border);
        let button = WNDCLASSW {
            lpfnWndProc: Some(on_button_message),
            hInstance: module.into(),
            hCursor: LoadCursorW(None, IDC_HAND)?,
            lpszClassName: w!("QuicksnipStopButton"),
            ..Default::default()
        };
        RegisterClassW(&raw const button);
    }
    Ok(())
}

fn create_window(class: PCWSTR, title: PCWSTR, style: WINDOW_EX_STYLE, area: Rect) -> Result<HWND> {
    unsafe {
        let window = CreateWindowExW(
            style | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            title,
            WS_POPUP,
            area.left,
            area.top,
            area.width(),
            area.height(),
            None,
            None,
            Some(GetModuleHandleW(None)?.into()),
            None,
        )?;
        let _ = SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE);
        Ok(window)
    }
}

fn create_border(area: Rect, monitor: Rect) -> Result<HWND> {
    let outer = area.grown(BORDER);
    let outer = Rect {
        left: outer.left.max(monitor.left),
        top: outer.top.max(monitor.top),
        right: outer.right.min(monitor.right),
        bottom: outer.bottom.min(monitor.bottom),
    };
    let window = create_window(
        w!("QuicksnipRecordingBorder"),
        w!("Quicksnip recording"),
        WS_EX_LAYERED | WS_EX_TRANSPARENT,
        outer,
    )?;
    let (width, height) = (outer.width(), outer.height());
    unsafe {
        let ring = CreateRectRgn(0, 0, width, height);
        let hole = CreateRectRgn(BORDER, BORDER, width - BORDER, height - BORDER);
        CombineRgn(Some(ring), Some(ring), Some(hole), RGN_DIFF);
        let _ = DeleteObject(hole.into());
        SetWindowRgn(window, Some(ring), false);
        let _ = SetLayeredWindowAttributes(window, COLORREF(0), u8::MAX, LWA_ALPHA);
    }
    Ok(window)
}

fn create_button(area: Rect, work_area: Rect, dpi: u32) -> Result<HWND> {
    let scale = |value: i32| value * dpi as i32 / USER_DEFAULT_SCREEN_DPI as i32;
    let size = (scale(BUTTON_SIZE.0), scale(BUTTON_SIZE.1));
    let window = create_window(
        w!("QuicksnipStopButton"),
        w!("Stop recording"),
        WINDOW_EX_STYLE::default(),
        area.label_corner(size, scale(BUTTON_GAP), work_area),
    )?;
    unsafe {
        let corners = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const corners).cast(),
            size_of_val(&corners) as u32,
        );
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
    }
    Ok(window)
}

unsafe extern "system" fn on_border_message(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

unsafe extern "system" fn on_button_message(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_STARTED => {
            if matches!(PHASE.get(), Phase::Starting) {
                PHASE.set(Phase::Running(Instant::now()));
                unsafe {
                    let _ = ShowWindow(BORDER_WINDOW.get(), SW_SHOWNOACTIVATE);
                    let _ = InvalidateRect(Some(window), None, false);
                    SetTimer(Some(window), 1, REFRESH_MILLISECONDS, None);
                }
            }
        }
        WM_TIMER => {
            let _ = unsafe { InvalidateRect(Some(window), None, false) };
        }
        WM_LBUTTONUP => {
            recording::stop();
        }
        WM_PAINT => paint_button(window),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

fn paint_button(window: HWND) {
    let mut paint = PAINTSTRUCT::default();
    let mut label: Vec<u16> = PHASE.get().label().encode_utf16().collect();
    unsafe {
        let target = BeginPaint(window, &raw mut paint);
        let mut area = RECT::default();
        let _ = GetClientRect(window, &raw mut area);
        let brush = HBRUSH(GetStockObject(DC_BRUSH).0);
        SetDCBrushColor(target, BACKGROUND);
        FillRect(target, &raw const area, brush);

        let height = area.bottom;
        let icon = height / 3;
        let square = Rect {
            left: icon,
            top: icon,
            right: icon * 2,
            bottom: icon * 2,
        };
        SetDCBrushColor(target, COLOR);
        FillRect(target, &square.into(), brush);

        let font = CreateFontW(
            -height * 2 / 5,
            0,
            0,
            0,
            FW_SEMIBOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI"),
        );
        let previous = SelectObject(target, font.into());
        SetBkMode(target, TRANSPARENT);
        SetTextColor(target, FOREGROUND);
        area.left = icon * 3;
        DrawTextW(
            target,
            &mut label,
            &raw mut area,
            DT_SINGLELINE | DT_VCENTER,
        );
        SelectObject(target, previous);
        let _ = DeleteObject(font.into());
        let _ = EndPaint(window, &raw const paint);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn button_counts_minutes_and_seconds() {
        let since = Instant::now().checked_sub(Duration::from_secs(65)).unwrap();
        assert_eq!(Phase::Running(since).label(), "Stop  1:05");
    }
}
