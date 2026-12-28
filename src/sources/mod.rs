//! Ways an account can get into the vault. Each source turns its own input into
//! `NewAccount`s, and everything goes through `NewAccount::check` before saving.
//!
//! Two later parts belong here:
//! - `phone.rs`: reads exports from a phone app and returns `Vec<NewAccount>`.
//! - `email.rs`: watches an IMAP mailbox. It yields one time codes that already
//!   exist rather than accounts, so it needs its own list in the window. Its
//!   login belongs in `vault::Contents`, so that it is encrypted too.

pub mod link;

use crate::otp::{self, Algorithm};
use zeroize::Zeroizing;

/// An account that is not saved yet.
#[derive(Clone, Debug, PartialEq)]
pub struct NewAccount {
    pub issuer: String,
    pub name: String,
    /// Normalised base32.
    pub secret: Zeroizing<String>,
    pub algorithm: Algorithm,
    pub digits: u32,
    pub period: u32,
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
}
