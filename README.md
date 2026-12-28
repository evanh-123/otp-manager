# OTP Manager

A light desktop app for RFC 6238 time based codes. Written in Rust with Slint,
drawn by the CPU, with no browser engine and no network access.

## Build

**Windows 10 or 11.** Install Rust from https://rustup.rs and accept the Visual
Studio C++ build tools it offers. Then, in this folder:

    cargo build --release

The app is `target\release\otp-manager.exe`. It needs no installer.

**Linux.** Install Rust the same way, a C compiler and the fontconfig headers
(`sudo apt install build-essential pkg-config libfontconfig1-dev` on Debian and
Ubuntu). The same command gives `target/release/otp-manager`. It runs on X11 and
Wayland.

**Windows from Linux.** This is how the supplied .exe was made:

    sudo apt install gcc-mingw-w64-x86-64
    rustup target add x86_64-pc-windows-gnu
    cargo build --release --target x86_64-pc-windows-gnu

`cargo test` runs the RFC 6238 vectors, link parsing and vault tests.

## Use

Click a code to copy it. In the search box, Enter copies the first match.
Ctrl+F searches, Ctrl+N adds, Ctrl+L locks and Esc goes back. A copied code is
cleared from the clipboard after 30 seconds if it is still there.

Codes depend on the clock, so keep automatic time on.

## Where things are

| Path | What it does |
|---|---|
| `src/otp.rs` | Code generation and base32 |
| `src/vault.rs` | The encrypted file |
| `src/sources/` | Ways an account gets in. `link.rs` reads otpauth links |
| `src/main.rs` | Connects the window to the vault |
| `ui/` | The window. Colours are in `theme.slint` |

Two later parts have a place in `src/sources/`: `phone.rs` for importing from a
phone and `email.rs` for codes found over IMAP. `sources/mod.rs` says what each
one should hand back.

## Storage and security

Accounts live in one file, `vault.otp`:

- Windows: `%APPDATA%\otp-manager\data\`
- Linux: `~/.local/share/otp-manager/`

Set `OTP_MANAGER_DIR` to use another folder. To back up, copy the file; the
master password opens it on any computer.

The key comes from the master password through Argon2id (64 MiB, 3 passes), and
the file is encrypted with XChaCha20-Poly1305. There is no password recovery.
This protects the file, not a computer that already runs malware: while the app
is unlocked the secrets are in memory, and text typed into the window is not
wiped from memory. The code has had no outside security review.

## Licences

Slint is used under its royalty free licence, which asks for the badge on the
About screen (open it from the unlock screen). The digits are a subset of
JetBrains Mono, under the SIL Open Font License in `ui/fonts/OFL.txt`.
