//! Webcams through Video4Linux.

use super::best_size;
use image::{DynamicImage, ImageFormat, RgbImage};
use linuxvideo::format::{FrameSizes, PixFormat, PixelFormat};
use linuxvideo::stream::ReadStream;
use linuxvideo::{CapabilityFlags, Device};
use std::path::PathBuf;

pub struct System;

pub struct Found {
    pub name: String,
    path: PathBuf,
}

impl System {
    pub fn start() -> Result<Self, String> {
        Ok(Self)
    }

    pub fn cameras(&self) -> Result<Vec<Found>, String> {
        // Without any video device the folder listing itself fails.
        let Ok(devices) = linuxvideo::list() else { return Ok(Vec::new()) };
        let mut found: Vec<_> = devices
            .flatten()
            .filter_map(|device| {
                let about = device.capabilities().ok()?;
                about.device_capabilities().contains(CapabilityFlags::VIDEO_CAPTURE).then_some(())?;
                Some(Found { name: about.card().to_string(), path: device.path().ok()? })
            })
            .collect();
        found.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(found)
    }

    pub fn open(&self, camera: &Found) -> Result<Camera, String> {
        let mut problem = "It has no picture format this app can read.".to_string();
        for format in [PixelFormat::MJPG, PixelFormat::YUYV] {
            // Opened again each time, because asking for a format uses it up.
            let device = Device::open(&camera.path).map_err(failed)?;
            let sizes = match device.frame_sizes(format) {
                Ok(FrameSizes::Discrete(sizes)) => best_size(sizes.iter().map(|size| (size.width(), size.height()))),
                Ok(_) => Some((1280, 720)),
                Err(_) => None,
            };
            let Some((width, height)) = sizes else { continue };
            match device.video_capture(PixFormat::new(width, height, format)) {
                // The driver may answer with something else than was asked for.
                Ok(capture) if capture.format().pixel_format() == format => {
                    let actual = capture.format();
                    let (width, height, stride) = (actual.width(), actual.height(), actual.bytes_per_line());
                    let stream = capture.into_stream().map_err(failed)?;
                    return Ok(Camera { stream, format, width, height, stride: stride as usize });
                }
                Ok(_) => {}
                Err(e) => problem = e.to_string(),
            }
        }
        Err(failed(problem))
    }
}

pub struct Camera {
    stream: ReadStream,
    format: PixelFormat,
    width: u32,
    height: u32,
    stride: usize,
}

impl Camera {
    /// Waits for the next picture. `None` if it was damaged on the way.
    pub fn picture(&mut self) -> Result<Option<RgbImage>, String> {
        let (format, width, height, stride) = (self.format, self.width, self.height, self.stride);
        self.stream
            .dequeue(|view| {
                if view.is_error() {
                    return Ok(None);
                }
                Ok(match format {
                    PixelFormat::MJPG => {
                        image::load_from_memory_with_format(&view, ImageFormat::Jpeg).ok().map(DynamicImage::into_rgb8)
                    }
                    _ => yuyv(&view, width, height, stride),
                })
            })
            .map_err(|e| format!("The webcam stopped working: {e}"))
    }
}

fn failed(e: impl std::fmt::Display) -> String {
    format!("The webcam could not be started. Another app may be using it. ({e})")
}

/// Two pixels share four bytes: brightness, blue, brightness, red.
fn yuyv(bytes: &[u8], width: u32, height: u32, stride: usize) -> Option<RgbImage> {
    let stride = stride.max(width as usize * 2);
    if !width.is_multiple_of(2) || bytes.len() < stride * height as usize {
        return None;
    }
    Some(RgbImage::from_fn(width, height, |x, y| {
        let pair = y as usize * stride + x as usize / 2 * 4;
        super::from_yuv(bytes[pair + x as usize % 2 * 2], bytes[pair + 1], bytes[pair + 3])
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// Webcams leave out the Huffman tables that every JPEG file has.
    #[test]
    fn jpeg_without_huffman_tables() {
        let mut file = std::io::Cursor::new(Vec::new());
        let encoder = image::codecs::jpeg::JpegEncoder::new(&mut file);
        RgbImage::from_pixel(32, 32, Rgb([200, 30, 30])).write_with_encoder(encoder).unwrap();
        let mut bytes = file.into_inner();
        let mut removed = 0;
        while let Some(at) = bytes.windows(2).position(|marker| marker == [0xff, 0xc4]) {
            let length = usize::from(bytes[at + 2]) << 8 | usize::from(bytes[at + 3]);
            bytes.drain(at..at + 2 + length);
            removed += 1;
        }
        assert!(removed > 0);
        let picture = image::load_from_memory_with_format(&bytes, ImageFormat::Jpeg).unwrap().into_rgb8();
        assert!(picture.get_pixel(16, 16).0[0] > 180);
    }

    #[test]
    fn yuyv_colours() {
        // White and black in one pair, then a padded row with red in it.
        let bytes = [255, 128, 0, 128, 9, 9, 76, 85, 76, 255, 9, 9];
        let picture = yuyv(&bytes, 2, 2, 6).unwrap();
        assert_eq!(picture.get_pixel(0, 0).0, [255, 255, 255]);
        assert_eq!(picture.get_pixel(1, 0).0, [0, 0, 0]);
        let [red, green, blue] = picture.get_pixel(0, 1).0;
        assert!(red > 250 && green < 5 && blue < 5);
        assert!(yuyv(&bytes[..8], 2, 2, 6).is_none());
    }
}
