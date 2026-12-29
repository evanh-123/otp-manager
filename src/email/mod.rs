//! Watches mailboxes for one time codes. `imap.rs` talks to the server and `code.rs`
//! finds the code in a message. Each mailbox has its own thread and connection, and
//! only while the vault is unlocked.

mod code;
mod imap;
mod model;

use crate::sources::visible;
use imap::{Idle, Session};
use mail_parser::{MessageParser, decoders::html::html_to_text};
use serde::{Deserialize, Serialize};
use std::net::{Shutdown, TcpStream};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

/// How long a code is shown. Few services accept one for longer.
pub const LIFETIME: Duration = Duration::from_secs(15 * 60);
/// How often to look for new email. Servers that support it also tell right away, but
/// Gmail can be half a minute late with that.
const CHECK: Duration = Duration::from_secs(5);
const RETRY: [u64; 5] = [3, 10, 30, 60, 180];

/// A saved mailbox.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Mailbox {
    pub id: i32,
    pub address: String,
    pub server: String,
    pub port: u16,
    pub password: Zeroizing<String>,
}

#[derive(Debug, PartialEq)]
pub enum Problem {
    /// The server does not accept the login. Trying again would not help.
    Refused(String),
    /// Anything that may pass by itself.
    Unreachable(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Code {
    /// Tells messages apart, also after connecting again.
    pub message: (u32, u32),
    pub code: String,
    pub service: String,
    pub sender: String,
    /// Unix time.
    pub arrived: u64,
    /// Whether Gmail put it under Promotions.
    pub promotion: bool,
}

pub enum Event {
    Watching,
    Code(Code),
    /// A new email without a code that could be found: when it arrived, and its subject.
    NoCode(u64, String),
    /// Lost for now, and being tried again.
    Waiting(String),
    /// Given up.
    Refused,
    /// Went through the email there is.
    Checked,
}

#[derive(Clone, Copy, PartialEq)]
enum Signal {
    None,
    Check,
    Stop,
}

/// Watches for as long as it exists.
pub struct Running {
    connection: Arc<Mutex<Option<TcpStream>>>,
    /// Sending asks for a check right now. Closing this ends every wait of the thread.
    signals: Sender<()>,
}

impl Running {
    /// Looks for new email right now. Returns false if the watching was given up.
    pub fn check(&self) -> bool {
        self.signals.send(()).is_ok()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // Ends a read that is under way. The thread then sees that it should stop.
        if let Ok(connection) = self.connection.lock()
            && let Some(connection) = &*connection
        {
            let _ = connection.shutdown(Shutdown::Both);
        }
    }
}

pub fn watch(mailbox: Mailbox, mut handle: impl FnMut(Event) + Send + 'static) -> Running {
    let connection = Arc::new(Mutex::new(None));
    let (sender, signals) = channel();
    let watcher = Watcher { mailbox, connection: connection.clone(), signals };
    std::thread::spawn(move || {
        let mut failures = 0;
        loop {
            let result = watcher.run(&mut handle, &mut failures);
            if watcher.signal(Duration::ZERO) == Signal::Stop {
                return;
            }
            let Err(problem) = result else { continue };
            match problem {
                Problem::Refused(_) => return handle(Event::Refused),
                Problem::Unreachable(reason) => handle(Event::Waiting(said_by_server(&reason))),
            }
            let seconds = RETRY[usize::min(failures, RETRY.len() - 1)];
            failures += 1;
            if watcher.signal(Duration::from_secs(seconds)) == Signal::Stop {
                return;
            }
        }
    });
    Running { connection, signals: sender }
}

/// Signs in once, to check what someone typed. Takes up to a minute if nothing answers.
pub fn check(mailbox: &Mailbox) -> Result<(), String> {
    let result = sign_in(mailbox, |_| true).and_then(|mut session| {
        session.open()?;
        session.logout();
        Ok(())
    });
    result.map_err(|problem| match problem {
        Problem::Refused(answer) => refused_text(mailbox, &answer),
        Problem::Unreachable(reason) => format!("{} could not be reached: {}", mailbox.server, said_by_server(&reason)),
    })
}

fn refused_text(mailbox: &Mailbox, answer: &str) -> String {
    match mailbox.server.as_str() {
        "imap.gmail.com" => {
            "Google did not accept that. Check the address, and use the 16 letter app password rather than \
             your normal Google password. Work and school accounts may not allow this at all."
                .into()
        }
        "imap.mail.yahoo.com" => {
            "Yahoo did not accept that. Check the address, and use the app password rather than your \
             normal Yahoo password."
                .into()
        }
        "imap.mail.me.com" => {
            "Apple did not accept that. Check the address, and use the app-specific password rather than \
             your normal Apple password."
                .into()
        }
        server => {
            // Leaves out the parts that are for programs, as in "NO [AUTHENTICATIONFAILED] Wrong password".
            let said = answer.split_once("] ").map_or(answer, |(_, said)| said).trim_start_matches("NO ");
            format!("{server} did not accept that address and password. It said: {}", said_by_server(said))
        }
    }
}

/// The server for an address, if its provider is known.
pub fn server_for(address: &str) -> Option<&'static str> {
    match address.rsplit_once('@')?.1.to_lowercase().as_str() {
        "gmail.com" | "googlemail.com" => Some("imap.gmail.com"),
        "icloud.com" | "me.com" | "mac.com" => Some("imap.mail.me.com"),
        domain if domain.starts_with("yahoo.") || domain == "ymail.com" || domain == "rocketmail.com" => {
            Some("imap.mail.yahoo.com")
        }
        _ => None,
    }
}

/// Microsoft stopped accepting passwords from other apps in 2024.
pub fn is_microsoft(address: &str) -> bool {
    let domain = address.rsplit_once('@').map_or("", |(_, domain)| domain).to_lowercase();
    ["outlook.", "hotmail.", "live.", "msn."].iter().any(|start| domain.starts_with(start))
}

fn sign_in(mailbox: &Mailbox, connected: impl Fn(&TcpStream) -> bool) -> Result<Session, Problem> {
    // Apple wants the name without its domain, and for some accounts the whole address.
    let short = mailbox.address.split('@').next().filter(|_| mailbox.server == "imap.mail.me.com");
    let mut result = Err(Problem::Unreachable(String::new()));
    for user in short.into_iter().chain([mailbox.address.as_str()]) {
        let mut session = Session::connect(&mailbox.server, mailbox.port, &connected)?;
        result = session.login(user, &mailbox.password).map(|()| session);
        if !matches!(result, Err(Problem::Refused(_))) {
            break;
        }
    }
    result
}

struct Watcher {
    mailbox: Mailbox,
    connection: Arc<Mutex<Option<TcpStream>>>,
    signals: Receiver<()>,
}

impl Watcher {
    /// Waits for a signal for at most `time`.
    fn signal(&self, time: Duration) -> Signal {
        match self.signals.recv_timeout(time) {
            Ok(()) => Signal::Check,
            Err(RecvTimeoutError::Timeout) => Signal::None,
            Err(RecvTimeoutError::Disconnected) => Signal::Stop,
        }
    }

    /// Watches until something goes wrong, or until there is a signal. A check that someone
    /// asks for starts over with a new connection, so that nothing old can be in the way.
    fn run(&self, handle: &mut impl FnMut(Event), failures: &mut usize) -> Result<(), Problem> {
        let mut session = sign_in(&self.mailbox, |connection| {
            if let Ok(mut slot) = self.connection.lock() {
                *slot = connection.try_clone().ok();
            }
            // Locked while connecting, so the password should not be sent any more.
            self.signal(Duration::ZERO) != Signal::Stop
        })?;
        let gmail = session.is_gmail()?;
        let opened = session.open()?;
        let recent = session.newest(opened.messages, 20)?;
        let mut last = recent.iter().map(|arrival| arrival.uid).max().unwrap_or(0);
        *failures = 0;
        handle(Event::Watching);
        let mut new = recent;
        let mut can_idle = true;
        loop {
            for arrival in new.iter().filter(|arrival| is_recent(arrival.arrived)) {
                if let Some(message) = session.message(arrival.uid)? {
                    handle(match read(&message, (opened.validity, arrival.uid), arrival.arrived) {
                        Some(code) => {
                            let promotion = gmail && session.is_promotion(arrival.uid)?;
                            Event::Code(Code { promotion, ..code })
                        }
                        None => Event::NoCode((arrival.arrived.max(0) as u64).min(now()), subject(&message)),
                    });
                }
            }
            handle(Event::Checked);
            loop {
                let mut signal = self.signal(if can_idle { Duration::ZERO } else { CHECK });
                let mut idle = Idle::Quiet;
                if can_idle && signal == Signal::None {
                    idle = session.idle(CHECK, || {
                        signal = self.signal(Duration::ZERO);
                        signal != Signal::None
                    })?;
                    can_idle = idle != Idle::Unsupported;
                }
                if signal != Signal::None {
                    session.logout();
                    return Ok(());
                }
                if idle == Idle::NewMail {
                    break;
                }
                let now = session.open_again()?;
                if now.validity != opened.validity {
                    return Err(Problem::Unreachable("the server renumbered the inbox".into()));
                }
                if now.next.is_none_or(|next| next > last.saturating_add(1)) {
                    break;
                }
            }
            new = session.after(last)?;
            last = new.iter().map(|arrival| arrival.uid).max().unwrap_or(last);
        }
    }
}

fn is_recent(arrived: i64) -> bool {
    arrived > now().saturating_sub(LIFETIME.as_secs()) as i64
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// One line, whatever the sender put in there.
fn line(text: &str) -> String {
    visible(text).split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect()
}

/// A server can say anything, of any length.
fn said_by_server(text: &str) -> String {
    visible(text).split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect()
}

fn subject(message: &[u8]) -> String {
    let message = MessageParser::default().parse(message);
    message.and_then(|message| message.subject().map(line)).unwrap_or_default()
}

fn read(message: &[u8], id: (u32, u32), arrived: i64) -> Option<Code> {
    let message = MessageParser::default().parse(message)?;
    let subject = message.subject().unwrap_or_default();
    let text = message.body_text(0).unwrap_or_default();
    // The plain text may only say that the email needs HTML.
    let code = code::find(subject, &text).or_else(|| code::find(subject, &html_to_text(&message.body_html(0)?)))?;
    let from = message.from().and_then(|from| from.first());
    let sender = from.and_then(|from| from.address()).unwrap_or_default().to_string();
    let domain = sender.rsplit('@').next().unwrap_or_default();
    let service = from.and_then(|from| from.name()).map(str::trim).filter(|name| !name.is_empty()).unwrap_or(domain);
    let service = if service.is_empty() { "Unknown sender" } else { service };
    Some(Code {
        message: id,
        code,
        service: line(service),
        sender: line(&sender),
        // A date in the future would keep the code on screen until then.
        arrived: (arrived.max(0) as u64).min(now()),
        promotion: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Anyone can send an email, so none may crash the app.
    #[test]
    fn long_empty_start_is_no_crash() {
        for (kind, gap) in
            [("plain", " "), ("plain", "\r\n"), ("plain", "\u{a0}"), ("html", "<br>"), ("html", "&nbsp;")]
        {
            let mail = format!(
                "From: a@b.example\r\nContent-Type: text/{kind}; charset=utf-8\r\n\r\n{}\r\nYour code is 482913\r\n",
                gap.repeat(3500)
            );
            assert_eq!(read(mail.as_bytes(), (1, 1), 0).unwrap().code, "482913", "{kind} {gap:?}");
        }
    }

    #[test]
    fn reads_whole_messages() {
        let message = concat!(
            "From: =?UTF-8?Q?Caf=C3=A9_Example?= <no-reply@example.com>\r\nSubject: Sign in\r\nMIME-Version: 1.0\r\n",
            "Content-Type: multipart/alternative; boundary=b\r\n\r\n",
            "--b\r\nContent-Type: text/plain\r\n\r\nPlease view this email in a browser.\r\n",
            "--b\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n",
            "<html><head><style>.a{color:#123456}</style></head><body><p>Your verification code</p>",
            "<table><tr><td>7</td><td>2</td><td>0</td><td>=\r\n4</td><td>1</td><td>9</td></tr></table></body></html>\r\n--b--\r\n",
        );
        let code = read(message.as_bytes(), (1, 2), 5).unwrap();
        assert_eq!(
            (code.code.as_str(), code.service.as_str(), code.sender.as_str()),
            ("720419", "Café Example", "no-reply@example.com")
        );
        // Cut off in the middle, as long messages are.
        assert!(read(&message.as_bytes()[..message.len() - 60], (1, 2), 5).is_some());
    }

    #[test]
    fn knows_providers() {
        assert_eq!(server_for("Sam@Gmail.com"), Some("imap.gmail.com"));
        assert_eq!(server_for("sam@yahoo.co.uk"), Some("imap.mail.yahoo.com"));
        assert_eq!(server_for("sam@example.com"), None);
        assert!(is_microsoft("sam@hotmail.co.uk") && !is_microsoft("sam@gmail.com"));
    }
}
