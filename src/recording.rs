use std::cell::{Cell, RefCell};
use std::error::Error;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgn, CreateSolidBrush, DeleteObject, GetMonitorInfoW, HMONITOR,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect, RGN_DIFF, SetWindowRgn,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, LWA_ALPHA, PostMessageW, RegisterClassW,
    SW_SHOWNOACTIVATE, SetLayeredWindowAttributes, SetWindowDisplayAffinity, ShowWindowAsync,
    WDA_EXCLUDEFROMCAPTURE, WM_APP, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{Result, w};

use crate::geometry::Rect;
use crate::{output, video};

pub const WM_RECORDED: u32 = WM_APP + 3;
pub const COLOR: COLORREF = COLORREF(0x003C_3CE6);

const BORDER: i32 = 3;

pub type Outcome = std::result::Result<PathBuf, Box<dyn Error + Send + Sync>>;

thread_local! {
    static ACTIVE: RefCell<Option<Recording>> = const { RefCell::new(None) };
    static CLASS_REGISTERED: Cell<bool> = const { Cell::new(false) };
}

struct Recording {
    stop: Arc<AtomicBool>,
    worker: JoinHandle<Outcome>,
    border: HWND,
}

pub fn start(owner: HWND, selection: Rect) -> Result<()> {
    let (monitor, bounds) = monitor_of(selection)?;
    let area = selection.fitted_for_video(bounds);
    let border = create_border(area, bounds)?;
    let stop = Arc::new(AtomicBool::new(false));
    let (owner, monitor, border_id) = (owner.0 as isize, monitor.0 as isize, border.0 as isize);
    let worker = thread::spawn({
        let stop = Arc::clone(&stop);
        move || {
            let crop = area.moved(-bounds.left, -bounds.top);
            let outcome = record(HMONITOR(monitor as *mut _), crop, &stop, || {
                let border = HWND(border_id as *mut _);
                let _ = unsafe { ShowWindowAsync(border, SW_SHOWNOACTIVATE) };
            });
            let owner = HWND(owner as *mut _);
            let _ = unsafe { PostMessageW(Some(owner), WM_RECORDED, WPARAM(0), LPARAM(0)) };
            outcome
        }
    });
    ACTIVE.set(Some(Recording {
        stop,
        worker,
        border,
    }));
    Ok(())
}

pub fn stop() -> bool {
    ACTIVE.with_borrow(|active| {
        active
            .as_ref()
            .inspect(|recording| recording.stop.store(true, Ordering::Relaxed))
            .is_some()
    })
}

pub fn take_result() -> Option<Outcome> {
    let recording = ACTIVE.take()?;
    let _ = unsafe { DestroyWindow(recording.border) };
    Some(
        recording
            .worker
            .join()
            .unwrap_or_else(|_| Err("The recording stopped unexpectedly".into())),
    )
}

fn record(monitor: HMONITOR, crop: Rect, stop: &AtomicBool, on_started: impl FnOnce()) -> Outcome {
    let path = output::new_recording()?;
    if let Err(error) = video::record(monitor, crop, &path, stop, on_started) {
        let _ = std::fs::remove_file(&path);
        return Err(error.into());
    }
    Ok(path)
}

fn monitor_of(area: Rect) -> Result<(HMONITOR, Rect)> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let monitor = MonitorFromRect(&area.into(), MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &raw mut info).ok()?;
        Ok((monitor, info.rcMonitor.into()))
    }
}

fn create_border(area: Rect, bounds: Rect) -> Result<HWND> {
    let outer = area.grown(BORDER);
    let outer = Rect {
        left: outer.left.max(bounds.left),
        top: outer.top.max(bounds.top),
        right: outer.right.min(bounds.right),
        bottom: outer.bottom.min(bounds.bottom),
    };
    unsafe {
        let module = GetModuleHandleW(None)?;
        let class_name = w!("QuicksnipRecordingBorder");
        if !CLASS_REGISTERED.replace(true) {
            let class = WNDCLASSW {
                lpfnWndProc: Some(on_message),
                hInstance: module.into(),
                hbrBackground: CreateSolidBrush(COLOR),
                lpszClassName: class_name,
                ..Default::default()
            };
            RegisterClassW(&raw const class);
        }
        let window = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name,
            w!("Quicksnip recording"),
            WS_POPUP,
            outer.left,
            outer.top,
            outer.width(),
            outer.height(),
            None,
            None,
            Some(module.into()),
            None,
        )?;
        let ring = CreateRectRgn(0, 0, outer.width(), outer.height());
        let hole = CreateRectRgn(
            BORDER,
            BORDER,
            outer.width() - BORDER,
            outer.height() - BORDER,
        );
        CombineRgn(Some(ring), Some(ring), Some(hole), RGN_DIFF);
        let _ = DeleteObject(hole.into());
        SetWindowRgn(window, Some(ring), false);
        let _ = SetLayeredWindowAttributes(window, COLORREF(0), u8::MAX, LWA_ALPHA);
        let _ = SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE);
        Ok(window)
    }
}

unsafe extern "system" fn on_message(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}
