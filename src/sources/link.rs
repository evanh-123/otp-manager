//! `otpauth://totp/...` links, the text inside most setup QR codes.
//! Format: https://github.com/google/google-authenticator/wiki/Key-Uri-Format

use super::{NewAccount, label};
use crate::otp::{Algorithm, normalise_secret};
use percent_encoding::percent_decode_str;
use zeroize::Zeroizing;

pub fn is_link(text: &str) -> bool {
    // Not only "otpauth", because a setup key could start with those letters.
    let start = |start: &str| text.trim_start().get(..start.len()).is_some_and(|text| text.eq_ignore_ascii_case(start));
    start("otpauth://") || start("otpauth-migration://")
}

pub fn parse(text: &str) -> Result<NewAccount, String> {
    let bad = || "That otpauth link is not complete.".to_string();
    let (scheme, rest) = text.trim().split_once("://").ok_or_else(bad)?;
    if scheme.eq_ignore_ascii_case("otpauth-migration") {
        return Err("That is a whole Google Authenticator export, not one account.".into());
    }
    if !scheme.eq_ignore_ascii_case("otpauth") {
        return Err(bad());
    }
    let (path, query) = rest.split_once('?').ok_or_else(bad)?;
    let (kind, label_text) = path.split_once('/').unwrap_or((path, ""));
    if !kind.eq_ignore_ascii_case("totp") {
        return Err("Only time based codes are supported, and that link is for a counter based one.".into());
    }

    let title = decode(label_text)?;
    let (mut issuer, name) = match title.split_once(':') {
        Some((issuer, name)) => (issuer.trim().to_string(), name.trim().to_string()),
        None => (String::new(), title.trim().to_string()),
    };
    let mut account = NewAccount {
        issuer: String::new(),
        name,
        secret: Zeroizing::default(),
        algorithm: Algorithm::Sha1,
        digits: 6,
        period: 30,
    };
    let mut seen = Vec::new();
    for pair in query.split('#').next().unwrap_or("").split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = key.to_ascii_lowercase();
        // With two secrets, another app could show other codes for the same link.
        if ["secret", "digits", "period", "algorithm"].contains(&key.as_str()) {
            if seen.contains(&key) {
                return Err(bad());
            }
            seen.push(key.clone());
        }
        match key.as_str() {
            "secret" => account.secret = normalise_secret(&Zeroizing::new(decode(value)?)),
            // Some sites encode the spaces in their own name as plus signs.
            "issuer" => issuer = decode(&value.replace('+', " "))?.trim().to_string(),
            "digits" => account.digits = value.parse().map_err(|_| bad())?,
            "period" => account.period = value.parse().map_err(|_| bad())?,
            "algorithm" => {
                account.algorithm = match value.to_ascii_uppercase().replace('-', "").as_str() {
                    "SHA1" => Algorithm::Sha1,
                    "SHA256" => Algorithm::Sha256,
                    "SHA512" => Algorithm::Sha512,
                    _ => return Err("The algorithm in that link is not supported.".into()),
                }
            }
            _ => {}
        }
    }
    account.issuer = label(&issuer);
    account.name = label(&account.name);
    account.check()?;
    Ok(account)
}

fn decode(text: &str) -> Result<String, String> {
    percent_decode_str(text)
        .decode_utf8()
        .map(|text| text.into_owned())
        .map_err(|_| "That otpauth link has text that cannot be read.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_link() {
        let a = parse("otpauth://totp/ACME%20Co:jo+test@example.com?secret=jbsw y3dp-ehpk3pxp&issuer=ACME+Co&algorithm=SHA256&digits=8&period=60").unwrap();
        assert_eq!((a.issuer.as_str(), a.name.as_str()), ("ACME Co", "jo+test@example.com"));
        assert_eq!(a.secret.as_str(), "JBSWY3DPEHPK3PXP");
        assert_eq!((a.algorithm, a.digits, a.period), (Algorithm::Sha256, 8, 60));
    }

    #[test]
    fn defaults_and_encoded_colon() {
        let a = parse(" OTPAUTH://TOTP/Example%3A%20jo?secret=JBSWY3DPEHPK3PXP ").unwrap();
        assert_eq!((a.issuer.as_str(), a.name.as_str()), ("Example", "jo"));
        assert_eq!((a.algorithm, a.digits, a.period), (Algorithm::Sha1, 6, 30));
    }

    #[test]
    fn refused_links() {
        for bad in [
            "otpauth",
            "otpauth://totp/x",
            "otpauth://totp/x?issuer=a",
            "otpauth://hotp/x?secret=JBSWY3DPEHPK3PXP&counter=1",
            "otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&period=0",
            "otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&digits=7",
            "otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&algorithm=MD5",
            "otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&secret=MZXW6YTB",
            "otpauth://totp/%ff?secret=JBSWY3DPEHPK3PXP",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(parse("otpauth-migration://offline?data=AA").unwrap_err().contains("Google Authenticator"));
        assert!(!is_link("ótpauth") && !is_link("JBSWY3DP") && !is_link("OTPAUTH2JBSWY3DP"));
    }
}
