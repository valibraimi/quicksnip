use std::cell::RefCell;
use std::error::Error;
use std::thread;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAK, DWMWA_TRANSITIONS_FORCEDISABLED, DWMWINDOWATTRIBUTE, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, DC_BRUSH, EndPaint, ExcludeClipRect, FrameRect, GetStockObject, HBRUSH,
    InvalidateRect, MONITOR_DEFAULTTONEAREST, MonitorFromPoint, PAINTSTRUCT, RDW_INVALIDATE,
    RDW_UPDATENOW, RedrawWindow, SetDCBrushColor, WHITE_BRUSH,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics,
    HWND_TOPMOST, IDC_CROSS, LoadCursorW, MA_NOACTIVATE, MSG, PostQuitMessage, RegisterClassW,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_HIDE,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos, ShowWindow, USER_DEFAULT_SCREEN_DPI,
    WM_CAPTURECHANGED, WM_DESTROY, WM_DISPLAYCHANGE, WM_ENDSESSION, WM_ERASEBKGND, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONUP, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{BOOL, Result, w};

use crate::geometry::{Point, Rect};
use crate::hotkey::{self, WM_CANCEL, WM_RECORD, WM_SNIP};
use crate::image::Image;
use crate::recording::{self, WM_RECORDED};
use crate::surface::Surface;
use crate::{output, report, trace};

const BORDER: i32 = 1;

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Snip,
    Record,
}

struct Session {
    purpose: Purpose,
    origin: Point,
    screen: Surface,
    dimmed: Surface,
    drag: Option<Drag>,
}

#[derive(Clone, Copy)]
struct Drag {
    from: Point,
    to: Point,
}

impl Session {
    fn selection(&self) -> Option<Rect> {
        self.drag.map(|drag| {
            Rect::covering(drag.from, drag.to).clamped(self.screen.width(), self.screen.height())
        })
    }

    fn set_drag(&mut self, window: HWND, drag: Option<Drag>) {
        let before = self.selection();
        self.drag = drag;
        let after = self.selection();
        let changed = match (before, after) {
            (Some(before), Some(after)) => Some(before.union(after)),
            (before, after) => before.or(after),
        };
        if let Some(changed) = changed {
            let area = changed.grown(BORDER).into();
            let _ = unsafe { InvalidateRect(Some(window), Some(&raw const area), false) };
        }
    }
}

pub fn create() -> Result<HWND> {
    unsafe {
        let module = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: module.into(),
            hCursor: LoadCursorW(None, IDC_CROSS)?,
            lpszClassName: w!("QuicksnipOverlay"),
            ..Default::default()
        };
        RegisterClassW(&raw const class);
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.lpszClassName,
            w!("Quicksnip"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(module.into()),
            None,
        )?;
        set_attribute(window, DWMWA_TRANSITIONS_FORCEDISABLED, true)?;
        set_attribute(window, DWMWA_CLOAK, true)?;
        Ok(window)
    }
}

pub fn run_message_loop() {
    let mut message = MSG::default();
    unsafe {
        while GetMessageW(&raw mut message, None, 0, 0).as_bool() {
            DispatchMessageW(&raw const message);
        }
    }
}

unsafe extern "system" fn on_message(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_SNIP => request(window, Purpose::Snip, lparam),
        WM_RECORD => {
            if !recording::stop() {
                request(window, Purpose::Record, lparam);
            }
        }
        WM_RECORDED => deliver_recording(window),
        WM_ENDSESSION => {
            if wparam.0 != 0 && recording::stop() {
                deliver_recording(window);
            }
        }
        WM_CANCEL | WM_RBUTTONUP | WM_DISPLAYCHANGE => {
            if is_open() {
                close(window);
            }
        }
        WM_LBUTTONDOWN => {
            unsafe { SetCapture(window) };
            let point = cursor(lparam);
            with_session(|session| {
                session.set_drag(
                    window,
                    Some(Drag {
                        from: point,
                        to: point,
                    }),
                );
            });
        }
        WM_MOUSEMOVE => {
            with_session(|session| track(session, window, cursor(lparam)));
        }
        WM_LBUTTONUP => finish(window, cursor(lparam)),
        WM_CAPTURECHANGED => {
            with_session(|session| session.set_drag(window, None));
        }
        WM_PAINT => paint(window),
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

fn request(window: HWND, purpose: Purpose, lparam: LPARAM) {
    if !is_open()
        && let Err(error) = open(window, purpose, lparam.0 as i64)
    {
        close(window);
        report(&error);
    }
}

fn open(window: HWND, purpose: Purpose, requested_at: i64) -> Result<()> {
    let area = virtual_screen();
    let screen = Surface::of_screen(area)?;
    let dimmed = screen.dimmed()?;
    SESSION.set(Some(Session {
        purpose,
        origin: Point {
            x: area.left,
            y: area.top,
        },
        screen,
        dimmed,
        drag: None,
    }));
    unsafe {
        SetWindowPos(
            window,
            Some(HWND_TOPMOST),
            area.left,
            area.top,
            area.width(),
            area.height(),
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )?;
        let _ = RedrawWindow(Some(window), None, None, RDW_INVALIDATE | RDW_UPDATENOW);
    }
    set_attribute(window, DWMWA_CLOAK, false)?;
    hotkey::set_overlay_open(true);
    trace::overlay_visible(requested_at);
    Ok(())
}

fn close(window: HWND) {
    hotkey::set_overlay_open(false);
    SESSION.set(None);
    let _ = set_attribute(window, DWMWA_CLOAK, true);
    unsafe {
        let _ = ReleaseCapture();
        let _ = ShowWindow(window, SW_HIDE);
    }
}

fn finish(window: HWND, point: Point) {
    match with_session(|session| session.purpose) {
        Some(Purpose::Snip) => finish_snip(window, point),
        Some(Purpose::Record) => start_recording(window, point),
        None => {}
    }
}

fn start_recording(window: HWND, point: Point) {
    let area = with_session(|session| {
        track(session, window, point);
        let selection = session.selection().filter(|area| !area.is_click())?;
        Some(selection.moved(session.origin.x, session.origin.y))
    });
    let Some(area) = area.flatten() else {
        let _ = unsafe { ReleaseCapture() };
        return;
    };
    close(window);
    if let Err(error) = recording::start(window, area) {
        report(&error);
    }
}

fn deliver_recording(window: HWND) {
    match recording::take_result() {
        Some(Ok(path)) => {
            if let Err(error) = output::copy_file_to_clipboard(window, &path) {
                report(&error);
            }
        }
        Some(Err(error)) => report(error.as_ref()),
        None => {}
    }
}

fn finish_snip(window: HWND, point: Point) {
    let dpi = dpi_at_cursor();
    let image = with_session(|session| {
        track(session, window, point);
        let selection = session.selection().filter(|area| !area.is_click())?;
        let stride = session.screen.width() as usize;
        Some(Image::cropped(
            session.screen.pixels(),
            stride,
            selection,
            dpi,
        ))
    });
    let Some(image) = image.flatten() else {
        let _ = unsafe { ReleaseCapture() };
        return;
    };
    close(window);
    if let Err(error) = output::copy_to_clipboard(window, &image) {
        report(&error);
    }
    thread::spawn(move || {
        if let Err(error) = output::save(&image) {
            report(error.as_ref() as &dyn Error);
        }
    });
}

fn track(session: &mut Session, window: HWND, to: Point) {
    if let Some(drag) = session.drag {
        session.set_drag(window, Some(Drag { to, ..drag }));
    }
}

fn paint(window: HWND) {
    let mut paint = PAINTSTRUCT::default();
    let target = unsafe { BeginPaint(window, &raw mut paint) };
    with_session(|session| {
        if let Some(selection) = session.selection() {
            session.screen.draw(target, selection);
            let frame = selection.grown(BORDER);
            unsafe {
                let brush = match session.purpose {
                    Purpose::Snip => GetStockObject(WHITE_BRUSH),
                    Purpose::Record => {
                        SetDCBrushColor(target, recording::COLOR);
                        GetStockObject(DC_BRUSH)
                    }
                };
                let brush = HBRUSH(brush.0);
                FrameRect(target, &frame.into(), brush);
                ExcludeClipRect(target, frame.left, frame.top, frame.right, frame.bottom);
            }
        }
        let dirty = Rect {
            left: paint.rcPaint.left,
            top: paint.rcPaint.top,
            right: paint.rcPaint.right,
            bottom: paint.rcPaint.bottom,
        };
        session.dimmed.draw(target, dirty);
    });
    let _ = unsafe { EndPaint(window, &raw const paint) };
}

fn is_open() -> bool {
    SESSION.with_borrow(Option::is_some)
}

fn with_session<T>(action: impl FnOnce(&mut Session) -> T) -> Option<T> {
    SESSION.with_borrow_mut(|session| session.as_mut().map(action))
}

fn cursor(lparam: LPARAM) -> Point {
    Point {
        x: i32::from(lparam.0 as i16),
        y: i32::from((lparam.0 >> 16) as i16),
    }
}

fn dpi_at_cursor() -> u32 {
    let mut position = POINT::default();
    let (mut dpi, mut vertical) = (USER_DEFAULT_SCREEN_DPI, USER_DEFAULT_SCREEN_DPI);
    unsafe {
        let _ = GetCursorPos(&raw mut position);
        let monitor = MonitorFromPoint(position, MONITOR_DEFAULTTONEAREST);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &raw mut dpi, &raw mut vertical);
    }
    dpi
}

fn virtual_screen() -> Rect {
    unsafe {
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        Rect {
            left,
            top,
            right: left + GetSystemMetrics(SM_CXVIRTUALSCREEN),
            bottom: top + GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    }
}

fn set_attribute(window: HWND, attribute: DWMWINDOWATTRIBUTE, enabled: bool) -> Result<()> {
    let value = BOOL::from(enabled);
    unsafe {
        DwmSetWindowAttribute(
            window,
            attribute,
            (&raw const value).cast(),
            size_of::<BOOL>() as u32,
        )
    }
}
