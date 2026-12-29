//! Accounts from pictures of QR codes, from files, screenshots or a webcam: the setup code a website shows, or an
//! export from Google Authenticator.
//!
//! An export is an `otpauth-migration://offline?data=...` link whose data is a
//! protobuf message with several accounts. A large export is split over several
//! QR codes, which share an id and each say which part they are.

use super::{NewAccount, label, link};
use crate::otp::{Algorithm, encode_secret};
use base64::Engine;
use base64::alphabet;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use image::{DynamicImage, GrayImage, ImageReader, Limits, imageops::FilterType};
use percent_encoding::percent_decode_str;
use std::collections::BTreeMap;
use std::path::Path;
use zeroize::Zeroizing;

/// Some tools drop the padding at the end, so it is optional.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// What has been read so far. More images can be added to the same import, which
/// is how the parts of a split export come together.
#[derive(Default)]
pub struct Import {
    pub accounts: Vec<NewAccount>,
    /// Entries this app cannot use, as (label, reason).
    pub skipped: Vec<(String, String)>,
    exports: BTreeMap<i32, Parts>,
}

#[derive(Default)]
struct Parts {
    size: usize,
    seen: Vec<usize>,
}

impl Import {
    /// Adds what one QR code says. Reading the same code twice changes nothing.
    pub fn add(&mut self, text: &str) -> Result<(), String> {
        if !is_export(text) {
            if !link::is_link(text) {
                return Err("The QR code is not for an authenticator account.".into());
            }
            let account = link::parse(text)?;
            self.push(account);
            return Ok(());
        }
        let export = Export::parse(text).ok_or("The QR code is a Google Authenticator export, but it is damaged.")?;
        if export.size > 1 {
            let parts = self.exports.entry(export.id).or_default();
            parts.size = export.size;
            if !parts.seen.contains(&export.index) {
                parts.seen.push(export.index);
            }
        }
        for entry in export.entries {
            match entry.into_account() {
                Ok(account) => self.push(account),
                Err(skipped) if !self.skipped.contains(&skipped) => self.skipped.push(skipped),
                Err(_) => {}
            }
        }
        Ok(())
    }

    fn push(&mut self, mut account: NewAccount) {
        if account.issuer.is_empty() && account.name.is_empty() {
            account.name = "Unnamed account".into();
        }
        if !self.accounts.iter().any(|known| known.same_codes(&account)) {
            self.accounts.push(account);
        }
    }

    /// For each split export that is not complete: how many QR codes it has, and
    /// which of them are missing, counted from 1.
    pub fn missing(&self) -> Vec<(usize, Vec<usize>)> {
        self.exports
            .values()
            .map(|parts| (parts.size, (0..parts.size).filter(|i| !parts.seen.contains(i)).map(|i| i + 1).collect()))
            .filter(|(_, missing): &(usize, Vec<usize>)| !missing.is_empty())
            .collect()
    }
}

pub fn is_export(text: &str) -> bool {
    const START: &[u8] = b"otpauth-migration://";
    text.trim_start().as_bytes().get(..START.len()).is_some_and(|start| start.eq_ignore_ascii_case(START))
}

/// The text of every QR code in an image file.
pub fn read_image(path: &Path) -> Result<Vec<Zeroizing<String>>, String> {
    let open = || -> image::ImageResult<DynamicImage> {
        let mut reader = ImageReader::open(path)?.with_guessed_format()?;
        let mut limits = Limits::default();
        limits.max_image_width = Some(20_000);
        limits.max_image_height = Some(20_000);
        reader.limits(limits);
        reader.decode()
    };
    let image = open().map_err(|_| "This is not an image that can be opened. Use PNG, JPEG, WebP, BMP or GIF.")?;
    read_picture(&image)
}

/// The text of every QR code in a picture that is already open.
pub fn read_picture(image: &DynamicImage) -> Result<Vec<Zeroizing<String>>, String> {
    let codes = find_codes(image);
    if codes.is_empty() {
        return Err(
            "No readable QR code. Try a sharper, straight on picture where the code fills most of the image.".into()
        );
    }
    Ok(codes)
}

/// Tries the picture at its own size first, then smaller. Large photos often read
/// better that way, because it removes noise and the pixel pattern of a screen.
fn find_codes(image: &DynamicImage) -> Vec<Zeroizing<String>> {
    let longest = image.width().max(image.height());
    let smaller = [1600, 1100, 800].into_iter().filter(|size| *size < longest);
    for size in std::iter::once(longest).chain(smaller) {
        let grey =
            if size == longest { image.to_luma8() } else { image.resize(size, size, FilterType::Triangle).to_luma8() };
        let found = find_codes_once(grey);
        if !found.is_empty() {
            return found;
        }
    }
    Vec::new()
}

/// One quick try. Enough for a webcam, where the next picture comes right after.
pub fn find_codes_once(grey: GrayImage) -> Vec<Zeroizing<String>> {
    let (width, height) = grey.dimensions();
    let grey = grey.into_raw();
    rxing::helpers::detect_multiple_in_luma(grey.clone(), width, height)
        .or_else(|_| rxing::helpers::detect_in_luma(grey, width, height, None).map(|code| vec![code]))
        .unwrap_or_default()
        .iter()
        .map(|code| Zeroizing::new(code.getText().to_string()))
        .collect()
}

struct Export {
    entries: Vec<Entry>,
    size: usize,
    index: usize,
    id: i32,
}

#[derive(Default)]
struct Entry {
    secret: Zeroizing<Vec<u8>>,
    name: String,
    issuer: String,
    algorithm: u64,
    digits: u64,
    kind: u64,
}

impl Export {
    fn parse(text: &str) -> Option<Self> {
        let (_, query) = text.trim().split_once('?')?;
        let data = query.split('&').find_map(|pair| pair.strip_prefix("data="))?;
        // A plus sign that was not percent encoded may have become a space.
        let data = Zeroizing::new(percent_decode_str(data).decode_utf8().ok()?.replace(' ', "+"));
        let bytes = Zeroizing::new(BASE64.decode(data.as_bytes()).ok()?);

        let mut export = Self { entries: Vec::new(), size: 1, index: 0, id: 0 };
        for field in Fields(&bytes) {
            match field? {
                (1, Value::Bytes(entry)) => export.entries.push(Entry::parse(entry)?),
                (3, Value::Number(size)) => export.size = usize::try_from(size).ok()?,
                (4, Value::Number(index)) => export.index = usize::try_from(index).ok()?,
                (5, Value::Number(id)) => export.id = id as i32,
                _ => {}
            }
        }
        // The limit is far above any real export, and keeps the list of missing parts sane.
        (!export.entries.is_empty() && export.size <= 1000 && export.index < export.size.max(1)).then_some(export)
    }
}

impl Entry {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let mut entry = Self::default();
        let text = |bytes: &[u8]| label(&String::from_utf8_lossy(bytes));
        for field in Fields(bytes) {
            match field? {
                (1, Value::Bytes(secret)) => entry.secret = Zeroizing::new(secret.to_vec()),
                (2, Value::Bytes(name)) => entry.name = text(name),
                (3, Value::Bytes(issuer)) => entry.issuer = text(issuer),
                (4, Value::Number(algorithm)) => entry.algorithm = algorithm,
                (5, Value::Number(digits)) => entry.digits = digits,
                (6, Value::Number(kind)) => entry.kind = kind,
                _ => {}
            }
        }
        Some(entry)
    }

    /// Zero means that the phone did not say, so it gets the usual value.
    fn into_account(self) -> Result<NewAccount, (String, String)> {
        // Names often repeat the service, as in "GitHub:sam".
        let (mut issuer, mut name) = (self.issuer, self.name);
        if let Some((before, after)) = name.split_once(':')
            && (issuer.is_empty() || issuer.eq_ignore_ascii_case(before.trim()))
        {
            (issuer, name) = (if issuer.is_empty() { before.trim().into() } else { issuer }, after.trim().into());
        }
        let title = match (issuer.as_str(), name.as_str()) {
            ("", "") => "Unnamed account".to_string(),
            ("", only) | (only, "") => only.to_string(),
            (issuer, name) => format!("{issuer}, {name}"),
        };
        let skip = |reason: &str| (title.clone(), reason.to_string());
        match self.kind {
            0 | 2 => {}
            1 => return Err(skip("counter based codes are not supported")),
            _ => return Err(skip("its kind of code is not supported")),
        }
        let algorithm = match self.algorithm {
            0 | 1 => Algorithm::Sha1,
            2 => Algorithm::Sha256,
            3 => Algorithm::Sha512,
            _ => return Err(skip("its algorithm is not supported")),
        };
        let digits = match self.digits {
            0 | 1 => 6,
            2 => 8,
            _ => return Err(skip("its code length is not supported")),
        };
        // The export has no period, because Google Authenticator only does 30 seconds.
        let account = NewAccount { issuer, name, secret: encode_secret(&self.secret), algorithm, digits, period: 30 };
        account.check().map_err(|_| skip("its secret is missing"))?;
        Ok(account)
    }
}

enum Value<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

/// The fields of a protobuf message as (number, value), or `None` once where the
/// message is damaged.
struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn number(&mut self) -> Option<u64> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let (byte, rest) = self.0.split_first()?;
            self.0 = rest;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn field(&mut self) -> Option<(u64, Value<'a>)> {
        let tag = self.number()?;
        let value = match tag & 7 {
            0 => Value::Number(self.number()?),
            1 => Value::Bytes(self.take(8)?),
            2 => {
                let length = usize::try_from(self.number()?).ok()?;
                Value::Bytes(self.take(length)?)
            }
            5 => Value::Bytes(self.take(4)?),
            _ => return None,
        };
        Some((tag >> 3, value))
    }
}

impl<'a> Iterator for Fields<'a> {
    type Item = Option<(u64, Value<'a>)>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.0.is_empty() {
            return None;
        }
        let field = self.field();
        if field.is_none() {
            self.0 = &[];
        }
        Some(field)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A protobuf field that holds bytes. Lengths here stay below 128.
    fn bytes(number: u8, value: &[u8]) -> Vec<u8> {
        [&[number << 3 | 2, value.len() as u8], value].concat()
    }

    fn entry(secret: &[u8], name: &str, issuer: &str, [algorithm, digits, kind]: [u8; 3]) -> Vec<u8> {
        let numbers = [4 << 3, algorithm, 5 << 3, digits, 6 << 3, kind];
        bytes(1, &[bytes(1, secret), bytes(2, name.as_bytes()), bytes(3, issuer.as_bytes()), numbers.to_vec()].concat())
    }

    fn export(entries: &[Vec<u8>], size: u8, index: u8) -> String {
        let numbers = [2 << 3, 1, 3 << 3, size, 4 << 3, index, 5 << 3, 99];
        let data = BASE64.encode([entries.concat(), numbers.to_vec()].concat());
        let data = data.replace('+', "%2B").replace('/', "%2F").replace('=', "%3D");
        format!("otpauth-migration://offline?data={data}")
    }

    /// The example from https://github.com/dim13/otpauth, so not made by the code above.
    #[test]
    fn published_example() {
        let mut import = Import::default();
        import
            .add(
                "otpauth-migration://offline?data=CjEKCkhlbGxvId6tvu8SGEV4YW1wbGU6YWxpY2VAZ29vZ2xlLmNvbRoHRXhhbXBsZTAC",
            )
            .unwrap();
        let account = &import.accounts[0];
        assert_eq!((account.issuer.as_str(), account.name.as_str()), ("Example", "alice@google.com"));
        assert_eq!(account.secret.as_str(), "JBSWY3DPEHPK3PXP");
        assert_eq!((account.algorithm, account.digits, account.period), (Algorithm::Sha1, 6, 30));
    }

    #[test]
    fn several_accounts_and_unsupported_ones() {
        let text = export(
            &[
                entry(b"secret one", "GitHub:sam", "GitHub", [1, 1, 2]),
                entry(b"secret two", "sam", "Bank", [3, 2, 2]),
                entry(b"secret three", "old", "Counter", [1, 1, 1]),
                entry(b"secret four", "weak", "", [4, 1, 2]),
                entry(b"", "empty", "", [1, 1, 2]),
                entry(b"secret five", "odd", "", [1, 1, 3]),
                entry(b"secret one", "same again", "", [1, 1, 2]),
            ],
            1,
            0,
        );
        let mut import = Import::default();
        import.add(&text).unwrap();
        import.add(&text).unwrap();
        let names: Vec<_> = import.accounts.iter().map(|a| (a.issuer.as_str(), a.name.as_str())).collect();
        assert_eq!(names, [("GitHub", "sam"), ("Bank", "sam")]);
        assert_eq!((import.accounts[1].algorithm, import.accounts[1].digits), (Algorithm::Sha512, 8));
        let skipped: Vec<_> = import.skipped.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(skipped, ["Counter, old", "weak", "empty", "odd"]);
        assert!(import.missing().is_empty());
    }

    #[test]
    fn split_export_in_any_order() {
        let part = |index: u8| export(&[entry(&[index + 1; 10], "sam", "", [1, 1, 2])], 3, index);
        let mut import = Import::default();
        import.add(&part(2)).unwrap();
        import.add(&part(0)).unwrap();
        assert_eq!(import.missing(), [(3, vec![2])]);
        import.add(&part(1)).unwrap();
        assert!(import.missing().is_empty());
        assert_eq!(import.accounts.len(), 3);
    }

    #[test]
    fn damaged_exports_are_refused() {
        let good = export(&[entry(b"secret one", "sam", "GitHub", [1, 1, 2])], 1, 0);
        for end in 0..good.len() - 1 {
            // Never a crash, whatever the cut. Some cuts only lose the last numbers.
            let _ = Import::default().add(&good[..end]);
        }
        for bad in [
            "https://example.com",
            "otpauth-migration://offline",
            "otpauth-migration://offline?data=",
            "otpauth-migration://offline?data=!!!!",
            "otpauth-migration://offline?data=CjEKCkhlbGxv",
            &export(&[entry(b"secret one", "sam", "", [1, 1, 2])], 2, 5),
        ] {
            assert!(Import::default().add(bad).is_err(), "{bad}");
        }
    }
}
