use std::error::Error;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Shell::{FOLDERID_Screenshots, KF_FLAG_CREATE, SHGetKnownFolderPath};

use crate::image::Image;

const CF_DIB: u32 = 8;
const CLIPBOARD_ATTEMPTS: u32 = 20;
const CLIPBOARD_RETRY_DELAY: Duration = Duration::from_millis(10);

pub fn copy_to_clipboard(owner: HWND, image: &Image) -> windows::core::Result<()> {
    let memory = global_copy(&image.to_dib())?;
    let result = open_clipboard(owner).and_then(|()| unsafe {
        let stored =
            EmptyClipboard().and_then(|()| SetClipboardData(CF_DIB, Some(HANDLE(memory.0))));
        let _ = CloseClipboard();
        stored.map(|_| ())
    });
    if result.is_err() {
        let _ = unsafe { GlobalFree(Some(memory)) };
    }
    result
}

pub fn save(image: &Image) -> Result<(), Box<dyn Error>> {
    let png = image.to_png()?;
    let folder = screenshots_folder()?;
    let (path, mut file) = create_unique(&folder, &timestamped_name())?;
    if let Err(error) = file.write_all(&png) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(error.into());
    }
    Ok(())
}

fn global_copy(bytes: &[u8]) -> windows::core::Result<HGLOBAL> {
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let target = GlobalLock(memory);
        if target.is_null() {
            let error = windows::core::Error::from_thread();
            let _ = GlobalFree(Some(memory));
            return Err(error);
        }
        target
            .cast::<u8>()
            .copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
        let _ = GlobalUnlock(memory);
        Ok(memory)
    }
}

fn open_clipboard(owner: HWND) -> windows::core::Result<()> {
    for _ in 1..CLIPBOARD_ATTEMPTS {
        if unsafe { OpenClipboard(Some(owner)) }.is_ok() {
            return Ok(());
        }
        thread::sleep(CLIPBOARD_RETRY_DELAY);
    }
    unsafe { OpenClipboard(Some(owner)) }
}

fn screenshots_folder() -> Result<PathBuf, Box<dyn Error>> {
    unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_Screenshots, KF_FLAG_CREATE, None)?;
        let path = raw.to_string();
        CoTaskMemFree(Some(raw.0.cast()));
        Ok(path?.into())
    }
}

fn timestamped_name() -> String {
    let now = unsafe { GetLocalTime() };
    format!(
        "Screenshot {:04}-{:02}-{:02} {:02}{:02}{:02}",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond
    )
}

fn create_unique(folder: &Path, name: &str) -> std::io::Result<(PathBuf, File)> {
    let mut path = folder.join(format!("{name}.png"));
    let mut copy = 2;
    loop {
        match File::create_new(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                path = folder.join(format!("{name} ({copy}).png"));
                copy += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_screenshots_are_never_overwritten() {
        let folder = std::env::temp_dir().join(format!("quicksnip-test-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let names: Vec<_> = (0..3)
            .map(|_| create_unique(&folder, "shot").unwrap().0)
            .collect();
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(
            names,
            ["shot.png", "shot (2).png", "shot (3).png"].map(|name| folder.join(name))
        );
    }
}
