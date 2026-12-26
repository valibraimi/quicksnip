use std::cell::RefCell;
use std::error::Error;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    MonitorFromRect,
};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, PostMessageW, USER_DEFAULT_SCREEN_DPI, WM_APP,
};
use windows::core::Result;

use crate::geometry::Rect;
use crate::indicator::Indicator;
use crate::output;
use crate::video::Recorder;

pub const WM_RECORDED: u32 = WM_APP + 3;

pub type Outcome = std::result::Result<Option<PathBuf>, Box<dyn Error + Send + Sync>>;

thread_local! {
    static PREPARED: RefCell<Option<Worker>> = const { RefCell::new(None) };
    static ACTIVE: RefCell<Option<Recording>> = const { RefCell::new(None) };
}

pub struct Worker {
    jobs: Sender<Job>,
    thread: JoinHandle<Outcome>,
}

struct Job {
    owner: isize,
    monitor: isize,
    crop: Rect,
    stop: Arc<AtomicBool>,
    on_started: Box<dyn FnOnce() + Send>,
}

struct Recording {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<Outcome>,
    indicator: Indicator,
}

pub fn prepare() {
    let mut position = POINT::default();
    let monitor = unsafe {
        let _ = GetCursorPos(&raw mut position);
        MonitorFromPoint(position, MONITOR_DEFAULTTONEAREST).0 as isize
    };
    let (jobs, incoming) = mpsc::channel::<Job>();
    let thread = thread::spawn(move || {
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
        let recorder = Recorder::prepare(HMONITOR(monitor as *mut _));
        let Ok(job) = incoming.recv() else {
            return Ok(None);
        };
        let owner = HWND(job.owner as *mut _);
        let outcome = record(recorder, job);
        let _ = unsafe { PostMessageW(Some(owner), WM_RECORDED, WPARAM(0), LPARAM(0)) };
        outcome
    });
    PREPARED.set(Some(Worker { jobs, thread }));
}

pub fn take_preparation() -> Option<Worker> {
    PREPARED.take()
}

pub fn start(owner: HWND, selection: Rect, worker: Worker) -> Result<()> {
    let (monitor, info, dpi) = monitor_of(selection)?;
    let bounds = Rect::from(info.rcMonitor);
    let area = selection.fitted_for_video(bounds);
    let indicator = Indicator::show(area, bounds, info.rcWork.into(), dpi)?;
    let stop = Arc::new(AtomicBool::new(false));
    let job = Job {
        owner: owner.0 as isize,
        monitor: monitor.0 as isize,
        crop: area.moved(-bounds.left, -bounds.top),
        stop: Arc::clone(&stop),
        on_started: Box::new(indicator.starter()),
    };
    let _ = worker.jobs.send(job);
    ACTIVE.set(Some(Recording {
        stop,
        thread: worker.thread,
        indicator,
    }));
    Ok(())
}

pub fn stop() -> bool {
    ACTIVE.with_borrow(|active| {
        let Some(recording) = active else {
            return false;
        };
        recording.stop.store(true, Ordering::Relaxed);
        recording.indicator.saving();
        true
    })
}

pub fn take_result() -> Option<Outcome> {
    let recording = ACTIVE.take()?;
    drop(recording.indicator);
    Some(
        recording
            .thread
            .join()
            .unwrap_or_else(|_| Err("The recording stopped unexpectedly".into())),
    )
}

fn record(recorder: Result<Recorder>, job: Job) -> Outcome {
    let recorder = recorder?;
    let path = output::new_recording()?;
    let monitor = HMONITOR(job.monitor as *mut _);
    let finished = recorder.record(monitor, job.crop, &path, &job.stop, job.on_started);
    if !matches!(finished, Ok(true)) {
        let _ = fs::remove_file(&path);
    }
    Ok(finished?.then_some(path))
}

fn monitor_of(area: Rect) -> Result<(HMONITOR, MONITORINFO, u32)> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (mut dpi, mut vertical) = (USER_DEFAULT_SCREEN_DPI, USER_DEFAULT_SCREEN_DPI);
    unsafe {
        let monitor = MonitorFromRect(&area.into(), MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &raw mut info).ok()?;
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &raw mut dpi, &raw mut vertical);
        Ok((monitor, info, dpi))
    }
}
