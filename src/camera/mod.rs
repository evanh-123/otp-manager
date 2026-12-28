//! Pictures from a webcam. `windows.rs` and `linux.rs` each have a `Camera` with
//! the same functions, and nothing here knows about QR codes.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux::{self as system};
#[cfg(windows)]
use windows::{self as system};

use image::{Rgb, RgbImage};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Enough detail for a dense QR code without slowing down the reading.
const WANTED_HEIGHT: u32 = 720;

/// Only one camera is on at a time. A new one waits here until the last is off,
/// because most cameras cannot be opened twice.
static IN_USE: Mutex<()> = Mutex::new(());

pub enum Event {
    /// The names of all cameras, sent once when the first one starts.
    Started(Vec<String>),
    Picture(RgbImage),
    Failed(String),
}

/// A camera running on its own thread. Dropping it switches the camera off.
pub struct Running {
    stop: Arc<AtomicBool>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Starts camera number `index`, wrapping around after the last one. `handle` runs
/// on the camera's thread, and pictures taken while it is busy are skipped.
pub fn start(index: usize, mut handle: impl FnMut(Event) + Send + 'static) -> Running {
    let stop = Arc::new(AtomicBool::new(false));
    let running = Running { stop: stop.clone() };
    std::thread::spawn(move || {
        let result = run(index, &stop, &mut handle);
        if let Err(problem) = result
            && !stop.load(Ordering::Relaxed)
        {
            handle(Event::Failed(problem));
        }
    });
    running
}

fn run(index: usize, stop: &AtomicBool, handle: &mut impl FnMut(Event)) -> Result<(), String> {
    let _in_use = IN_USE.lock().unwrap_or_else(|e| e.into_inner());
    if stop.load(Ordering::Relaxed) {
        return Ok(());
    }
    #[cfg(debug_assertions)]
    if let Some(folder) = std::env::var_os("OTP_MANAGER_FAKE_CAMERA") {
        return run_fake(folder.as_ref(), stop, handle);
    }
    let system = system::System::start()?;
    let cameras = system.cameras()?;
    if cameras.is_empty() {
        return Err("No webcam was found. Plug one in, or use another way to add the code.".into());
    }
    let index = index % cameras.len();
    let mut camera = system.open(&cameras[index])?;
    handle(Event::Started(cameras.iter().map(|camera| camera.name.clone()).collect()));
    while !stop.load(Ordering::Relaxed) {
        if let Some(picture) = camera.picture()? {
            handle(Event::Picture(picture));
        }
    }
    Ok(())
}

/// Shows the images in a folder one after another, to try the window without a
/// webcam. Only in debug builds.
#[cfg(debug_assertions)]
fn run_fake(folder: &std::path::Path, stop: &AtomicBool, handle: &mut impl FnMut(Event)) -> Result<(), String> {
    let mut files: Vec<_> = std::fs::read_dir(folder).map_err(|e| e.to_string())?.flatten().map(|f| f.path()).collect();
    files.sort();
    handle(Event::Started(vec!["Fake camera".into(), "Other camera".into()]));
    for file in files.iter().cycle() {
        let picture = image::open(file).map_err(|e| e.to_string())?.to_rgb8();
        for _ in 0..10 {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            handle(Event::Picture(picture.clone()));
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    Ok(())
}

/// The best of the sizes a camera offers: the smallest that is tall enough, or
/// else the tallest.
fn best_size(sizes: impl IntoIterator<Item = (u32, u32)>) -> Option<(u32, u32)> {
    sizes.into_iter().filter(|(width, height)| *width > 0 && *height > 0).min_by_key(|(width, height)| {
        let short = WANTED_HEIGHT.saturating_sub(*height);
        (short, u64::from(*width) * u64::from(*height))
    })
}

/// Brightness, blue and red as webcams send them, turned into RGB.
fn from_yuv(light: u8, blue: u8, red: u8) -> Rgb<u8> {
    let (light, blue, red) = (f32::from(light), f32::from(blue) - 128.0, f32::from(red) - 128.0);
    Rgb([light + 1.402 * red, light - 0.344 * blue - 0.714 * red, light + 1.772 * blue].map(|c| c as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_a_size() {
        assert_eq!(best_size([(640, 480), (1920, 1080), (1280, 720), (3840, 2160)]), Some((1280, 720)));
        assert_eq!(best_size([(320, 240), (640, 480), (0, 0)]), Some((640, 480)));
        assert_eq!(best_size([]), None);
    }
}
