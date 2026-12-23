use std::ffi::c_void;
use std::ptr::null_mut;
use std::slice;

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, HBITMAP, HDC, HGDIOBJ, ReleaseDC,
    SRCCOPY, SelectObject,
};
use windows::core::Result;

use crate::geometry::Rect;

pub struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u32,
    width: i32,
    height: i32,
}

impl Surface {
    fn new(width: i32, height: i32) -> Result<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = null_mut();
        unsafe {
            let bitmap = CreateDIBSection(
                None,
                &raw const info,
                DIB_RGB_COLORS,
                &raw mut bits,
                None,
                0,
            )?;
            let dc = CreateCompatibleDC(None);
            let previous = SelectObject(dc, bitmap.into());
            Ok(Self {
                dc,
                bitmap,
                previous,
                bits: bits.cast(),
                width,
                height,
            })
        }
    }

    pub fn of_screen(area: Rect) -> Result<Self> {
        let surface = Self::new(area.width(), area.height())?;
        unsafe {
            let screen = GetDC(None);
            let copied = BitBlt(
                surface.dc,
                0,
                0,
                surface.width,
                surface.height,
                Some(screen),
                area.left,
                area.top,
                SRCCOPY,
            );
            ReleaseDC(None, screen);
            copied?;
            let _ = GdiFlush();
        }
        Ok(surface)
    }

    pub fn dimmed(&self) -> Result<Self> {
        let mut dimmed = Self::new(self.width, self.height)?;
        for (target, source) in dimmed.pixels_mut().iter_mut().zip(self.pixels()) {
            *target = (source >> 1) & 0x007F_7F7F;
        }
        Ok(dimmed)
    }

    pub fn draw(&self, target: HDC, area: Rect) {
        let _ = unsafe {
            BitBlt(
                target,
                area.left,
                area.top,
                area.width(),
                area.height(),
                Some(self.dc),
                area.left,
                area.top,
                SRCCOPY,
            )
        };
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn pixels(&self) -> &[u32] {
        unsafe { slice::from_raw_parts(self.bits, self.len()) }
    }

    fn pixels_mut(&mut self) -> &mut [u32] {
        unsafe { slice::from_raw_parts_mut(self.bits, self.len()) }
    }

    fn len(&self) -> usize {
        self.width as usize * self.height as usize
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}
