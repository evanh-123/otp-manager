# OTP Manager

> **Not independently reviewed.** Nobody outside this project has checked its security.
> Most of the code was written with Claude. Keep your recovery codes, and do not make
> this the only place that has your accounts.

A light desktop app for RFC 6238 time based codes. Written in Rust with Slint,
drawn by the CPU, with no browser engine. It only goes online to read email for
codes, and only if you connect a mailbox.

## Build

**Windows 10 or 11.** Install Rust from https://rustup.rs and accept the Visual
Studio C++ build tools it offers. Then, in this folder:

    cargo build --locked --release

The app is `target\release\otp-manager.exe`. It needs no installer. The N editions
of Windows need Microsoft's free Media Feature Pack first, for the webcam.

**Linux.** Install Rust the same way, a C compiler, and the fontconfig and OpenSSL
headers (`sudo apt install build-essential pkg-config libfontconfig1-dev libssl-dev`
on Debian and Ubuntu). The same command gives `target/release/otp-manager`. It runs
on X11 and Wayland.

**Windows from Linux.** This is how the supplied .exe was made:

    sudo apt install gcc-mingw-w64-x86-64
    rustup target add x86_64-pc-windows-gnu
    cargo build --locked --release --target x86_64-pc-windows-gnu

`cargo test` runs the RFC 6238 vectors, link parsing, vault and email code tests.

## Use

Add accounts with the + button, in one of three ways:

- **QR code:** take a screenshot of the code and press Ctrl+V, or choose image files.
- **Webcam:** hold the code up to the camera, which is only on while that tab is open.
  It says when to move closer, further away or hold steadier.
- **Setup key:** paste or type the key or otpauth link.

An export from Google Authenticator works in the first two. In its menu, tap
Transfer codes, then Export codes. Many accounts are split over several QR codes,
and the app says which ones it still needs. Counter based codes are not supported.

Closing the window keeps the app in the tray, by the clock. Right click the icon to
see your codes and click one to copy it. Left click opens the window. Quit is in the
same menu. The app stays unlocked in the tray until you lock it. Windows may hide the
icon under the ^ arrow; drag it out to keep it in view. On Linux desktops without a
tray, such as GNOME without the AppIndicator extension, closing the window quits.

Click a code to copy it. In the search box, Enter copies the first match.
Ctrl+F searches, Ctrl+N adds, Ctrl+L locks and Esc goes back. A copied code is
cleared from the clipboard after 30 seconds if it is still there.

## Codes from email

The envelope button connects a mailbox over IMAP and shows the steps for it. Gmail,
Yahoo and iCloud need an app password. IMAP itself is always on in Gmail. Outlook and
Hotmail do not work, because Microsoft only accepts its own OAuth sign-in.

While the app is unlocked, including in the tray, it waits for new email and looks for
a one time code in it. It checks every 5 seconds, and the refresh button, F5 or Ctrl+R
checks right away. Codes show for 15 minutes, or until
30 seconds after you copy one. The X removes one right away. Only the inbox is read, so codes in
spam or moved by a filter are missed. Codes in emails that Gmail puts under Promotions
are skipped, which the settings can turn off. Nothing in the mailbox is changed, and email
stays marked as unread. A small neural network finds the
code. It is part of the app and runs on the processor, so no email leaves the PC. It can
miss a code or pick a wrong number. `training/` has how it was made and tested.

The settings (the button with the sliders) can show a notification when a code arrives, and
copy it right away. Both start switched off. On Linux, the notification can take the
keyboard for a moment, depending on the desktop.

## Clock

Codes depend on the clock, so keep automatic time on.

## Where things are

| Path | What it does |
|---|---|
| `src/otp.rs` | Code generation and base32 |
| `src/vault.rs` | The encrypted file |
| `src/sources/` | Ways an account gets in. `link.rs` reads otpauth links, `phone.rs` reads QR codes and exports, `aim.rs` helps to hold a code up to the webcam |
| `src/email/` | Reads mailboxes. `imap.rs` talks to the server, `code.rs` finds the code in a message |
| `src/camera/` | Webcam pictures, for Windows and Linux |
| `src/main.rs` | Connects the window to the vault |
| `ui/` | The window and tray menu. Colours are in `theme.slint` |

To try the webcam tab without a webcam, set `OTP_MANAGER_FAKE_CAMERA` to a folder
of images and use a debug build (`cargo run`).

## Storage and security

Accounts and app passwords for email live in one file, `vault.otp`:

- Windows: `%APPDATA%\otp-manager\data\`
- Linux: `~/.local/share/otp-manager/`

Set `OTP_MANAGER_DIR` to use another folder. To back up, copy the file; the
master password opens it on any computer.

The key comes from the master password through Argon2id (64 MiB, 3 passes), and
the file is encrypted with XChaCha20-Poly1305. There is no password recovery.
This protects the file, not a computer that already runs malware: while the app
is unlocked the secrets are in memory, an app password can open the whole mailbox, and text typed into the window is not
wiped from memory.

## Licences

The code of this app is under the MIT license, in `LICENSE`.

Slint is used under its royalty free licence, which asks for the badge on the
About screen (open it from the unlock screen). The digits are a subset of
JetBrains Mono, under the SIL Open Font License in `ui/fonts/OFL.txt`.
