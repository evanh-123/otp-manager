#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod camera;
mod email;
mod otp;
mod sources;
mod vault;

use arboard::Clipboard;
use image::{DynamicImage, RgbImage, RgbaImage, imageops};
use otp::Algorithm;
use slint::winit_030::{WinitWindowAccessor, winit};
use slint::{ComponentHandle, Image, Model, ModelRc, SharedPixelBuffer, SharedString, Timer, TimerMode, VecModel};
use sources::{NewAccount, aim, link, phone};
use std::cell::{Cell, RefCell};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use vault::{MailDone, OpenError, Settings, Vault};
use zeroize::Zeroizing;

slint::include_modules!();

const COPIED_LABEL: Duration = Duration::from_millis(1500);
const CLIPBOARD_LIFETIME: Duration = Duration::from_secs(30);

/// How long the notification for a new code stays.
const POPUP: Duration = Duration::from_secs(12);
/// Only this new, an email code is announced. After a pause, older ones can come in too.
const NEWS: u64 = 3 * 60;

/// A second copy leaves this file in the data folder to ask the first to show itself.
const SHOW_FILE: &str = "show";

struct App {
    window: slint::Weak<AppWindow>,
    tray: slint::Weak<Tray>,
    tray_rows: Rc<VecModel<TrayRow>>,
    watches: Vec<Watch>,
    /// Newest first.
    mail_codes: Vec<MailCode>,
    /// Mailbox and message of codes that were used or removed. These would come back
    /// otherwise, because connecting again also reads recent email.
    mail_done: Vec<(i32, (u32, u32))>,
    /// Never used twice, so that a menu that is still open cannot copy a newer code.
    last_mail_id: i32,
    mail_rows: Rc<VecModel<MailRow>>,
    path: PathBuf,
    /// `Some` while unlocked.
    vault: Option<Vault>,
    rows: Rc<VecModel<Row>>,
    /// What has been found so far while adding from pictures or a webcam.
    import: phone::Import,
    /// `Some` while the webcam is on.
    camera: Option<camera::Running>,
    camera_index: usize,
    /// Counts camera starts, to tell apart what a stopped camera still sends.
    camera_run: usize,
    copied: Option<i32>,
    clipboard: Option<Clipboard>,
    tick: Timer,
    copied_timer: Timer,
    /// The code that was copied last, until it is cleared.
    clipboard_code: Zeroizing<String>,
    clipboard_timer: Timer,
    popup: Option<CodePopup>,
    popup_timer: Timer,
    _show_timer: Timer,
}

/// A connected mailbox.
struct Watch {
    id: i32,
    status: Status,
    /// Whether it went through the email that was there already.
    ready: bool,
    /// Whether it was asked to look for new email right now.
    checking: bool,
    /// The newest email without a code: when it arrived, and its subject.
    no_code: Option<(u64, String)>,
    running: email::Running,
}

enum Status {
    Connecting,
    Watching,
    Waiting(String),
    Refused,
}

struct MailCode {
    /// Below zero, to share `copy` with accounts, which count up from one.
    id: i32,
    mailbox: i32,
    found: email::Code,
    /// When to stop showing it, in Unix time. Sooner once it has been copied.
    until: u64,
}

/// Only the newest codes from email are shown.
const MAIL_ROWS: usize = 2;

thread_local! {
    /// Tells the window hook that the next window is a notification.
    static MAKING_POPUP: Cell<bool> = const { Cell::new(false) };
    /// Lives on the window's thread, so that the password thread can hand its
    /// result back without sharing any of this.
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `work` on the state and the window.
fn with_app(work: impl FnOnce(&mut App, &AppWindow)) {
    APP.with_borrow_mut(|app| {
        if let Some(app) = app
            && let Some(window) = app.window.upgrade()
        {
            work(app, &window);
        }
    });
}

fn main() -> Result<(), slint::PlatformError> {
    slint::BackendSelector::new().with_winit_window_attributes_hook(window_attributes).select()?;
    let (folder, _lock) = match prepare_folder() {
        // The lock is held until the end: two running copies would overwrite each
        // other's saves.
        Ok(ready) => ready,
        Err(Blocked::Open(folder)) if show_other_copy(&folder) => return Ok(()),
        Err(blocked) => {
            let window = AppWindow::new()?;
            window.set_blocked_reason(match blocked {
                Blocked::Open(_) => "OTP Manager is already open.".into(),
                Blocked::Folder(reason) => reason.into(),
            });
            window.set_page(Page::Blocked);
            return window.run();
        }
    };
    let window = AppWindow::new()?;
    let path = folder.join("vault.otp");
    window.set_page(if path.exists() { Page::Unlock } else { Page::Create });
    let tray = Tray::new()?;
    start(&window, &tray, path);

    // Without a place for the icon, closing the window ends the app as usual.
    if tray_available() {
        tray.show()?;
        window.window().on_close_requested(|| {
            with_app(App::closed);
            slint::CloseRequestResponse::HideWindow
        });
    }
    window.show()?;
    let result = slint::run_event_loop();
    // The timer that does this ends with the app.
    with_app(|app, _| app.clear_clipboard());
    result
}

/// A notification must not take the keyboard away from what someone is typing into.
fn window_attributes(attributes: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
    if !MAKING_POPUP.get() {
        return attributes;
    }
    let attributes = attributes
        .with_active(false)
        .with_decorations(false)
        .with_window_level(winit::window::WindowLevel::AlwaysOnTop);
    #[cfg(windows)]
    let attributes = winit::platform::windows::WindowAttributesExtWindows::with_skip_taskbar(attributes, true);
    #[cfg(target_os = "linux")]
    let attributes = winit::platform::x11::WindowAttributesExtX11::with_x11_window_type(
        attributes,
        vec![winit::platform::x11::WindowType::Notification],
    );
    attributes
}

/// The right and bottom edge of the free part of the main screen, in pixels.
#[cfg(windows)]
fn screen_corner(_: &AppWindow) -> Option<(i32, i32)> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SystemParametersInfoW};
    let mut area = RECT::default();
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut area).cast()), Default::default()) }.ok()?;
    Some((area.right, area.bottom))
}

#[cfg(not(windows))]
fn screen_corner(window: &AppWindow) -> Option<(i32, i32)> {
    let corner = window.window().with_winit_window(|window| {
        let screen = window.primary_monitor().or_else(|| window.available_monitors().next())?;
        let (at, size) = (screen.position(), screen.size());
        // Leaves room for a panel.
        Some((at.x + size.width as i32, at.y + size.height as i32 - 40))
    });
    corner.flatten()
}

enum Blocked {
    /// Another copy is using this folder.
    Open(PathBuf),
    Folder(String),
}

fn prepare_folder() -> Result<(PathBuf, File), Blocked> {
    let folder = match std::env::var_os("OTP_MANAGER_DIR") {
        Some(folder) => PathBuf::from(folder),
        None => directories::ProjectDirs::from("", "", "otp-manager")
            .ok_or_else(|| Blocked::Folder("Your user folder could not be found.".into()))?
            .data_dir()
            .to_path_buf(),
    };
    let failed = |e: std::io::Error| Blocked::Folder(format!("The folder {} cannot be used: {e}", folder.display()));
    fs::create_dir_all(&folder).map_err(failed)?;
    let lock = File::options().write(true).create(true).truncate(false).open(folder.join("lock")).map_err(failed)?;
    match lock.try_lock() {
        Ok(()) => Ok((folder, lock)),
        Err(fs::TryLockError::WouldBlock) => Err(Blocked::Open(folder)),
        Err(fs::TryLockError::Error(e)) => Err(failed(e)),
    }
}

/// Asks the copy that is already running to show its window. Returns whether it did.
fn show_other_copy(folder: &Path) -> bool {
    // Windows only lets the program someone just started put a window in front,
    // so pass that right on.
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    let file = folder.join(SHOW_FILE);
    if fs::write(&file, "").is_err() {
        return false;
    }
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(100));
        if !file.exists() {
            return true;
        }
    }
    let _ = fs::remove_file(&file);
    false
}

/// Some Linux desktops, such as GNOME without an extension, have no tray.
#[cfg(target_os = "linux")]
fn tray_available() -> bool {
    zbus::blocking::Connection::session()
        .and_then(|bus| {
            Ok(zbus::blocking::fdo::DBusProxy::new(&bus)?
                .name_has_owner("org.kde.StatusNotifierWatcher".try_into()?)?)
        })
        .unwrap_or(false)
}

#[cfg(not(target_os = "linux"))]
fn tray_available() -> bool {
    true
}

/// Windows would replace an open menu under the pointer, so changes wait for it to close.
#[cfg(windows)]
fn tray_menu_open() -> bool {
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{GUI_INMENUMODE, GUITHREADINFO, GetGUIThreadInfo};
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    unsafe { GetGUIThreadInfo(GetCurrentThreadId(), &mut info) }.is_ok() && info.flags.contains(GUI_INMENUMODE)
}

#[cfg(not(windows))]
fn tray_menu_open() -> bool {
    false
}

fn start(window: &AppWindow, tray: &Tray, path: PathBuf) {
    let show_file = path.with_file_name(SHOW_FILE);
    let _ = fs::remove_file(&show_file);
    let show_timer = Timer::default();
    show_timer.start(TimerMode::Repeated, Duration::from_millis(500), move || {
        if fs::remove_file(&show_file).is_ok() {
            with_app(App::open_window);
        }
    });
    let mail_rows = Rc::new(VecModel::default());
    window.set_mail_rows(ModelRc::from(mail_rows.clone()));
    let tray_rows = Rc::new(VecModel::default());
    tray.set_rows(ModelRc::from(tray_rows.clone()));
    let rows = Rc::new(VecModel::default());
    window.set_rows(ModelRc::from(rows.clone()));
    let app = App {
        window: window.as_weak(),
        tray: tray.as_weak(),
        tray_rows,
        watches: Vec::new(),
        mail_codes: Vec::new(),
        mail_done: Vec::new(),
        last_mail_id: 0,
        mail_rows,
        path,
        vault: None,
        rows,
        import: phone::Import::default(),
        camera: None,
        camera_index: 0,
        camera_run: 0,
        copied: None,
        clipboard: None,
        tick: Timer::default(),
        copied_timer: Timer::default(),
        clipboard_code: Zeroizing::default(),
        clipboard_timer: Timer::default(),
        popup: None,
        popup_timer: Timer::default(),
        _show_timer: show_timer,
    };
    APP.set(Some(app));

    tray.on_open(|| with_app(App::open_window));
    tray.on_copy(|id| {
        with_app(|app, window| {
            app.copy(window, id);
            // The reason shows in the window.
            if !window.get_error().is_empty() {
                app.open_window(window);
            }
        })
    });
    tray.on_lock(|| with_app(App::lock));
    tray.on_quit(|| {
        let _ = slint::quit_event_loop();
    });

    window.on_submit_password(|first, second, agreed| {
        with_app(|app, window| app.submit_password(window, &first, &second, agreed))
    });
    window.on_weak_password(|password| vault::is_weak(&password));
    window.on_lock(|| with_app(App::lock));
    window.on_search(|| with_app(App::show_rows));
    window.on_copy(|id| with_app(|app, window| app.copy(window, id)));
    window.on_copy_first(|| {
        with_app(|app, window| {
            if let Some(row) = app.rows.row_data(0) {
                app.copy(window, row.id);
            }
        })
    });
    window.set_screenshot_keys(if cfg!(windows) { "Win + Shift + S" } else { "your screenshot key" }.into());
    window.on_open_add(|| {
        with_app(|app, window| {
            clear_draft(window);
            app.clear_import(window);
            window.set_page(Page::Add);
        })
    });
    window.on_method_changed(|| with_app(App::method_changed));
    window.on_next_camera(|| {
        with_app(|app, window| {
            app.camera_index += 1;
            app.start_camera(window);
        })
    });
    window.on_paste(|| {
        let mut handled = false;
        with_app(|app, window| handled = app.paste(window));
        handled
    });
    window.on_choose_images(choose_images);
    window.on_save_import(|| with_app(App::save_import));
    window.on_secret_edited(|| with_app(|_, window| secret_edited(window)));
    window.on_draft_changed(|| with_app(|_, window| draft_changed(window)));
    window.on_save_new(|| with_app(App::save_new));
    window.on_open_edit(|id| with_app(|app, window| app.open_edit(window, id)));
    window.on_save_edit(|| with_app(App::save_edit));
    window.on_delete(|id| {
        with_app(|app, window| {
            let result = app.vault.as_mut().map_or(Ok(()), |vault| vault.delete(id));
            app.finish(window, result);
        })
    });
    window.on_open_settings(|| {
        with_app(|app, window| {
            app.show_settings(window);
            window.set_error("".into());
            window.set_page(Page::Settings);
        })
    });
    window.on_save_settings(|| {
        with_app(|app, window| {
            let settings = Settings {
                popup: window.get_popup_codes(),
                copy: window.get_copy_codes(),
                promotions: !window.get_skip_promotions(),
            };
            let before = app.vault.as_ref().map(|vault| vault.settings()).unwrap_or_default();
            let result = app.vault.as_mut().map_or(Ok(()), |vault| vault.set_settings(settings));
            window.set_error(result.err().unwrap_or_default().into());
            app.show_settings(window);
            if settings.promotions && !before.promotions {
                // Looks again for the ones that were skipped.
                app.refresh_mail(window);
            } else if before.promotions && !settings.promotions {
                app.mail_codes.retain(|mail| !mail.found.promotion);
                app.show_mail(window);
            }
        })
    });
    window.on_refresh_mail(|| with_app(App::refresh_mail));
    window.on_dismiss_mail(|id| with_app(|app, window| app.dismiss_mail(window, id)));
    window.on_open_email(|| with_app(App::open_email));
    window.on_open_link(|link| {
        with_app(|_, window| {
            if webbrowser::open(&link).is_err() {
                window.set_error(slint::format!("Your browser did not open. Go to {link} yourself."));
            }
        })
    });
    window.on_connect_mailbox(|| with_app(App::connect_mailbox));
    window.on_remove_mailbox(|id| {
        with_app(|app, window| {
            let Some(vault) = &mut app.vault else { return };
            if let Err(problem) = vault.remove_mailbox(id) {
                return window.set_error(problem.into());
            }
            app.watches.retain(|watch| watch.id != id);
            app.mail_codes.retain(|code| code.mailbox != id);
            app.show_mail(window);
            app.open_email(window);
        })
    });
    window.on_back(|| with_app(|app, window| app.finish(window, Ok(()))));
}

impl App {
    /// Shows the window, or brings it to the front.
    fn open_window(&mut self, window: &AppWindow) {
        self.refresh_rows();
        let _ = window.show();
        window.window().set_minimized(false);
        // A window that was hidden only exists a moment later.
        let window = window.as_weak();
        Timer::single_shot(Duration::from_millis(50), move || {
            if let Some(window) = window.upgrade() {
                window.window().with_winit_window(|window| window.focus_window());
            }
        });
    }

    /// The window was closed, and the app stays in the tray. This also turns the
    /// webcam off.
    fn closed(&mut self, window: &AppWindow) {
        if matches!(window.get_page(), Page::Add | Page::Edit | Page::Settings)
            || (window.get_page() == Page::Email && !window.get_busy())
        {
            self.finish(window, Ok(()));
        }
    }

    /// Updates the tray menu when a code or an account has changed.
    fn show_tray(&self) {
        let Some(tray) = self.tray.upgrade() else { return };
        if tray_menu_open() {
            return;
        }
        let now = unix_time().as_secs();
        let accounts = self.vault.as_ref().map(|vault| vault.accounts()).unwrap_or_default();
        let mail = self.mail_codes.iter().take(MAIL_ROWS);
        let rows: Vec<_> = mail
            .map(|mail| TrayRow {
                id: mail.id,
                text: menu_line(&format!("{} (email)", mail.found.service), &mail.found.code),
            })
            .chain(accounts.iter().map(|a| TrayRow { id: a.id, text: tray_text(a, now) }))
            .collect();
        tray.set_unlocked(self.vault.is_some());
        if !self.tray_rows.iter().eq(rows.iter().cloned()) {
            self.tray_rows.set_vec(rows);
        }
    }

    /// The password hash takes a noticeable moment by design, so it runs on its
    /// own thread and the window stays responsive.
    fn submit_password(&mut self, window: &AppWindow, first: &str, second: &str, agreed: bool) {
        let creating = window.get_page() == Page::Create;
        let problem = match () {
            _ if first.is_empty() => Some("Type your master password."),
            _ if creating && first != second => Some("The two passwords are not the same."),
            _ if creating && !agreed && vault::is_weak(first) => {
                Some("Choose a stronger password, or tick the box to use this one.")
            }
            _ => None,
        };
        if let Some(problem) = problem {
            return window.set_error(problem.into());
        }
        window.set_error("".into());
        window.set_busy(true);
        let password = Zeroizing::new(first.to_string());
        let path = self.path.clone();
        std::thread::spawn(move || {
            let result = if creating {
                Vault::create(&path, &password)
            } else {
                Vault::open(&path, &password).map_err(|e| match e {
                    OpenError::WrongPassword => "That password does not open this vault.".into(),
                    OpenError::Other(text) => text,
                })
            };
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|app, window| {
                    window.set_busy(false);
                    match result {
                        Ok(vault) => {
                            app.vault = Some(vault);
                            app.finish(window, Ok(()));
                            app.watch_mailboxes(window);
                            app.schedule_tick();
                        }
                        Err(problem) => window.set_error(problem.into()),
                    }
                });
            });
        });
    }

    fn lock(&mut self, window: &AppWindow) {
        self.vault = None;
        // Closes the connections.
        self.watches.clear();
        self.mail_codes.clear();
        self.hide_popup();
        self.show_mail(window);
        self.copied = None;
        self.clear_import(window);
        self.tick.stop();
        self.rows.set_vec(vec![]);
        window.set_account_count(0);
        self.show_tray();
        clear_draft(window);
        window.set_query("".into());
        window.set_page(Page::Unlock);
    }

    /// Returns to the list after a change, or stays and shows why it failed.
    fn finish(&mut self, window: &AppWindow, result: Result<(), String>) {
        match result {
            Ok(()) => {
                clear_draft(window);
                self.clear_import(window);
                window.set_page(Page::Codes);
                self.show_rows(window);
                self.show_tray();
            }
            Err(problem) => window.set_error(problem.into()),
        }
    }

    /// Every word of the search has to appear in the service or account name.
    fn show_rows(&mut self, window: &AppWindow) {
        let Some(vault) = &self.vault else { return };
        let query = window.get_query().to_lowercase();
        let now = unix_time();
        let rows: Vec<Row> = vault
            .accounts()
            .iter()
            .filter(|a| {
                let text = format!("{} {}", a.issuer, a.name).to_lowercase();
                query.split_whitespace().all(|word| text.contains(word))
            })
            .map(|a| row(a, now.as_secs(), self.copied))
            .collect();
        window.set_account_count(vault.accounts().len() as i32);
        self.rows.set_vec(rows);
    }

    /// Updates rows in place, which keeps the scroll position and lets the
    /// renderer repaint only what changed.
    fn refresh_rows(&self) {
        let Some(vault) = &self.vault else { return };
        let now = unix_time().as_secs();
        for (index, old) in self.rows.iter().enumerate() {
            if let Some(account) = vault.accounts().iter().find(|a| a.id == old.id) {
                self.rows.set_row_data(index, row(account, now, self.copied));
            }
        }
    }

    /// Wakes just after the next full second rather than every 1000 ms, so the
    /// countdown never drifts away from the clock.
    fn schedule_tick(&self) {
        let wait = 1000 - unix_time().subsec_millis() + 5;
        self.tick.start(TimerMode::SingleShot, Duration::from_millis(wait.into()), || {
            with_app(|app, window| {
                app.show_mail(window);
                app.show_tray();
                match window.get_page() {
                    _ if !window.window().is_visible() => {}
                    Page::Codes => app.refresh_rows(),
                    Page::Add => refresh_draft_code(window),
                    _ => {}
                }
                app.schedule_tick();
            })
        });
    }

    /// Someone copied this code, so it goes away soon.
    fn copy(&mut self, window: &AppWindow, id: i32) {
        if self.put_code(window, id)
            && let Some(mail) = self.mail_codes.iter_mut().find(|mail| mail.id == id)
        {
            mail.until = mail.until.min(unix_time().as_secs() + CLIPBOARD_LIFETIME.as_secs());
        }
    }

    /// Copies a code and clears it from the clipboard later. Returns whether it worked.
    fn put_code(&mut self, window: &AppWindow, id: i32) -> bool {
        let account = self.vault.as_ref().and_then(|v| v.accounts().iter().find(|a| a.id == id));
        let mail = self.mail_codes.iter().find(|mail| mail.id == id);
        let Some(code) =
            account.map(|a| a.code(unix_time().as_secs())).or_else(|| mail.map(|mail| mail.found.code.clone()))
        else {
            return false;
        };
        if self.clipboard.is_none() {
            self.clipboard = Clipboard::new().ok();
        }
        let copied = self.clipboard.as_mut().is_some_and(|clipboard| put_on_clipboard(clipboard, &code).is_ok());
        if !copied {
            // A clipboard connection can go stale, so start afresh next time.
            self.clipboard = None;
            window.set_error("The code could not be copied. Try again.".into());
            return false;
        }
        window.set_error("".into());
        self.copied = Some(id);
        self.refresh_rows();
        self.show_mail(window);
        self.copied_timer.start(TimerMode::SingleShot, COPIED_LABEL, || {
            with_app(|app, window| {
                app.copied = None;
                app.refresh_rows();
                app.show_mail(window);
            })
        });
        self.clipboard_code = Zeroizing::new(code);
        self.clipboard_timer
            .start(TimerMode::SingleShot, CLIPBOARD_LIFETIME, || with_app(|app, _| app.clear_clipboard()));
        true
    }

    /// Clears the code that was copied last, unless something else was copied since.
    fn clear_clipboard(&mut self) {
        let code = std::mem::take(&mut self.clipboard_code);
        if !code.is_empty()
            && let Some(clipboard) = &mut self.clipboard
            && clipboard.get_text().is_ok_and(|text| text == *code)
        {
            let _ = clipboard.clear();
        }
    }

    fn show_settings(&self, window: &AppWindow) {
        let settings = self.vault.as_ref().map(|vault| vault.settings()).unwrap_or_default();
        window.set_popup_codes(settings.popup);
        window.set_copy_codes(settings.copy);
        window.set_skip_promotions(!settings.promotions);
    }

    /// Does what the settings say about a code that has just arrived.
    fn announce(&mut self, window: &AppWindow, id: i32) {
        let settings = self.vault.as_ref().map(|vault| vault.settings()).unwrap_or_default();
        let copied = settings.copy && self.put_code(window, id);
        if settings.popup {
            // Without a notification, the code still shows in the window and the tray.
            let _ = self.show_popup(window, id, copied);
        }
    }

    fn show_popup(&mut self, window: &AppWindow, id: i32, copied: bool) -> Result<(), slint::PlatformError> {
        self.hide_popup();
        let Some(mail) = self.mail_codes.iter().find(|mail| mail.id == id) else { return Ok(()) };
        // A new one each time, because Windows only leaves the keyboard alone the first
        // time that a window shows.
        MAKING_POPUP.set(true);
        let popup = CodePopup::new();
        MAKING_POPUP.set(false);
        let popup = popup?;
        popup.set_service(mail.found.service.as_str().into());
        popup.set_code(mail.found.code.as_str().into());
        popup.set_copied(copied);
        popup.on_dismiss(|| with_app(|app, _| app.hide_popup()));
        popup.on_copy(move || {
            with_app(|app, window| {
                app.copy(window, id);
                if let Some(popup) = &app.popup {
                    popup.set_copied(app.copied == Some(id));
                }
                app.popup_timer.start(TimerMode::SingleShot, COPIED_LABEL, || with_app(|app, _| app.hide_popup()));
            })
        });
        if let Some((right, bottom)) = screen_corner(window) {
            let scale = window.window().scale_factor();
            let edge = |edge: i32, size: f32| edge - ((size + 16.0) * scale) as i32;
            popup.window().set_position(slint::PhysicalPosition::new(edge(right, 320.0), edge(bottom, 108.0)));
        }
        popup.show()?;
        self.popup = Some(popup);
        self.popup_timer.start(TimerMode::SingleShot, POPUP, || with_app(|app, _| app.popup_ends()));
        Ok(())
    }

    /// Stays for as long as the mouse is over it.
    fn popup_ends(&mut self) {
        if self.popup.as_ref().is_some_and(|popup| popup.get_hovered()) {
            let wait = Duration::from_secs(2);
            self.popup_timer.start(TimerMode::SingleShot, wait, || with_app(|app, _| app.popup_ends()));
        } else {
            self.hide_popup();
        }
    }

    fn hide_popup(&mut self) {
        self.popup_timer.stop();
        if let Some(popup) = self.popup.take() {
            let _ = popup.hide();
            // This can run inside a click on it, so it is dropped a moment later.
            Timer::single_shot(Duration::ZERO, move || drop(popup));
        }
    }

    fn open_email(&mut self, window: &AppWindow) {
        clear_draft(window);
        window.set_adding_mailbox(self.watches.is_empty());
        window.set_page(Page::Email);
    }

    /// Tries the login before saving it, so that a typing mistake shows right away.
    fn connect_mailbox(&mut self, window: &AppWindow) {
        let mailbox = match read_mailbox(window) {
            Ok(mailbox) => mailbox,
            Err(problem) => return window.set_error(problem.into()),
        };
        window.set_error("".into());
        window.set_busy(true);
        std::thread::spawn(move || {
            let result = email::check(&mailbox);
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|app, window| {
                    window.set_busy(false);
                    // The app may have been locked from the tray in the meantime.
                    let Some(vault) = &mut app.vault else { return };
                    match result.and_then(|()| vault.add_mailbox(mailbox)) {
                        Ok(()) => {
                            app.watch_mailboxes(window);
                            app.open_email(window);
                        }
                        Err(problem) => window.set_error(problem.into()),
                    }
                });
            });
        });
    }

    /// Starts watching what is not watched yet, and stops what is no longer saved.
    fn watch_mailboxes(&mut self, window: &AppWindow) {
        let Some(vault) = &self.vault else { return };
        self.watches.retain(|watch| vault.mailboxes().iter().any(|mailbox| mailbox.id == watch.id));
        for mailbox in vault.mailboxes() {
            let id = mailbox.id;
            if self.watches.iter().any(|watch| watch.id == id) {
                continue;
            }
            let running = email::watch(mailbox.clone(), move |event| {
                let _ =
                    slint::invoke_from_event_loop(move || with_app(|app, window| app.mail_event(window, id, event)));
            });
            self.watches.push(Watch {
                id,
                status: Status::Connecting,
                ready: false,
                checking: false,
                no_code: None,
                running,
            });
        }
        self.show_mail(window);
    }

    fn mail_event(&mut self, window: &AppWindow, id: i32, event: email::Event) {
        // A watch that has just been stopped can still have sent something.
        let Some(watch) = self.watches.iter_mut().find(|watch| watch.id == id) else { return };
        match event {
            email::Event::Checked => {
                watch.checking = false;
                watch.ready = true;
            }
            email::Event::NoCode(arrived, subject) => {
                if watch.no_code.as_ref().is_none_or(|(latest, _)| arrived >= *latest) {
                    watch.no_code = Some((arrived, subject));
                }
            }
            email::Event::Watching => watch.status = Status::Watching,
            email::Event::Waiting(reason) => {
                watch.checking = false;
                watch.status = Status::Waiting(reason);
            }
            email::Event::Refused => {
                watch.checking = false;
                watch.status = Status::Refused;
            }
            email::Event::Code(found) => {
                let settings = self.vault.as_ref().map(|vault| vault.settings()).unwrap_or_default();
                if found.promotion && !settings.promotions {
                    return;
                }
                let shown =
                    self.mail_codes.iter().any(|mail| mail.mailbox == id && mail.found.message == found.message);
                let saved = self.vault.iter().flat_map(|vault| vault.mail_done());
                let done = saved.map(|done| (done.mailbox, done.message)).chain(self.mail_done.iter().copied());
                if shown || done.into_iter().any(|done| done == (id, found.message)) {
                    return;
                }
                let news = watch.ready && found.arrived + NEWS > unix_time().as_secs();
                self.last_mail_id -= 1;
                let until = found.arrived + email::LIFETIME.as_secs();
                self.mail_codes.push(MailCode { id: self.last_mail_id, mailbox: id, found, until });
                self.mail_codes.sort_by_key(|mail| std::cmp::Reverse((mail.found.arrived, -mail.id)));
                if news {
                    self.announce(window, self.last_mail_id);
                }
            }
        }
        self.show_mail(window);
        self.show_tray();
    }

    fn refresh_mail(&mut self, window: &AppWindow) {
        for watch in &mut self.watches {
            watch.checking = watch.running.check();
        }
        // The others were given up, because their login was refused. Try those again.
        self.watches.retain(|watch| watch.checking);
        self.watch_mailboxes(window);
    }

    fn dismiss_mail(&mut self, window: &AppWindow, id: i32) {
        if let Some(mail) = self.mail_codes.iter_mut().find(|mail| mail.id == id) {
            mail.until = 0;
        }
        self.show_mail(window);
        self.show_tray();
    }

    /// Shows the codes from email and the state of each mailbox, and drops old codes.
    fn show_mail(&mut self, window: &AppWindow) {
        let now = unix_time().as_secs();
        let oldest = now.saturating_sub(email::LIFETIME.as_secs());
        let mut done = Vec::new();
        for mail in self.mail_codes.extract_if(.., |mail| mail.until <= now) {
            self.mail_done.push((mail.mailbox, mail.found.message));
            // Older ones are not shown again anyway.
            if mail.found.arrived >= oldest {
                done.push(MailDone { mailbox: mail.mailbox, message: mail.found.message, arrived: mail.found.arrived });
            }
        }
        if !done.is_empty()
            && let Some(vault) = &mut self.vault
        {
            // If this fails, the code is only back after a restart.
            let _ = vault.add_mail_done(done, oldest);
        }
        let rows: Vec<_> = self
            .mail_codes
            .iter()
            .take(MAIL_ROWS)
            .map(|mail| MailRow {
                id: mail.id,
                service: mail.found.service.as_str().into(),
                sender: mail.found.sender.as_str().into(),
                code: mail.found.code.as_str().into(),
                age: match now.saturating_sub(mail.found.arrived) / 60 {
                    0 => "Just now".into(),
                    minutes => slint::format!("{minutes} min ago"),
                },
                copied: self.copied == Some(mail.id),
            })
            .collect();
        if !self.mail_rows.iter().eq(rows.iter().cloned()) {
            self.mail_rows.set_vec(rows);
        }

        let mailboxes = self.vault.as_ref().map(|vault| vault.mailboxes()).unwrap_or_default();
        let mut refused = None;
        let rows: Vec<_> = self
            .watches
            .iter()
            .filter_map(|watch| {
                let mailbox = mailboxes.iter().find(|mailbox| mailbox.id == watch.id)?;
                let (status, problem) = match &watch.status {
                    Status::Connecting => ("Connecting…".into(), false),
                    Status::Watching => ("Watching for new codes".into(), false),
                    Status::Waiting(reason) => (slint::format!("Not connected, trying again soon: {reason}"), true),
                    Status::Refused => {
                        refused = Some(&mailbox.address);
                        ("The app password no longer works. Connect this address again with a new one.".into(), true)
                    }
                };
                Some(MailboxRow { id: watch.id, address: mailbox.address.as_str().into(), status, problem })
            })
            .collect();
        let newest = self.watches.iter().filter_map(|watch| watch.no_code.as_ref()).max_by_key(|(arrived, _)| *arrived);
        let newest = newest.filter(|(arrived, _)| {
            arrived + email::LIFETIME.as_secs() > now
                && self.mail_codes.first().is_none_or(|mail| mail.found.arrived < *arrived)
        });
        window.set_mail_no_code(match newest {
            Some((_, subject)) if subject.is_empty() => "No code found in the newest email".into(),
            Some((_, subject)) => slint::format!("No code found in “{subject}”"),
            None => Default::default(),
        });
        window.set_mail_offline(self.watches.iter().any(|watch| matches!(watch.status, Status::Waiting(_))));
        window.set_mail_checking(
            self.watches.iter().any(|watch| watch.checking || matches!(watch.status, Status::Connecting)),
        );
        window.set_mail_problem(
            refused
                .map(|address| slint::format!("{address} is no longer connected. Press the envelope to fix it."))
                .unwrap_or_default(),
        );
        if !window.get_mailboxes().iter().eq(rows.iter().cloned()) {
            window.set_mailboxes(ModelRc::new(VecModel::from(rows)));
        }
    }

    fn clear_import(&mut self, window: &AppWindow) {
        self.camera = None;
        window.set_camera_picture(Image::default());
        self.import = phone::Import::default();
        window.set_method(Method::Picture);
        window.set_from_files(false);
        self.show_import(window, "".into());
    }

    /// The webcam is only on while its tab is showing.
    fn method_changed(&mut self, window: &AppWindow) {
        window.set_error("".into());
        if window.get_method() == Method::Webcam {
            self.start_camera(window);
        } else {
            self.camera = None;
            window.set_camera_picture(Image::default());
        }
    }

    fn start_camera(&mut self, window: &AppWindow) {
        window.set_error("".into());
        window.set_camera_picture(Image::default());
        self.camera_run += 1;
        let run = self.camera_run;
        // Pictures are skipped while the window still has one to draw.
        let drawing = Arc::new(AtomicBool::new(false));
        let mut last_codes = Vec::new();
        let mut guide = aim::Guide::default();
        let mut last_aim = None;
        show_aim(window, aim::Aim::NOTHING);
        let on_window = move |work: Box<dyn FnOnce(&mut App, &AppWindow) + Send>| {
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|app, window| {
                    if app.camera.is_some() && app.camera_run == run {
                        work(app, window);
                    }
                })
            });
        };
        self.camera = Some(camera::start(self.camera_index, move |event| match event {
            camera::Event::Started(names) => on_window(Box::new(move |app, window| {
                window.set_camera_name(names[app.camera_index % names.len()].as_str().into());
                window.set_camera_count(names.len() as i32);
            })),
            camera::Event::Failed(problem) => on_window(Box::new(move |app, window| {
                app.camera = None;
                window.set_error(problem.into());
            })),
            camera::Event::Picture(picture) => {
                if !drawing.swap(true, Ordering::Relaxed) {
                    let preview = preview(&picture);
                    let drawing = drawing.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        drawing.store(false, Ordering::Relaxed);
                        with_app(|app, window| {
                            if app.camera.is_some() && app.camera_run == run {
                                window.set_camera_picture(Image::from_rgb8(preview));
                            }
                        });
                    });
                }
                let grey = DynamicImage::from(picture).into_luma8();
                let codes = phone::find_codes_once(grey.clone());
                let aim = guide.next(grey, !codes.is_empty(), Instant::now());
                if last_aim.replace(aim) != Some(aim) {
                    on_window(Box::new(move |_, window| show_aim(window, aim)));
                }
                if !codes.is_empty() && codes != last_codes {
                    last_codes = codes.clone();
                    on_window(Box::new(move |app, window| app.add_codes(window, vec![(String::new(), Ok(codes))])));
                }
            }
        }));
    }

    /// Ctrl+V while adding. Returns false to let a text field paste as usual.
    fn paste(&mut self, window: &AppWindow) -> bool {
        if window.get_busy() {
            return true;
        }
        if self.clipboard.is_none() {
            self.clipboard = Clipboard::new().ok();
        }
        let typing = window.get_method() == Method::Key;
        let Some(clipboard) = &mut self.clipboard else { return !typing };

        if let Ok(text) = clipboard.get_text().map(Zeroizing::new)
            && !text.trim().is_empty()
        {
            if typing {
                return false;
            }
            if phone::is_export(&text) {
                self.add_codes(window, vec![(String::new(), Ok(vec![text]))]);
            } else if link::is_link(&text) || otp::decode_secret(&otp::normalise_secret(&text)).is_some() {
                window.set_method(Method::Key);
                self.method_changed(window);
                window.set_draft_secret(text.trim().into());
                secret_edited(window);
            } else {
                window.set_error("What you copied is not a picture, a setup key or an otpauth link.".into());
            }
            return true;
        }

        let files = clipboard.get().file_list().unwrap_or_default();
        let picture = if files.is_empty() { clipboard.get_image().ok() } else { None };
        if files.is_empty() && picture.is_none() {
            if !typing {
                window.set_error("There is nothing to paste yet. Take a screenshot of the QR code first.".into());
            }
            return !typing;
        }
        if typing {
            window.set_method(Method::Picture);
            self.method_changed(window);
        }
        window.set_busy(true);
        if !files.is_empty() {
            read_files(files);
            return true;
        }
        std::thread::spawn(move || {
            let codes = picture
                .and_then(|p| RgbaImage::from_raw(p.width as u32, p.height as u32, p.bytes.into_owned()))
                .ok_or_else(|| "The copied picture could not be read.".to_string())
                .and_then(|picture| phone::read_picture(&DynamicImage::from(picture)));
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|app, window| app.add_codes(window, vec![(String::new(), codes)]))
            });
        });
        true
    }

    /// Takes the QR codes read from each picture, with its file name if it has one.
    fn add_codes(&mut self, window: &AppWindow, pictures: Vec<(String, Codes)>) {
        window.set_busy(false);
        // The app may have been locked, or the screen left, in the meantime.
        if window.get_page() != Page::Add {
            return;
        }
        let mut problems = Vec::new();
        for (file, codes) in pictures {
            let mut report = |problem: String| {
                problems.push(if file.is_empty() { problem } else { format!("{file}: {problem}") });
            };
            match codes {
                Ok(codes) => codes.iter().filter_map(|code| self.import.add(code).err()).for_each(&mut report),
                Err(problem) => report(problem),
            }
            if !file.is_empty() {
                window.set_from_files(true);
            }
        }
        self.show_import(window, problems.join("\n"));
    }

    fn show_import(&self, window: &AppWindow, problems: String) {
        let mut rows = Vec::new();
        let mut new = 0;
        for account in &self.import.accounts {
            let saved = self.vault.as_ref().is_some_and(|vault| vault.has(account));
            new += i32::from(!saved);
            let (title, detail) = match account.issuer.as_str() {
                "" => (&account.name, ""),
                _ => (&account.issuer, account.name.as_str()),
            };
            rows.push(ImportRow {
                title: title.into(),
                detail: detail.into(),
                status: if saved { "Already saved" } else { "New" }.into(),
                new: !saved,
            });
        }
        for (label, reason) in &self.import.skipped {
            rows.push(ImportRow {
                title: label.into(),
                detail: slint::format!("Cannot be imported: {reason}"),
                ..Default::default()
            });
        }
        let missing: Vec<_> =
            self.import.missing().iter().map(|(size, missing)| missing_text(*size, missing)).collect();
        window.set_import_rows(ModelRc::new(VecModel::from(rows)));
        window.set_import_new(new);
        window.set_import_missing(missing.join("\n").into());
        window.set_error(problems.into());
    }

    fn save_import(&mut self, window: &AppWindow) {
        let Some(vault) = &mut self.vault else { return };
        let new = self.import.accounts.iter().filter(|account| !vault.has(account)).cloned().collect();
        let result = vault.add(new);
        if result.is_ok() {
            window.set_query("".into());
        }
        self.finish(window, result);
    }

    fn save_new(&mut self, window: &AppWindow) {
        // The link is a whole export, so show what is in it instead.
        let text = window.get_draft_secret();
        if phone::is_export(&text) {
            window.set_method(Method::Picture);
            return self.add_codes(window, vec![(String::new(), Ok(vec![Zeroizing::new(text.into())]))]);
        }
        let Some(vault) = &mut self.vault else { return };
        let result = read_draft(window).and_then(|new| {
            if new.issuer.is_empty() && new.name.is_empty() {
                return Err("Give the account a service or a name, so you can find it.".into());
            }
            vault.add(vec![new])
        });
        if result.is_ok() {
            // The new account must not be hidden by an old search.
            window.set_query("".into());
        }
        self.finish(window, result);
    }

    fn open_edit(&mut self, window: &AppWindow, id: i32) {
        let Some(account) = self.vault.as_ref().and_then(|v| v.accounts().iter().find(|a| a.id == id)) else { return };
        clear_draft(window);
        window.set_edit_id(id);
        window.set_draft_issuer(account.issuer.as_str().into());
        window.set_draft_name(account.name.as_str().into());
        window.set_page(Page::Edit);
    }

    fn save_edit(&mut self, window: &AppWindow) {
        let Some(vault) = &mut self.vault else { return };
        let (issuer, name) = (window.get_draft_issuer(), window.get_draft_name());
        let (issuer, name) = (issuer.trim(), name.trim());
        let result = if issuer.is_empty() && name.is_empty() {
            Err("Give the account a service or a name, so you can find it.".into())
        } else {
            vault.rename(window.get_edit_id(), issuer, name)
        };
        self.finish(window, result);
    }
}

type Codes = Result<Vec<Zeroizing<String>>, String>;

/// Shows the system's file picker.
fn choose_images() {
    let mut picker = None;
    with_app(|_, window| {
        window.set_busy(true);
        let handle = window.window().window_handle();
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Choose images of QR codes")
            .add_filter("Images", &["png", "jpg", "jpeg", "webp", "bmp", "gif"])
            .set_parent(&handle);
        picker = Some(dialog.pick_files());
    });
    let Some(picker) = picker else { return };
    let waiting = slint::spawn_local(async move {
        let files = picker.await.unwrap_or_default();
        if files.is_empty() {
            return with_app(|_, window| window.set_busy(false));
        }
        read_files(files.iter().map(|file| file.path().to_path_buf()).collect());
    });
    if waiting.is_err() {
        with_app(|_, window| window.set_busy(false));
    }
}

/// Reads images on their own thread, because a large photo can take a second or two.
fn read_files(files: Vec<PathBuf>) {
    std::thread::spawn(move || {
        let name = |path: &PathBuf| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let pictures = files.iter().map(|path| (name(path), phone::read_image(path))).collect();
        let _ = slint::invoke_from_event_loop(move || with_app(|app, window| app.add_codes(window, pictures)));
    });
}

/// A small copy of a webcam picture, flipped so that it moves like a mirror.
fn preview(picture: &RgbImage) -> SharedPixelBuffer<slint::Rgb8Pixel> {
    let width = picture.width().min(640);
    let height = (picture.height() * width / picture.width()).max(1);
    let mut small = imageops::thumbnail(picture, width, height);
    imageops::flip_horizontal_in_place(&mut small);
    SharedPixelBuffer::clone_from_slice(small.as_raw(), width, height)
}

fn show_aim(window: &AppWindow, aim: aim::Aim) {
    window.set_camera_hint(match aim.advice {
        aim::Advice::Search => Hint::Search,
        aim::Advice::Closer => Hint::Closer,
        aim::Advice::Back => Hint::Back,
        aim::Advice::Steadier => Hint::Steadier,
        aim::Advice::Still => Hint::Still,
        aim::Advice::Stuck => Hint::Stuck,
        aim::Advice::Found => Hint::Found,
    });
    window.set_code_size(aim.size);
    window.set_good_from(aim.good.0);
    window.set_good_to(aim.good.1);
}

fn missing_text(size: usize, missing: &[usize]) -> String {
    let numbers: Vec<_> = missing.iter().map(usize::to_string).collect();
    match numbers.as_slice() {
        [only] => format!("This export has {size} QR codes. Number {only} is still missing."),
        [first @ .., last] => {
            format!("This export has {size} QR codes. Numbers {} and {last} are still missing.", first.join(", "))
        }
        [] => String::new(),
    }
}

fn row(account: &vault::Account, now: u64, copied: Option<i32>) -> Row {
    let period = u64::from(account.period);
    let seconds = period - now % period;
    Row {
        id: account.id,
        issuer: account.issuer.as_str().into(),
        name: account.name.as_str().into(),
        code: spaced(&account.code(now)),
        seconds: seconds as i32,
        left: seconds as f32 / period as f32,
        copied: copied == Some(account.id),
    }
}

/// An account and its code as one line of the tray menu.
fn tray_text(account: &vault::Account, now: u64) -> SharedString {
    let name = match (account.issuer.as_str(), account.name.as_str()) {
        ("", name) => name.to_string(),
        (issuer, "") => issuer.to_string(),
        (issuer, name) => format!("{issuer} ({name})"),
    };
    menu_line(&name, &spaced(&account.code(now)))
}

fn menu_line(name: &str, code: &str) -> SharedString {
    // In a menu these characters underline the next letter, unless doubled. After a
    // tab, Windows lines the codes up on the right.
    if cfg!(windows) {
        slint::format!("{}\t{code}", name.replace('\t', " ").replace('&', "&&"))
    } else {
        slint::format!("{}    {code}", name.replace('_', "__"))
    }
}

/// Splits a code in two halves so that it is easier to read out and type.
fn spaced(code: &str) -> SharedString {
    let (left, right) = code.split_at(code.len() / 2);
    slint::format!("{left} {right}")
}

fn clear_draft(window: &AppWindow) {
    for set in [
        AppWindow::set_draft_secret,
        AppWindow::set_draft_issuer,
        AppWindow::set_draft_name,
        AppWindow::set_draft_code,
        AppWindow::set_mail_address,
        AppWindow::set_mail_password,
        AppWindow::set_mail_server,
        AppWindow::set_error,
    ] {
        set(window, "".into());
    }
    window.set_draft_algorithm(0);
    window.set_draft_digits(0);
    window.set_draft_period("30".into());
    window.set_show_options(false);
    window.set_confirm_delete(false);
}

/// Fills the rest of the form from a link. The link itself stays in the field:
/// replacing it would cut off someone who is still typing it.
fn secret_edited(window: &AppWindow) {
    if let Ok(new) = link::parse(&window.get_draft_secret()) {
        window.set_draft_issuer(new.issuer.into());
        window.set_draft_name(new.name.into());
        window.set_draft_algorithm(new.algorithm as i32);
        window.set_draft_digits((new.digits == 8).into());
        window.set_draft_period(slint::format!("{}", new.period));
        window.set_show_options((new.algorithm, new.digits, new.period) != (Algorithm::Sha1, 6, 30));
    }
    draft_changed(window);
}

fn draft_changed(window: &AppWindow) {
    window.set_error("".into());
    refresh_draft_code(window);
}

/// Shows the code the draft would give, to compare with another device.
fn refresh_draft_code(window: &AppWindow) {
    let code = read_draft(window).ok().and_then(|new| {
        let key = otp::decode_secret(&new.secret)?;
        Some(spaced(&otp::totp(&key, new.algorithm, new.digits, new.period, unix_time().as_secs())))
    });
    window.set_draft_code(code.unwrap_or_default());
}

fn read_draft(window: &AppWindow) -> Result<NewAccount, String> {
    let text = window.get_draft_secret();
    // The form has the link's other values, and may have changed them since.
    let secret = if link::is_link(&text) { link::parse(&text)?.secret } else { otp::normalise_secret(&text) };
    if secret.is_empty() {
        return Err("Paste the secret key or otpauth link first.".into());
    }
    let new = NewAccount {
        issuer: window.get_draft_issuer().trim().into(),
        name: window.get_draft_name().trim().into(),
        secret,
        algorithm: match window.get_draft_algorithm() {
            1 => Algorithm::Sha256,
            2 => Algorithm::Sha512,
            _ => Algorithm::Sha1,
        },
        digits: if window.get_draft_digits() == 1 { 8 } else { 6 },
        // Anything that is not a number fails the range check below.
        period: window.get_draft_period().trim().parse().unwrap_or(0),
    };
    new.check()?;
    Ok(new)
}

fn read_mailbox(window: &AppWindow) -> Result<email::Mailbox, String> {
    let address = window.get_mail_address().trim().to_string();
    let password = window.get_mail_password();
    if !address.contains('@') {
        return Err("Type your whole email address, such as name@gmail.com.".into());
    }
    if email::is_microsoft(&address) {
        return Err(
            "Outlook and Hotmail do not work here yet, because Microsoft needs a different kind of sign-in.".into()
        );
    }
    if password.trim().is_empty() {
        return Err("Paste the app password first.".into());
    }
    let server = match window.get_provider() {
        Provider::Gmail => "imap.gmail.com".into(),
        Provider::Yahoo => "imap.mail.yahoo.com".into(),
        Provider::Icloud => "imap.mail.me.com".into(),
        Provider::Other => match window.get_mail_server().trim() {
            "" => email::server_for(&address).ok_or("Type the name of the IMAP server.")?.to_string(),
            server => server.to_lowercase(),
        },
    };
    let (server, port) = match server.split_once(':') {
        Some((server, port)) => {
            (server.to_string(), port.parse().map_err(|_| "The number after the server name is not a port.")?)
        }
        None => (server, 993),
    };
    if server.is_empty() || port == 0 {
        return Err("Type the name of the IMAP server, such as imap.example.com.".into());
    }
    // Google and Yahoo show these passwords in groups, but the spaces are not part of them.
    let password = match window.get_provider() {
        Provider::Other => password.to_string(),
        _ => password.split_whitespace().collect(),
    };
    Ok(email::Mailbox { id: 0, address, server, port, password: Zeroizing::new(password) })
}

/// Asks clipboard managers not to keep the code. On Windows this covers the
/// Win+V history and syncing to other devices.
fn put_on_clipboard(clipboard: &mut Clipboard, code: &str) -> Result<(), arboard::Error> {
    let set = clipboard.set();
    #[cfg(windows)]
    let set = {
        use arboard::SetExtWindows;
        set.exclude_from_cloud().exclude_from_history().exclude_from_monitoring()
    };
    #[cfg(target_os = "linux")]
    let set = arboard::SetExtLinux::exclude_from_history(set);
    set.text(code)
}

fn unix_time() -> Duration {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()
}
