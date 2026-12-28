//! Tells someone holding a QR code up to a webcam how to hold it better. It finds
//! the three large corner squares of a code, which works long before the code
//! itself can be read, and measures how much detail the camera sees. When a code
//! is too far away or too blurry even for that, it looks for its busy pattern.

use image::GrayImage;
use rxing::common::HybridBinarizer;
use rxing::qrcode::detector::{FinderPattern, FinderPatternFinder};
use rxing::{Binarizer, DecodeHints, Luma8LuminanceSource};
use std::time::{Duration, Instant};

/// Camera pixels that each small square of the code needs to be read reliably.
const NEEDED_DETAIL: f32 = 3.0;
/// How far a code may move from one picture to the next, as a share of its size.
const STEADY: f32 = 0.04;
/// Leaves some room around the code.
const FULL: f32 = 0.9;
/// How long "Detected" stays, so that it can be read.
const FOUND: Duration = Duration::from_millis(1500);
/// How long a code may look fine without being read before the advice changes.
const PATIENCE: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Advice {
    /// No code in sight.
    Search,
    Closer,
    Back,
    Steadier,
    /// Close enough and not moving, so it should be read any moment.
    Still,
    /// The same for a while now, so something else is wrong.
    Stuck,
    Found,
}

/// Sizes are shares of the height of the picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aim {
    pub advice: Advice,
    /// The size of the code, or 0 when there is none.
    pub size: f32,
    /// The smallest and largest size at which this code can be read.
    pub good: (f32, f32),
}

impl Aim {
    pub const NOTHING: Self = Self { advice: Advice::Search, size: 0.0, good: (0.45, FULL) };
}

/// Remembers earlier pictures, to notice movement and to keep the advice calm.
pub struct Guide {
    last: Option<(f32, f32)>,
    /// What the last picture alone would say, and what is being said.
    seen: Advice,
    said: Advice,
    found: Option<Instant>,
    still: Option<Instant>,
}

impl Default for Guide {
    fn default() -> Self {
        Self { last: None, seen: Advice::Search, said: Advice::Search, found: None, still: None }
    }
}

impl Guide {
    /// The advice after another picture. `read` says whether a code in it was read.
    pub fn next(&mut self, grey: GrayImage, read: bool, now: Instant) -> Aim {
        let mut aim = self.look(grey);
        if read {
            self.found = Some(now);
        }
        if self.found.is_some_and(|found| now - found < FOUND) {
            aim.advice = Advice::Found;
        }
        if aim.advice != Advice::Still {
            // One shaky picture does not start the wait again.
            if aim.advice != Advice::Steadier {
                self.still = None;
            }
        } else if now - *self.still.get_or_insert(now) > PATIENCE {
            aim.advice = Advice::Stuck;
        }
        // Advice that changes with every picture cannot be followed.
        if aim.advice == self.seen || aim.advice == Advice::Found {
            self.said = aim.advice;
        }
        self.seen = std::mem::replace(&mut aim.advice, self.said);
        aim
    }

    fn look(&mut self, grey: GrayImage) -> Aim {
        let height = grey.height() as f32;
        let last = self.last.take();
        let pattern = pattern(&grey);
        let (centre, side, smallest) = match corners(grey) {
            Some(Found::Code(corners)) => {
                let smallest = corners.side / corners.detail * NEEDED_DETAIL / height;
                (corners.centre, corners.side, smallest.min(FULL * 0.9))
            }
            part => match pattern {
                Some((centre, side)) if part.is_none() || side <= FULL * height => (centre, side, Aim::NOTHING.good.0),
                // Some corners are out of the picture.
                _ if part.is_some() => return Aim { advice: Advice::Back, size: 1.0, ..Aim::NOTHING },
                _ => return Aim::NOTHING,
            },
        };
        let size = side / height;
        self.last = Some(centre);
        let moved = last.map_or(0.0, |last| distance(last, centre) / side);
        let advice = if size < smallest {
            Advice::Closer
        } else if size > FULL {
            Advice::Back
        } else if moved > STEADY {
            Advice::Steadier
        } else {
            Advice::Still
        };
        Aim { advice, size: size.min(1.0), good: (smallest, FULL) }
    }
}

enum Found {
    Code(Corners),
    Part,
}

struct Corners {
    centre: (f32, f32),
    /// The length of one side of the whole code, in pixels.
    side: f32,
    /// The width of one small square, in pixels.
    detail: f32,
}

fn corners(grey: GrayImage) -> Option<Found> {
    let (width, height) = grey.dimensions();
    let binarizer = HybridBinarizer::new(Luma8LuminanceSource::new(grey.into_raw(), width, height).ok()?);
    let mut finder = FinderPatternFinder::new(binarizer.get_black_matrix().ok()?);
    let mut hints = DecodeHints::default();
    hints.TryHarder = Some(true);
    if let Ok(found) = finder.find(&hints)
        && let Some(corners) = check([found.getTopLeft(), found.getTopRight(), found.getBottomLeft()])
    {
        return Some(Found::Code(corners));
    }
    // Seen on many lines, so it is not a chance find.
    finder.getPossibleCenters().iter().any(|corner| corner.getCount() >= 6).then_some(Found::Part)
}

/// The centre and size of a square area that is as busy as a QR code. Fine blocks
/// find a distant code, and coarse ones a code so near that its squares are large.
fn pattern(grey: &GrayImage) -> Option<((f32, f32), f32)> {
    [45, 15, 8].into_iter().find_map(|rows| busy_square(grey, (grey.height() / rows).max(4)))
}

fn busy_square(grey: &GrayImage, block: u32) -> Option<((f32, f32), f32)> {
    let (columns, rows) = ((grey.width() / block) as usize, (grey.height() / block) as usize);
    let mut busy: Vec<bool> = (0..columns * rows)
        .map(|at| is_busy(grey, (at % columns) as u32 * block, (at / columns) as u32 * block, block))
        .collect();
    let mut best = None;
    let mut most = 0;
    for start in 0..busy.len() {
        // Walks over all busy blocks that touch each other.
        let mut open = Vec::new();
        if std::mem::take(&mut busy[start]) {
            open.push(start);
        }
        let (mut count, mut left, mut right, mut top, mut bottom) = (0, columns, 0, rows, 0);
        while let Some(at) = open.pop() {
            let (x, y) = (at % columns, at / columns);
            count += 1;
            (left, right, top, bottom) = (left.min(x), right.max(x), top.min(y), bottom.max(y));
            let beside = [(x > 0, at.wrapping_sub(1)), (x + 1 < columns, at + 1)];
            let above = [(y > 0, at.wrapping_sub(columns)), (y + 1 < rows, at + columns)];
            for (inside, next) in beside.into_iter().chain(above) {
                if inside && std::mem::take(&mut busy[next]) {
                    open.push(next);
                }
            }
        }
        if count <= most {
            continue;
        }
        let (across, down) = (right - left + 1, bottom - top + 1);
        let square = across.max(down) * 2 <= across.min(down) * 3;
        // A code nearer than the picture is tall fills it from top to bottom.
        let full = down == rows;
        if across.min(down) >= 4 && (square || full) && count * 5 >= across * down * 3 {
            most = count;
            let middle = |low: usize, high: usize| (low + high + 1) as f32 / 2.0 * block as f32;
            best = Some(((middle(left, right), middle(top, bottom)), across.max(down) as f32 * block as f32));
        }
    }
    best
}

/// Whether light and dark alternate a few times both across and down a block. The
/// edge of an ordinary object only changes once, and noise does not reach the margin.
fn is_busy(grey: &GrayImage, left: u32, top: u32, block: u32) -> bool {
    const MARGIN: i32 = 7;
    let pixel = |x: u32, y: u32| i32::from(grey.get_pixel(left + x, top + y).0[0]);
    let mean = (0..block * block).map(|at| pixel(at % block, at / block)).sum::<i32>() / (block * block) as i32;
    let changes = |value: &dyn Fn(u32, u32) -> i32| {
        let mut count = 0;
        for line in 0..block {
            let mut side = 0;
            for step in 0..block {
                let value = value(line, step) - mean;
                if value.abs() > MARGIN && value.signum() != side {
                    count += u32::from(side != 0);
                    side = value.signum();
                }
            }
        }
        count
    };
    changes(&|line, step| pixel(step, line)) * 10 >= block * 12
        && changes(&|line, step| pixel(line, step)) * 10 >= block * 12
}

/// Other things in a room can look like a corner square. Three of them in the
/// shape of a code cannot.
fn check([corner, right, below]: [&FinderPattern; 3]) -> Option<Corners> {
    let point = |p: &FinderPattern| {
        let p: rxing::Point = p.into();
        (p.x, p.y)
    };
    let details = [corner, right, below].map(FinderPattern::getEstimatedModuleSize);
    let detail = details.iter().sum::<f32>() / 3.0;
    let (across, down, diagonal) = (
        distance(point(corner), point(right)),
        distance(point(corner), point(below)),
        distance(point(right), point(below)),
    );
    let alike = details.iter().all(|d| (d / detail - 1.0).abs() < 0.35);
    let square = (across / down).max(down / across) < 1.4 && (diagonal / across.hypot(down) - 1.0).abs() < 0.2;
    // Codes are 21 to 177 small squares wide.
    let side = (across + down) / 2.0 + detail * 7.0;
    let (right, below) = (point(right), point(below));
    (alike && square && (16.0..220.0).contains(&(side / detail))).then_some(Corners {
        centre: ((right.0 + below.0) / 2.0, (right.1 + below.1) / 2.0),
        side,
        detail,
    })
}

fn distance(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Luma, imageops};
    use qrcode::{Color, QrCode};

    /// A webcam sized picture with a QR code of about `side` pixels in the middle.
    fn picture(side: u32, right: i64, blur: f32) -> GrayImage {
        let text = "otpauth://totp/Example:sam?secret=JBSWY3DPEHPK3PXP&issuer=Example";
        let code = QrCode::new(text).unwrap();
        let width = code.width() as u32;
        // With the light border every code has.
        let code = GrayImage::from_fn(width + 8, width + 8, |x, y| {
            let inside = (4..width + 4).contains(&x) && (4..width + 4).contains(&y);
            Luma([if inside && code[(x as usize - 4, y as usize - 4)] == Color::Dark { 40 } else { 220 }])
        });
        // Drawn larger first, because a camera does not line up with the squares.
        let code = imageops::resize(&code, code.width() * 16, code.height() * 16, imageops::FilterType::Nearest);
        let code = imageops::resize(&code, side, side, imageops::FilterType::Triangle);
        let mut picture = GrayImage::from_fn(1280, 720, |x, y| Luma([(90 + x / 20 + y / 30) as u8]));
        let middle = |whole: u32| i64::from(whole / 2) - i64::from(side / 2);
        imageops::overlay(&mut picture, &code, middle(1280) + right, middle(720));
        if blur > 0.0 { imageops::blur(&picture, blur) } else { picture }
    }

    fn advice(picture: GrayImage) -> Advice {
        Guide::default().look(picture).advice
    }

    #[test]
    fn distance_from_the_camera() {
        assert_eq!(advice(picture(1, 0, 0.0)), Advice::Search);
        assert_eq!(advice(picture(100, 0, 1.0)), Advice::Closer);
        assert_eq!(advice(picture(420, 0, 1.0)), Advice::Still);
        assert_eq!(advice(picture(1100, 0, 1.0)), Advice::Back);
    }

    #[test]
    fn movement() {
        let mut guide = Guide::default();
        guide.look(picture(420, 0, 1.0));
        assert_eq!(guide.look(picture(420, 60, 1.0)).advice, Advice::Steadier);
        assert_eq!(guide.look(picture(420, 62, 1.0)).advice, Advice::Still);
    }

    #[test]
    fn stays_calm() {
        let mut guide = Guide::default();
        let start = Instant::now();
        let mut at = |milliseconds, side, read| {
            guide.next(picture(side, 0, 1.0), read, start + Duration::from_millis(milliseconds)).advice
        };
        assert_eq!(at(0, 100, false), Advice::Search, "one picture is not enough");
        assert_eq!(at(100, 100, false), Advice::Closer);
        assert_eq!(at(200, 420, true), Advice::Found);
        assert_eq!(at(1000, 420, false), Advice::Found);
        assert_eq!(at(2000, 420, false), Advice::Found);
        assert_eq!(at(2100, 420, false), Advice::Still);
        assert_eq!(at(5500, 420, false), Advice::Still);
        assert_eq!(at(5600, 420, false), Advice::Stuck);
    }
}
