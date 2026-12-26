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
use windows::Win32::UI::Shell::{
    DROPFILES, FOLDERID_Screenshots, FOLDERID_Videos, KF_FLAG_CREATE, SHGetKnownFolderPath,
};
use windows::core::{GUID, HSTRING};

use crate::image::Image;

const CF_DIB: u32 = 8;
const CF_HDROP: u32 = 15;
const CLIPBOARD_ATTEMPTS: u32 = 20;
const CLIPBOARD_RETRY_DELAY: Duration = Duration::from_millis(10);

pub fn copy_to_clipboard(owner: HWND, image: &Image) -> windows::core::Result<()> {
    set_clipboard(owner, CF_DIB, &image.to_dib())
}

pub fn copy_file_to_clipboard(owner: HWND, path: &Path) -> windows::core::Result<()> {
    set_clipboard(owner, CF_HDROP, &file_list(path))
}

pub fn new_recording() -> Result<PathBuf, Box<dyn Error + Send + Sync>> {
    let folder = known_folder(&FOLDERID_Videos)?.join("Screen Recordings");
    fs::create_dir_all(&folder)?;
    let (path, _) = create_unique(&folder, &timestamped_name("Recording"), "mp4")?;
    Ok(path)
}

fn file_list(path: &Path) -> Vec<u8> {
    let header_size = size_of::<DROPFILES>();
    let mut list = Vec::new();
    list.extend((header_size as u32).to_le_bytes());
    list.resize(header_size - size_of::<u32>(), 0);
    list.extend(1u32.to_le_bytes());
    let name = HSTRING::from(path);
    list.extend(
        name.iter()
            .chain(&[0, 0])
            .flat_map(|unit| unit.to_le_bytes()),
    );
    list
}

fn set_clipboard(owner: HWND, format: u32, bytes: &[u8]) -> windows::core::Result<()> {
    let memory = global_copy(bytes)?;
    let result = open_clipboard(owner).and_then(|()| unsafe {
        let stored =
            EmptyClipboard().and_then(|()| SetClipboardData(format, Some(HANDLE(memory.0))));
        let _ = CloseClipboard();
        stored.map(|_| ())
    });
    if result.is_err() {
        let _ = unsafe { GlobalFree(Some(memory)) };
    }
    result
}

pub fn save(image: &Image) -> Result<(), Box<dyn Error + Send + Sync>> {
    let png = image.to_png()?;
    let folder = known_folder(&FOLDERID_Screenshots)?;
    let (path, mut file) = create_unique(&folder, &timestamped_name("Screenshot"), "png")?;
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

fn known_folder(id: &GUID) -> Result<PathBuf, Box<dyn Error + Send + Sync>> {
    unsafe {
        let raw = SHGetKnownFolderPath(id, KF_FLAG_CREATE, None)?;
        let path = raw.to_string();
        CoTaskMemFree(Some(raw.0.cast()));
        Ok(path?.into())
    }
}

fn timestamped_name(kind: &str) -> String {
    let now = unsafe { GetLocalTime() };
    format!(
        "{kind} {:04}-{:02}-{:02} {:02}{:02}{:02}",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond
    )
}

fn create_unique(folder: &Path, name: &str, extension: &str) -> std::io::Result<(PathBuf, File)> {
    let mut path = folder.join(format!("{name}.{extension}"));
    let mut copy = 2;
    loop {
        match File::create_new(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                path = folder.join(format!("{name} ({copy}).{extension}"));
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
    fn file_list_holds_a_wide_double_terminated_path() {
        let list = file_list(Path::new("C:\\é"));
        assert_eq!(list[..4], 20u32.to_le_bytes());
        assert_eq!(list[4..16], [0; 12]);
        assert_eq!(list[16..20], 1u32.to_le_bytes());
        assert_eq!(
            list[20..],
            [b'C', 0, b':', 0, b'\\', 0, 0xE9, 0, 0, 0, 0, 0]
        );
    }

    #[test]
    fn existing_screenshots_are_never_overwritten() {
        let folder = std::env::temp_dir().join(format!("quicksnip-test-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let names: Vec<_> = (0..3)
            .map(|_| create_unique(&folder, "shot", "png").unwrap().0)
            .collect();
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(
            names,
            ["shot.png", "shot (2).png", "shot (3).png"].map(|name| folder.join(name))
        );
    }
}
