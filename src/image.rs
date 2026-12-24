use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFOHEADER};

use crate::geometry::Rect;

const OPAQUE: u32 = 0xFF00_0000;

pub struct Image {
    width: usize,
    height: usize,
    dpi: u32,
    pixels: Vec<u32>,
}

impl Image {
    pub fn cropped(source: &[u32], stride: usize, area: Rect, dpi: u32) -> Self {
        let (left, right) = (area.left as usize, area.right as usize);
        let rows = source
            .chunks_exact(stride)
            .take(area.bottom as usize)
            .skip(area.top as usize);
        Self {
            width: right - left,
            height: (area.bottom - area.top) as usize,
            dpi,
            pixels: rows
                .flat_map(|row| &row[left..right])
                .map(|pixel| pixel | OPAQUE)
                .collect(),
        }
    }

    pub fn to_dib(&self) -> Vec<u8> {
        let image_size = self.pixels.len() * 4;
        let header_size = size_of::<BITMAPINFOHEADER>();
        let mut dib = Vec::with_capacity(header_size + image_size);
        dib.extend((header_size as u32).to_le_bytes());
        dib.extend((self.width as i32).to_le_bytes());
        dib.extend((self.height as i32).to_le_bytes());
        dib.extend(1u16.to_le_bytes());
        dib.extend(32u16.to_le_bytes());
        dib.extend(BI_RGB.0.to_le_bytes());
        dib.extend((image_size as u32).to_le_bytes());
        dib.extend(self.pixels_per_meter().to_le_bytes());
        dib.extend(self.pixels_per_meter().to_le_bytes());
        dib.resize(header_size, 0);
        for row in self.pixels.chunks_exact(self.width).rev() {
            dib.extend(row.iter().flat_map(|pixel| pixel.to_le_bytes()));
        }
        dib
    }

    pub fn to_png(&self) -> Result<Vec<u8>, png::EncodingError> {
        let rgb: Vec<u8> = self
            .pixels
            .iter()
            .flat_map(|pixel| {
                let [blue, green, red, _] = pixel.to_le_bytes();
                [red, green, blue]
            })
            .collect();

        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, self.width as u32, self.height as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        encoder.set_pixel_dims(Some(png::PixelDimensions {
            xppu: self.pixels_per_meter(),
            yppu: self.pixels_per_meter(),
            unit: png::Unit::Meter,
        }));
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&rgb)?;
        writer.finish()?;
        Ok(file)
    }

    fn pixels_per_meter(&self) -> u32 {
        (self.dpi * 10_000 + 127) / 254
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    const RED: u32 = 0x00FF_0000;
    const GREEN: u32 = 0x0000_FF00;
    const BLUE: u32 = 0x0000_00FF;
    const WHITE: u32 = 0x00FF_FFFF;

    fn sample() -> Image {
        let source = [0, 0, 0, 0, 0, RED, GREEN, 0, 0, BLUE, WHITE, 0];
        let area = Rect {
            left: 1,
            top: 1,
            right: 3,
            bottom: 3,
        };
        Image::cropped(&source, 4, area, 192)
    }

    #[test]
    fn crop_takes_only_the_selected_pixels() {
        let image = sample();
        assert_eq!((image.width, image.height), (2, 2));
        assert_eq!(
            image.pixels,
            [RED, GREEN, BLUE, WHITE].map(|pixel| pixel | OPAQUE)
        );
    }

    #[test]
    fn dib_has_a_valid_header_and_bottom_up_rows() {
        let dib = sample().to_dib();
        assert_eq!(dib.len(), 40 + 16);
        assert_eq!(dib[..4], 40u32.to_le_bytes());
        assert_eq!(dib[4..8], 2i32.to_le_bytes());
        assert_eq!(dib[8..12], 2i32.to_le_bytes());
        assert_eq!(dib[14..16], 32u16.to_le_bytes());
        assert_eq!(dib[24..28], 7559u32.to_le_bytes());
        assert_eq!(dib[28..32], 7559u32.to_le_bytes());
        assert_eq!(dib[40..44], (BLUE | OPAQUE).to_le_bytes());
        assert_eq!(dib[48..52], (RED | OPAQUE).to_le_bytes());
    }

    #[test]
    fn png_round_trips() {
        let file = sample().to_png().unwrap();
        let mut reader = png::Decoder::new(Cursor::new(file)).read_info().unwrap();
        let dimensions = reader.info().pixel_dims.unwrap();
        assert_eq!((dimensions.xppu, dimensions.yppu), (7559, 7559));
        assert!(reader.info().srgb.is_some());
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut pixels).unwrap();
        assert_eq!(pixels, [255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
    }
}
