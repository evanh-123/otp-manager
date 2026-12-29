//! Ways an account can get into the vault. Each source turns its own input into
//! `NewAccount`s, and everything goes through `NewAccount::check` before saving.
//!
//! `link.rs` reads otpauth links and `phone.rs` reads pictures of QR codes. Codes
//! from email are ready made rather than accounts, so they are in `src/email/`.

pub mod aim;
pub mod link;
pub mod phone;

use crate::otp::{self, Algorithm};
use zeroize::Zeroizing;

/// Drops characters that nobody can see. Some of them turn the text around them the other
/// way, which can make a name look like another one.
pub fn visible(text: &str) -> String {
    let hidden = |c: char| {
        (c.is_control() && !c.is_whitespace())
            || matches!(c, '\u{61c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    text.chars().filter(|c| !hidden(*c)).collect()
}

/// A name from outside, on one line and not endless.
pub fn label(text: &str) -> String {
    visible(text).split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect()
}

/// An account that is not saved yet.
#[derive(Clone, PartialEq)]
pub struct NewAccount {
    pub issuer: String,
    pub name: String,
    /// Normalised base32.
    pub secret: Zeroizing<String>,
    pub algorithm: Algorithm,
    pub digits: u32,
    pub period: u32,
}

/// Leaves out the secret, so that it cannot end up in a message by accident.
impl std::fmt::Debug for NewAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "NewAccount({:?}, {:?})", self.issuer, self.name)
    }
}

impl NewAccount {
    /// The first problem that would stop this account from working.
    pub fn check(&self) -> Result<(), String> {
        if otp::decode_secret(&self.secret).is_none() {
            return Err(
                "That secret is not complete. It should only have the letters A to Z and the digits 2 to 7.".into()
            );
        }
        if !matches!(self.digits, 6 | 8) {
            return Err(format!("Codes with {} digits are not supported, only 6 or 8.", self.digits));
        }
        if !(1..=3600).contains(&self.period) {
            return Err("The period must be between 1 and 3600 seconds.".into());
        }
        Ok(())
    }

    /// Whether both give the same codes, whatever they are called.
    pub fn same_codes(&self, other: &Self) -> bool {
        (self.algorithm, self.digits, self.period) == (other.algorithm, other.digits, other.period)
            && otp::decode_secret(&self.secret) == otp::decode_secret(&other.secret)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_characters() {
        assert_eq!(label(" Pay\u{202e}Pal\u{0}\n\u{2066}Inc \u{200b}"), "PayPal Inc");
        assert_eq!(label("Zoë 日本 👩\u{200d}💻"), "Zoë 日本 👩\u{200d}💻");
        assert_eq!(label(&"x".repeat(5000)).len(), 200);
    }
}
