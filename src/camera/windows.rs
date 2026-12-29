//! Webcams through Media Foundation, which is part of Windows. Its source reader
//! turns whatever the camera sends into RGB, or else into NV12, which every
//! video decoder offers.

use super::best_size;
use image::{Rgb, RgbImage};
use std::ffi::c_void;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows::core::{Error, GUID, HRESULT, PWSTR, Result as WinResult};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const ACCESS_DENIED: HRESULT = HRESULT(0x8007_0005_u32 as i32);

/// Media Foundation, started for this thread. Declared before the cameras that
/// use it, so that it is also shut down after them.
pub struct System;

pub struct Found {
    pub name: String,
    device: IMFActivate,
}

impl System {
    pub fn start() -> Result<Self, String> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().map_err(failed)?;
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_LITE) {
                CoUninitialize();
                return Err(failed(e));
            }
        }
        Ok(Self)
    }

    pub fn cameras(&self) -> Result<Vec<Found>, String> {
        let devices = unsafe { devices() }.map_err(failed)?;
        Ok(devices
            .into_iter()
            .map(|device| Found { name: unsafe { name(&device) }.unwrap_or_else(|_| "Webcam".into()), device })
            .collect())
    }

    pub fn open(&self, camera: &Found) -> Result<Camera, String> {
        unsafe {
            let source: IMFMediaSource = camera.device.ActivateObject().map_err(failed)?;
            // From here on, dropping `Off` switches the camera off again.
            let off = Off(source);
            let reader =
                MFCreateSourceReaderFromMediaSource(&off.0, &reader_options().map_err(failed)?).map_err(failed)?;
            Ok(Camera { reader: Reader::new(reader).map_err(failed)?, _off: off })
        }
    }
}

impl Drop for System {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

struct Off(IMFMediaSource);

impl Drop for Off {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.Shutdown();
        }
    }
}

pub struct Camera {
    reader: Reader,
    _off: Off,
}

impl Camera {
    /// Waits for the next picture. `None` if there was a gap instead of one.
    pub fn picture(&mut self) -> Result<Option<RgbImage>, String> {
        unsafe { self.reader.picture() }.map_err(|e| {
            if e.code() == ACCESS_DENIED { failed(e) } else { format!("The webcam stopped working. ({})", e.message()) }
        })
    }
}

struct Reader {
    reader: IMFSourceReader,
    format: GUID,
    width: u32,
    height: u32,
    /// Bytes from one row to the next. Negative when the bottom row comes first.
    stride: i32,
}

impl Reader {
    unsafe fn new(reader: IMFSourceReader) -> WinResult<Self> {
        unsafe {
            let mut sizes = Vec::new();
            for index in 0.. {
                let Ok(kind) = reader.GetNativeMediaType(VIDEO, index) else { break };
                sizes.push(frame_size(&kind));
            }
            let size = best_size(sizes);
            let mut this = Self { reader, format: MFVideoFormat_RGB32, width: 0, height: 0, stride: 0 };
            let mut result = Ok(());
            for format in [MFVideoFormat_RGB32, MFVideoFormat_NV12] {
                this.format = format;
                // The best size first, then whatever size the camera starts with.
                result = this.ask_for(size).or_else(|_| this.ask_for(None));
                if result.is_ok() {
                    break;
                }
            }
            result?;
            this.read_layout()?;
            Ok(this)
        }
    }

    unsafe fn ask_for(&self, size: Option<(u32, u32)>) -> WinResult<()> {
        unsafe {
            let kind = MFCreateMediaType()?;
            kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            kind.SetGUID(&MF_MT_SUBTYPE, &self.format)?;
            if let Some((width, height)) = size {
                kind.SetUINT64(&MF_MT_FRAME_SIZE, (u64::from(width) << 32) | u64::from(height))?;
            }
            self.reader.SetCurrentMediaType(VIDEO, None, &kind)
        }
    }

    unsafe fn read_layout(&mut self) -> WinResult<()> {
        unsafe {
            let kind = self.reader.GetCurrentMediaType(VIDEO)?;
            (self.width, self.height) = frame_size(&kind);
            self.stride = match kind.GetUINT32(&MF_MT_DEFAULT_STRIDE) {
                Ok(stride) => stride as i32,
                Err(_) => MFGetStrideForBitmapInfoHeader(self.format.data1, self.width)?,
            };
            Ok(())
        }
    }

    unsafe fn picture(&mut self) -> WinResult<Option<RgbImage>> {
        unsafe {
            let (mut flags, mut sample) = (0, None);
            self.reader.ReadSample(VIDEO, 0, None, Some(&mut flags), None, Some(&mut sample))?;
            let has = |flag: MF_SOURCE_READER_FLAG| flags & flag.0 as u32 != 0;
            if has(MF_SOURCE_READERF_ERROR) || has(MF_SOURCE_READERF_ENDOFSTREAM) {
                return Err(Error::new(MF_E_END_OF_STREAM, "It sends no more pictures."));
            }
            if has(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED) {
                self.read_layout()?;
            }
            let Some(sample) = sample else { return Ok(None) };
            let buffer = sample.ConvertToContiguousBuffer()?;
            let (mut start, mut length) = (std::ptr::null_mut(), 0);
            buffer.Lock(&mut start, None, Some(&mut length))?;
            let picture =
                if start.is_null() { None } else { self.copy(std::slice::from_raw_parts(start, length as usize)) };
            buffer.Unlock()?;
            Ok(picture)
        }
    }

    fn copy(&self, bytes: &[u8]) -> Option<RgbImage> {
        if self.format == MFVideoFormat_NV12 {
            from_nv12(bytes, self.width, self.height, self.stride)
        } else {
            from_bgrx(bytes, self.width, self.height, self.stride)
        }
    }
}

fn from_bgrx(bytes: &[u8], width: u32, height: u32, stride: i32) -> Option<RgbImage> {
    let row = stride.unsigned_abs() as usize;
    if width == 0 || height == 0 || row < width as usize * 4 || bytes.len() < row * height as usize {
        return None;
    }
    Some(RgbImage::from_fn(width, height, |x, y| {
        let y = if stride < 0 { height - 1 - y } else { y };
        let at = y as usize * row + x as usize * 4;
        Rgb([bytes[at + 2], bytes[at + 1], bytes[at]])
    }))
}

/// A full plane of brightness, then one blue and red pair for each two by two pixels.
fn from_nv12(bytes: &[u8], width: u32, height: u32, stride: i32) -> Option<RgbImage> {
    let row = usize::try_from(stride).ok()?;
    let colours = row * height as usize;
    if width == 0 || height == 0 || row < width as usize || bytes.len() < colours + row * (height as usize).div_ceil(2)
    {
        return None;
    }
    Some(RgbImage::from_fn(width, height, |x, y| {
        let (x, y) = (x as usize, y as usize);
        let pair = colours + y / 2 * row + x / 2 * 2;
        super::from_yuv(bytes[y * row + x], bytes[pair], *bytes.get(pair + 1).unwrap_or(&128))
    }))
}

unsafe fn reader_options() -> WinResult<IMFAttributes> {
    unsafe {
        let options = attributes()?;
        // Allows RGB output from any camera format.
        options.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        Ok(options)
    }
}

unsafe fn attributes() -> WinResult<IMFAttributes> {
    let mut attributes = None;
    unsafe { MFCreateAttributes(&mut attributes, 1)? };
    attributes.ok_or_else(Error::empty)
}

unsafe fn devices() -> WinResult<Vec<IMFActivate>> {
    unsafe {
        let wanted = attributes()?;
        wanted.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
        let (mut list, mut count) = (std::ptr::null_mut(), 0);
        MFEnumDeviceSources(&wanted, &mut list, &mut count)?;
        if list.is_null() {
            return Ok(Vec::new());
        }
        // Moves each device out of the list, then frees the list itself.
        let devices = (0..count as usize).filter_map(|at| list.add(at).read()).collect();
        CoTaskMemFree(Some(list as *const c_void));
        Ok(devices)
    }
}

unsafe fn name(device: &IMFActivate) -> WinResult<String> {
    unsafe {
        let (mut text, mut length) = (PWSTR::null(), 0);
        device.GetAllocatedString(&MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, &mut text, &mut length)?;
        let name = String::from_utf16_lossy(text.as_wide());
        CoTaskMemFree(Some(text.0 as *const c_void));
        Ok(name)
    }
}

unsafe fn frame_size(kind: &IMFMediaType) -> (u32, u32) {
    let packed = unsafe { kind.GetUINT64(&MF_MT_FRAME_SIZE) }.unwrap_or(0);
    ((packed >> 32) as u32, packed as u32)
}

fn failed(e: Error) -> String {
    if e.code() == ACCESS_DENIED {
        return "Windows is blocking the webcam. Turn it on under Settings, Privacy & security, Camera, including the \
                switch for desktop apps."
            .into();
    }
    format!("The webcam could not be started. Another app may be using it. ({})", e.message())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_rows() {
        // Two padded rows of one pixel: blue, then red.
        let bytes = [255, 0, 0, 0, 9, 9, 9, 9, 0, 0, 255, 0, 9, 9, 9, 9];
        let blue = Rgb([0, 0, 255]);
        assert_eq!(*from_bgrx(&bytes, 1, 2, 8).unwrap().get_pixel(0, 0), blue);
        assert_eq!(*from_bgrx(&bytes, 1, 2, -8).unwrap().get_pixel(0, 1), blue);
        assert!(from_bgrx(&bytes[..12], 1, 2, 8).is_none());
    }

    #[test]
    fn nv12_colours() {
        // Four white pixels, then their colour, then the same with too little data.
        let bytes = [255, 255, 255, 255, 128, 128];
        assert_eq!(*from_nv12(&bytes, 2, 2, 2).unwrap().get_pixel(1, 1), Rgb([255, 255, 255]));
        assert!(from_nv12(&bytes[..5], 2, 2, 2).is_none());
    }

    /// Reads a video file through the same steps as a webcam. Needs a file, so it
    /// only runs when asked: set OTP_MANAGER_TEST_VIDEO and add `--ignored`.
    #[test]
    #[ignore]
    fn video_file() {
        let file = std::env::var("OTP_MANAGER_TEST_VIDEO").unwrap();
        let _system = System::start().unwrap();
        assert!(_system.cameras().is_ok());
        unsafe {
            let url = windows::core::HSTRING::from(file);
            let reader = MFCreateSourceReaderFromURL(&url, &reader_options().unwrap()).unwrap();
            let mut reader = Reader::new(reader).unwrap();
            println!("{:?} {} x {}, stride {}", reader.format, reader.width, reader.height, reader.stride);
            let picture = (0..50).find_map(|_| reader.picture().unwrap()).unwrap();
            picture.save("test-video-frame.png").unwrap();
        }
    }
}
