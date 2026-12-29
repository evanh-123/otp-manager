//! The encrypted file that holds every account.
//!
//! Layout: magic, Argon2id cost (memory, passes, lanes as u32 LE), salt, nonce,
//! then XChaCha20-Poly1305 ciphertext of the JSON `Contents`. Everything before
//! the ciphertext is authenticated with it. Each save uses a new random nonce.

use crate::email::Mailbox;
use crate::otp::{Algorithm, decode_secret, totp};
use crate::sources::NewAccount;
use argon2::Argon2;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

const MAGIC: &[u8; 8] = b"OTPMGR\0\x01";
const KDF_END: usize = 8 + 12 + 16;
const HEADER: usize = KDF_END + 24;
/// 64 MiB and 3 passes, above the OWASP minimum for Argon2id.
const COST: [u32; 3] = [64 * 1024, 3, 1];
/// Refuse a damaged file that asks for absurd work before the password is checked.
const MAX_COST: [u32; 3] = [1024 * 1024, 20, 16];

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Contents {
    pub accounts: Vec<Account>,
    /// Missing in vaults from before the app could read email.
    #[serde(default)]
    pub mailboxes: Vec<Mailbox>,
    /// Codes from email that were used or removed, so that they stay away.
    #[serde(default)]
    pub mail_done: Vec<MailDone>,
    #[serde(default)]
    pub settings: Settings,
}

/// What to do when a code arrives by email. `false` is always what new vaults start with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub popup: bool,
    pub copy: bool,
    /// Whether to show codes that Gmail put under Promotions too.
    pub promotions: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct MailDone {
    pub mailbox: i32,
    pub message: (u32, u32),
    /// When the email arrived, in Unix time.
    pub arrived: u64,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Account {
    pub id: i32,
    pub issuer: String,
    pub name: String,
    pub secret: Zeroizing<String>,
    pub algorithm: Algorithm,
    pub digits: u32,
    pub period: u32,
}

impl Account {
    pub fn code(&self, unix: u64) -> String {
        match decode_secret(&self.secret) {
            Some(key) => totp(&key, self.algorithm, self.digits, self.period, unix),
            None => String::new(),
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum OpenError {
    WrongPassword,
    Other(String),
}

pub struct Vault {
    path: PathBuf,
    /// Magic, cost and salt. These stay the same for as long as the password does.
    kdf: [u8; KDF_END],
    key: Zeroizing<[u8; 32]>,
    contents: Contents,
}

impl Vault {
    pub fn create(path: &Path, password: &str) -> Result<Self, String> {
        if path.exists() {
            return Err("A vault already exists.".into());
        }
        let mut kdf = [0; KDF_END];
        kdf[..8].copy_from_slice(MAGIC);
        for (at, cost) in COST.iter().enumerate() {
            kdf[8 + at * 4..12 + at * 4].copy_from_slice(&cost.to_le_bytes());
        }
        getrandom::fill(&mut kdf[20..]).map_err(|e| e.to_string())?;
        let key = derive(&kdf, password)?;
        let vault = Self { path: path.into(), kdf, key, contents: Contents::default() };
        vault.write(&vault.contents)?;
        Ok(vault)
    }

    pub fn open(path: &Path, password: &str) -> Result<Self, OpenError> {
        let other = |text: &str| OpenError::Other(text.into());
        let file = fs::read(path).map_err(|e| OpenError::Other(format!("The vault could not be read: {e}")))?;
        if file.len() < HEADER || file[..8] != *MAGIC {
            return Err(other("The vault file is damaged, or was made by a newer version."));
        }
        let kdf: [u8; KDF_END] = file[..KDF_END].try_into().unwrap();
        let key = derive(&kdf, password).map_err(OpenError::Other)?;
        let nonce: [u8; 24] = file[KDF_END..HEADER].try_into().unwrap();
        // A damaged file and a wrong password look the same from here.
        let plain = XChaCha20Poly1305::new((&*key).into())
            .decrypt(&XNonce::from(nonce), Payload { msg: &file[HEADER..], aad: &file[..HEADER] })
            .map(Zeroizing::new)
            .map_err(|_| OpenError::WrongPassword)?;
        let contents: Contents =
            serde_json::from_slice(&plain).map_err(|_| other("The vault was made by a newer version."))?;
        // Codes cannot be made with, for example, a period of 0 seconds.
        if contents.accounts.iter().any(|a| !matches!(a.digits, 6 | 8) || !(1..=3600).contains(&a.period)) {
            return Err(other("The vault has an account that this version does not support."));
        }
        Ok(Self { path: path.into(), kdf, key, contents })
    }

    pub fn accounts(&self) -> &[Account] {
        &self.contents.accounts
    }

    /// Whether an account that gives the same codes is saved already.
    pub fn has(&self, new: &NewAccount) -> bool {
        self.accounts().iter().any(|saved| {
            (saved.algorithm, saved.digits, saved.period) == (new.algorithm, new.digits, new.period)
                && decode_secret(&saved.secret) == decode_secret(&new.secret)
        })
    }

    /// Adds all of the accounts in one save, or none of them.
    pub fn add(&mut self, new: Vec<NewAccount>) -> Result<(), String> {
        for account in &new {
            account.check()?;
        }
        let next_id = self.accounts().iter().map(|a| a.id).max().unwrap_or(0) + 1;
        self.change(|contents| {
            contents.accounts.extend(new.into_iter().zip(next_id..).map(|(new, id)| Account {
                id,
                issuer: new.issuer,
                name: new.name,
                secret: new.secret,
                algorithm: new.algorithm,
                digits: new.digits,
                period: new.period,
            }))
        })
    }

    pub fn rename(&mut self, id: i32, issuer: &str, name: &str) -> Result<(), String> {
        self.change(|contents| {
            if let Some(account) = contents.accounts.iter_mut().find(|a| a.id == id) {
                account.issuer = issuer.into();
                account.name = name.into();
            }
        })
    }

    pub fn delete(&mut self, id: i32) -> Result<(), String> {
        self.change(|contents| contents.accounts.retain(|a| a.id != id))
    }

    pub fn mailboxes(&self) -> &[Mailbox] {
        &self.contents.mailboxes
    }

    /// Saves a mailbox under a new id. The same address again replaces the old one.
    pub fn add_mailbox(&mut self, mailbox: Mailbox) -> Result<(), String> {
        let id = self.mailboxes().iter().map(|m| m.id).max().unwrap_or(0) + 1;
        self.change(|contents| {
            contents.mailboxes.retain(|m| !m.address.eq_ignore_ascii_case(&mailbox.address));
            contents.mailboxes.push(Mailbox { id, ..mailbox });
        })
    }

    pub fn remove_mailbox(&mut self, id: i32) -> Result<(), String> {
        self.change(|contents| contents.mailboxes.retain(|m| m.id != id))
    }

    pub fn settings(&self) -> Settings {
        self.contents.settings
    }

    pub fn set_settings(&mut self, settings: Settings) -> Result<(), String> {
        self.change(|contents| contents.settings = settings)
    }

    pub fn mail_done(&self) -> &[MailDone] {
        &self.contents.mail_done
    }

    /// Remembers these, and forgets what arrived before `oldest`.
    pub fn add_mail_done(&mut self, done: Vec<MailDone>, oldest: u64) -> Result<(), String> {
        self.change(|contents| {
            contents.mail_done.extend(done);
            contents.mail_done.retain(|done| done.arrived >= oldest);
        })
    }

    /// Saves first and only then changes what is in memory, so that a failed
    /// save never leaves the window showing something the file does not have.
    fn change(&mut self, edit: impl FnOnce(&mut Contents)) -> Result<(), String> {
        let mut next = self.contents.clone();
        edit(&mut next);
        next.accounts.sort_by_cached_key(|a| (a.issuer.to_lowercase(), a.name.to_lowercase(), a.id));
        self.write(&next)?;
        self.contents = next;
        Ok(())
    }

    fn write(&self, contents: &Contents) -> Result<(), String> {
        // Measured first, because text that grows leaves copies of its start in memory.
        let mut size = Size(0);
        serde_json::to_writer(&mut size, contents).map_err(|e| e.to_string())?;
        let mut plain = Zeroizing::new(Vec::with_capacity(size.0));
        serde_json::to_writer(&mut *plain, contents).map_err(|e| e.to_string())?;
        let mut nonce = [0; 24];
        getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
        let mut file = self.kdf.to_vec();
        file.extend_from_slice(&nonce);
        let sealed = XChaCha20Poly1305::new((&*self.key).into())
            .encrypt(&XNonce::from(nonce), Payload { msg: plain.as_slice(), aad: &file })
            .map_err(|_| "The vault could not be encrypted.")?;
        file.extend_from_slice(&sealed);
        replace_file(&self.path, &file).map_err(|e| format!("The vault could not be saved: {e}"))
    }
}

/// Counts what is written to it.
struct Size(usize);

impl Write for Size {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn derive(kdf: &[u8; KDF_END], password: &str) -> Result<Zeroizing<[u8; 32]>, String> {
    let cost: [u32; 3] = std::array::from_fn(|i| u32::from_le_bytes(kdf[8 + i * 4..12 + i * 4].try_into().unwrap()));
    if cost.iter().zip(MAX_COST).any(|(cost, max)| *cost > max) {
        return Err("The vault file is damaged.".into());
    }
    let params = argon2::Params::new(cost[0], cost[1], cost[2], Some(32)).map_err(|_| "The vault file is damaged.")?;
    let mut key = Zeroizing::new([0; 32]);
    Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params)
        .hash_password_into(password.as_bytes(), &kdf[20..], &mut *key)
        .map_err(|e| e.to_string())?;
    Ok(key)
}

/// Writes next to the target and renames over it, so a crash leaves either the
/// old file or the new one.
fn replace_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temporary = path.with_extension("tmp");
    // Left over from a crash. Always a new file, so that it is private from the start.
    let _ = fs::remove_file(&temporary);
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temporary)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = written.and_then(|()| fs::rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    // On Linux, the new name is only safe from a power cut once the folder is saved too.
    #[cfg(unix)]
    if let Some(folder) = path.parent()
        && result.is_ok()
    {
        let _ = File::open(folder).and_then(|folder| folder.sync_all());
    }
    result
}

/// Whether to warn about a new master password. This only catches the obvious ones: short,
/// a few characters over and over, only digits, or built on a word that everybody tries.
pub fn is_weak(password: &str) -> bool {
    const COMMON: [&str; 8] = ["password", "passwort", "qwerty", "letmein", "iloveyou", "abc123", "12345", "admin"];
    let lower = password.to_lowercase();
    let length = password.chars().count();
    let different = lower.chars().collect::<std::collections::HashSet<_>>().len();
    length > 0
        && (length < 8
            || different < 5
            || length < 14 && password.chars().all(|c| c.is_ascii_digit())
            || length < 14 && COMMON.iter().any(|word| lower.contains(word)))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("otp-manager-test-{}-{name}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn sample(issuer: &str) -> NewAccount {
        crate::sources::link::parse(&format!("otpauth://totp/{issuer}:jo?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"))
            .unwrap()
    }

    #[test]
    fn accounts_survive_a_reopen() {
        let dir = Dir::new("reopen");
        let path = dir.0.join("vault.otp");
        let mut vault = Vault::create(&path, "correct horse").unwrap();
        vault.add(vec![sample("Zed"), sample("acme")]).unwrap();
        let (acme, zed) = (vault.accounts()[0].id, vault.accounts()[1].id);
        assert_ne!(acme, zed);
        vault.rename(zed, "Zed Two", "sam").unwrap();
        assert!(Vault::create(&path, "other").is_err());

        let mut vault = Vault::open(&path, "correct horse").unwrap();
        let names: Vec<_> = vault.accounts().iter().map(|a| (a.issuer.as_str(), a.name.as_str())).collect();
        assert_eq!(names, [("acme", "jo"), ("Zed Two", "sam")]);
        assert_eq!(vault.accounts()[0].code(59), "287082");
        vault.delete(acme).unwrap();
        let mailbox = |password: &str| Mailbox {
            id: 0,
            address: "sam@example.com".into(),
            server: "imap.example.com".into(),
            port: 993,
            password: Zeroizing::new(password.into()),
        };
        vault.add_mailbox(mailbox("old")).unwrap();
        vault.add_mailbox(mailbox("new")).unwrap();
        let reopened = Vault::open(&path, "correct horse").unwrap();
        assert_eq!(reopened.mailboxes().iter().map(|m| m.password.as_str()).collect::<Vec<_>>(), ["new"]);
        let done = |arrived| MailDone { mailbox: 2, message: (7, arrived as u32), arrived };
        vault.add_mail_done(vec![done(10)], 0).unwrap();
        vault.add_mail_done(vec![done(20)], 15).unwrap();
        assert!(Vault::open(&path, "correct horse").unwrap().mail_done() == [done(20)]);
        assert_eq!(vault.settings(), Settings::default());
        vault.set_settings(Settings { popup: true, ..Settings::default() }).unwrap();
        assert_eq!(
            Vault::open(&path, "correct horse").unwrap().settings(),
            Settings { popup: true, ..Settings::default() }
        );
        vault.remove_mailbox(reopened.mailboxes()[0].id).unwrap();
        assert!(vault.mailboxes().is_empty());
        let old: Contents = serde_json::from_str(r#"{"accounts":[]}"#).unwrap();
        assert!(old.mailboxes.is_empty());
        assert_eq!(Vault::open(&path, "correct horse").unwrap().accounts().len(), 1);
    }

    #[test]
    fn file_hides_and_protects_its_contents() {
        let dir = Dir::new("tamper");
        let path = dir.0.join("vault.otp");
        let mut vault = Vault::create(&path, "correct horse").unwrap();
        vault.add(vec![sample("Acme")]).unwrap();
        let good = fs::read(&path).unwrap();
        for plain in ["Acme", "GEZDGNBV", "12345678", "secret"] {
            assert!(!good.windows(plain.len()).any(|w| w == plain.as_bytes()), "{plain} is readable");
        }
        assert_eq!(Vault::open(&path, "wrong").err(), Some(OpenError::WrongPassword));
        // One flipped bit in the salt, the nonce or the ciphertext must be noticed.
        for at in [20, KDF_END, HEADER, good.len() - 1] {
            let mut bad = good.clone();
            bad[at] ^= 1;
            fs::write(&path, &bad).unwrap();
            assert!(Vault::open(&path, "correct horse").is_err(), "byte {at}");
        }
        let mut greedy = good.clone();
        greedy[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        for bad in [&greedy[..], &good[..30], b""] {
            fs::write(&path, bad).unwrap();
            assert!(matches!(Vault::open(&path, "correct horse"), Err(OpenError::Other(_))));
        }
    }

    #[test]
    fn refuses_impossible_accounts() {
        let dir = Dir::new("impossible");
        let path = dir.0.join("vault.otp");
        let mut vault = Vault::create(&path, "pass").unwrap();
        // A crash while saving must not get in the way of the next save.
        fs::write(path.with_extension("tmp"), "old").unwrap();
        let account = |digits, period| Account {
            id: 1,
            issuer: "A".into(),
            name: "b".into(),
            secret: Zeroizing::new("JBSWY3DPEHPK3PXP".into()),
            algorithm: Algorithm::Sha1,
            digits,
            period,
        };
        for (digits, period, fine) in [(6, 30, true), (6, 0, false), (12, 30, false)] {
            vault.change(|contents| contents.accounts = vec![account(digits, period)]).unwrap();
            assert_eq!(Vault::open(&path, "pass").is_ok(), fine, "{digits} {period}");
        }
        assert!(!path.with_extension("tmp").exists());
    }

    #[test]
    fn warns_about_weak_passwords() {
        for weak in ["a", "demo", "aaaaaaaaaaaa", "28122026", "Password2026", "qwerty99"] {
            assert!(is_weak(weak), "{weak}");
        }
        for fine in ["", "maple-otter-77", "tR4!vb9q", "my password is a long sentence"] {
            assert!(!is_weak(fine), "{fine}");
        }
    }
}
