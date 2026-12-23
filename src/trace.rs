use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

static ENABLED: AtomicBool = AtomicBool::new(false);

pub fn enable() {
    ENABLED.store(true, Ordering::Relaxed);
}

pub fn now() -> i64 {
    let mut ticks = 0;
    let _ = unsafe { QueryPerformanceCounter(&raw mut ticks) };
    ticks
}

#[allow(clippy::cast_precision_loss)]
pub fn overlay_visible(started: i64) {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let mut frequency = 1;
    let _ = unsafe { QueryPerformanceFrequency(&raw mut frequency) };
    let milliseconds = |ticks: i64| ticks as f64 * 1000.0 / frequency as f64;

    let ready = milliseconds(now() - started);
    let _ = unsafe { DwmFlush() };
    let composed = milliseconds(now() - started);
    eprintln!("overlay ready {ready:.1} ms, on screen {composed:.1} ms");
}
