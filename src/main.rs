#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod camera;
mod otp;
mod sources;
mod vault;

use arboard::Clipboard;
use image::{DynamicImage, RgbImage, RgbaImage, imageops};
use otp::Algorithm;
use slint::{ComponentHandle, Image, Model, ModelRc, SharedPixelBuffer, SharedString, Timer, TimerMode, VecModel};
use sources::{NewAccount, link, phone};
use std::cell::RefCell;
use std::fs::{self, File};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use vault::{OpenError, Vault};
use zeroize::Zeroizing;

slint::include_modules!();

const MIN_PASSWORD: usize = 4;
const COPIED_LABEL: Duration = Duration::from_millis(1500);
const CLIPBOARD_LIFETIME: Duration = Duration::from_secs(30);

struct App {
    window: slint::Weak<AppWindow>,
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
    clipboard_timer: Timer,
}

thread_local! {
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
    let window = AppWindow::new()?;
    // Held until the end: two running copies would overwrite each other's saves.
    let _lock = match prepare_folder() {
        Ok((folder, lock)) => {
            let path = folder.join("vault.otp");
            window.set_page(if path.exists() { Page::Unlock } else { Page::Create });
            start(&window, path);
            Some(lock)
        }
        Err(reason) => {
            window.set_blocked_reason(reason.into());
            window.set_page(Page::Blocked);
            None
        }
    };
    window.run()
}

fn prepare_folder() -> Result<(PathBuf, File), String> {
    let folder = match std::env::var_os("OTP_MANAGER_DIR") {
        Some(folder) => PathBuf::from(folder),
        None => directories::ProjectDirs::from("", "", "otp-manager")
            .ok_or("Your user folder could not be found.")?
            .data_dir()
            .to_path_buf(),
    };
    let failed = |e: std::io::Error| format!("The folder {} cannot be used: {e}", folder.display());
    fs::create_dir_all(&folder).map_err(failed)?;
    let lock = File::options().write(true).create(true).truncate(false).open(folder.join("lock")).map_err(failed)?;
    match lock.try_lock() {
        Ok(()) => Ok((folder, lock)),
        Err(fs::TryLockError::WouldBlock) => Err("OTP Manager is already open.".into()),
        Err(fs::TryLockError::Error(e)) => Err(failed(e)),
    }
}

fn start(window: &AppWindow, path: PathBuf) {
    let rows = Rc::new(VecModel::default());
    window.set_rows(ModelRc::from(rows.clone()));
    let app = App {
        window: window.as_weak(),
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
        clipboard_timer: Timer::default(),
    };
    APP.set(Some(app));

    window.on_submit_password(|first, second| with_app(|app, window| app.submit_password(window, &first, &second)));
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
    window.on_back(|| with_app(|app, window| app.finish(window, Ok(()))));
}

impl App {
    /// The password hash takes a noticeable moment by design, so it runs on its
    /// own thread and the window stays responsive.
    fn submit_password(&mut self, window: &AppWindow, first: &str, second: &str) {
        let creating = window.get_page() == Page::Create;
        let problem = match () {
            _ if creating && first.chars().count() < MIN_PASSWORD => {
                Some(format!("Use at least {MIN_PASSWORD} characters."))
            }
            _ if creating && first != second => Some("The two passwords are not the same.".into()),
            _ if first.is_empty() => Some("Type your master password.".into()),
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
        self.copied = None;
        self.clear_import(window);
        self.tick.stop();
        self.rows.set_vec(vec![]);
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
                match window.get_page() {
                    Page::Codes => app.refresh_rows(),
                    Page::Add => refresh_draft_code(window),
                    _ => {}
                }
                app.schedule_tick();
            })
        });
    }

    fn copy(&mut self, window: &AppWindow, id: i32) {
        let Some(account) = self.vault.as_ref().and_then(|v| v.accounts().iter().find(|a| a.id == id)) else { return };
        let code = account.code(unix_time().as_secs());
        if self.clipboard.is_none() {
            self.clipboard = Clipboard::new().ok();
        }
        let copied = self.clipboard.as_mut().is_some_and(|clipboard| put_on_clipboard(clipboard, &code).is_ok());
        if !copied {
            // A clipboard connection can go stale, so start afresh next time.
            self.clipboard = None;
            return window.set_error("The code could not be copied. Try again.".into());
        }
        window.set_error("".into());
        self.copied = Some(id);
        self.refresh_rows();
        self.copied_timer.start(TimerMode::SingleShot, COPIED_LABEL, || {
            with_app(|app, _| {
                app.copied = None;
                app.refresh_rows();
            })
        });
        self.clipboard_timer.start(TimerMode::SingleShot, CLIPBOARD_LIFETIME, move || {
            with_app(|app, _| {
                if let Some(clipboard) = &mut app.clipboard
                    && clipboard.get_text().is_ok_and(|text| text == code)
                {
                    let _ = clipboard.clear();
                }
            })
        });
    }

    fn clear_import(&mut self, window: &AppWindow) {
        self.camera = None;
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
                let codes = phone::find_codes_once(DynamicImage::from(picture).into_luma8());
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
