//! RFC 6238 time based codes (HMAC from RFC 4226) and base32 secrets.

use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Algorithm {
    #[default]
    Sha1,
    Sha256,
    Sha512,
}

/// The code for a Unix time. `digits` must be 6 to 8 and `period` above zero,
/// which `NewAccount::check` guarantees for everything stored in the vault.
pub fn totp(secret: &[u8], algorithm: Algorithm, digits: u32, period: u32, unix: u64) -> String {
    let counter = (unix / u64::from(period)).to_be_bytes();
    match algorithm {
        Algorithm::Sha1 => truncate(&mac::<Hmac<sha1::Sha1>>(secret, &counter), digits),
        Algorithm::Sha256 => truncate(&mac::<Hmac<sha2::Sha256>>(secret, &counter), digits),
        Algorithm::Sha512 => truncate(&mac::<Hmac<sha2::Sha512>>(secret, &counter), digits),
    }
}

fn mac<M: Mac + KeyInit>(secret: &[u8], message: &[u8]) -> Vec<u8> {
    let mut mac = <M as KeyInit>::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(message);
    mac.finalize().into_bytes().to_vec()
}

fn truncate(hash: &[u8], digits: u32) -> String {
    let at = usize::from(hash[hash.len() - 1] & 0x0f);
    let word = u32::from_be_bytes([hash[at], hash[at + 1], hash[at + 2], hash[at + 3]]);
    let code = (word & 0x7fff_ffff) % 10u32.pow(digits);
    format!("{code:0width$}", width = digits as usize)
}

/// Uppercases a typed secret and drops the spaces, dashes and padding that
/// websites add for readability.
pub fn normalise_secret(text: &str) -> Zeroizing<String> {
    Zeroizing::new(
        text.chars().filter(|c| !c.is_whitespace() && *c != '-' && *c != '=').map(|c| c.to_ascii_uppercase()).collect(),
    )
}

/// Decodes a normalised base32 secret. `None` if it has a character outside
/// A-Z and 2-7, or a length no base32 text can have, such as a cut off paste.
pub fn decode_secret(text: &str) -> Option<Zeroizing<Vec<u8>>> {
    if text.is_empty() || matches!(text.len() % 8, 1 | 3 | 6) {
        return None;
    }
    let mut out = Zeroizing::new(Vec::with_capacity(text.len() * 5 / 8));
    let (mut buffer, mut bits) = (0u32, 0);
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'2'..=b'7' => byte - b'2' + 26,
            _ => return None,
        };
        buffer = (buffer << 5 | u32::from(value)) & 0xfff;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    Some(out)
}

/// The opposite of `decode_secret`, without padding.
pub fn encode_secret(bytes: &[u8]) -> Zeroizing<String> {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = Zeroizing::new(String::with_capacity(bytes.len().div_ceil(5) * 8));
    let (mut buffer, mut bits) = (0u32, 0);
    for byte in bytes {
        buffer = (buffer << 8 | u32::from(*byte)) & 0xfff;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[(buffer >> bits & 31) as usize].into());
        }
    }
    if bits > 0 {
        out.push(ALPHABET[(buffer << (5 - bits) & 31) as usize].into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 6238 appendix B, using the seed lengths from erratum 2866.
    #[test]
    fn rfc_6238_vectors() {
        let k20 = b"12345678901234567890".as_slice();
        let k32 = b"12345678901234567890123456789012".as_slice();
        let k64 = b"1234567890123456789012345678901234567890123456789012345678901234".as_slice();
        let vectors = [
            (59, "94287082", "46119246", "90693936"),
            (1111111109, "07081804", "68084774", "25091201"),
            (1111111111, "14050471", "67062674", "99943326"),
            (1234567890, "89005924", "91819424", "93441116"),
            (2000000000, "69279037", "90698825", "38618901"),
            (20000000000, "65353130", "77737706", "47863826"),
        ];
        for (time, sha1, sha256, sha512) in vectors {
            assert_eq!(totp(k20, Algorithm::Sha1, 8, 30, time), sha1, "SHA1 at {time}");
            assert_eq!(totp(k32, Algorithm::Sha256, 8, 30, time), sha256, "SHA256 at {time}");
            assert_eq!(totp(k64, Algorithm::Sha512, 8, 30, time), sha512, "SHA512 at {time}");
            // Six digits are the last six of the eight digit code.
            assert_eq!(totp(k20, Algorithm::Sha1, 6, 30, time), sha1[2..]);
        }
    }

    /// With a period of 1 the counter is the time, so RFC 4226 appendix D applies.
    #[test]
    fn custom_period_matches_rfc_4226_counters() {
        let key = b"12345678901234567890";
        for (counter, code) in ["755224", "287082", "359152", "969429", "338314"].iter().enumerate() {
            let counter = counter as u64;
            assert_eq!(totp(key, Algorithm::Sha1, 6, 1, counter), *code);
            assert_eq!(totp(key, Algorithm::Sha1, 6, 60, counter * 60 + 59), *code);
        }
    }

    #[test]
    fn base32_secrets() {
        // RFC 4648 section 10.
        for (text, bytes) in [("MY======", "f"), ("MZXQ====", "fo"), ("MZXW6===", "foo"), ("mzxw 6ytb-oi", "foobar")] {
            assert_eq!(decode_secret(&normalise_secret(text)).unwrap().as_slice(), bytes.as_bytes());
        }
        for length in 0..=20 {
            let bytes: Vec<u8> = (0..length).map(|i| 255 - i * 11).collect();
            let text = encode_secret(&bytes);
            assert_eq!(decode_secret(&text).map(|b| b.to_vec()).unwrap_or_default(), bytes, "{length} bytes");
        }
        assert_eq!(encode_secret(b"foobar").as_str(), "MZXW6YTBOI");
        for bad in ["", "MZXW1", "M", "MZX", "hello!"] {
            assert!(decode_secret(&normalise_secret(bad)).is_none(), "{bad}");
        }
    }
}
