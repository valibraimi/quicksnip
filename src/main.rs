#![cfg_attr(not(test), windows_subsystem = "windows")]

mod geometry;
mod hotkey;
mod image;
mod indicator;
mod output;
mod overlay;
mod recording;
mod surface;
mod trace;
mod video;

use std::error::Error;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
use windows::core::{HSTRING, w};

fn main() {
    if std::env::args().any(|arg| arg == "--trace") {
        trace::enable();
    }
    if let Err(error) = run() {
        report(error.as_ref());
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let _instance = unsafe { CreateMutexW(None, false, w!("Local\\quicksnip"))? };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return Ok(());
    }
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)? };

    let window = overlay::create()?;
    hotkey::listen(window)?;
    overlay::run_message_loop();
    Ok(())
}

fn report(error: &dyn Error) {
    let message = HSTRING::from(error.to_string());
    unsafe { MessageBoxW(None, &message, w!("Quicksnip"), MB_OK | MB_ICONERROR) };
}
