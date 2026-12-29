//! The few IMAP commands (RFC 3501, and RFC 2177 for IDLE) that watching a mailbox
//! takes. The mailbox is opened with EXAMINE and read with PEEK, so nothing in it
//! changes, not even which messages count as read.

use super::Problem;
use mail_parser::DateTime;
use native_tls::{TlsConnector, TlsStream};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

const TIMEOUT: Duration = Duration::from_secs(20);
/// How often waiting looks whether it should end.
const WAKE: Duration = Duration::from_millis(400);
/// The longest that one command may take, however slowly the answer trickles in.
const COMMAND: Duration = Duration::from_secs(120);
/// More than this is not read of a message. Codes stand near the start, and large
/// attachments come last.
const MESSAGE: usize = 256 * 1024;
/// A server that sends more than this in one go is broken.
const LIMIT: usize = 4 * 1024 * 1024;

pub struct Session {
    stream: TlsStream<TcpStream>,
    /// Received, but not used yet.
    buffer: Vec<u8>,
    tag: u32,
    /// When the current command has to be done.
    deadline: Instant,
}

/// One response: its text, and the raw data that came inside it.
#[derive(Default)]
struct Response {
    text: String,
    data: Vec<Vec<u8>>,
}

pub struct Opened {
    /// Changes if the server ever numbers its messages again.
    pub validity: u32,
    pub messages: u32,
    /// The number that the next message will get, if the server says.
    pub next: Option<u32>,
}

#[derive(Debug, PartialEq)]
pub struct Arrival {
    pub uid: u32,
    /// Unix time.
    pub arrived: i64,
}

#[derive(Debug, PartialEq)]
pub enum Idle {
    NewMail,
    Quiet,
    Unsupported,
}

impl Session {
    /// `connected` gets the connection early, so that it can be cut off from outside. If it
    /// returns false, nothing is sent any more.
    pub fn connect(server: &str, port: u16, connected: impl FnOnce(&TcpStream) -> bool) -> Result<Self, Problem> {
        let unreachable = |e: std::io::Error| Problem::Unreachable(e.to_string());
        let mut last = std::io::Error::other("the server name was not found");
        let mut tcp = None;
        for address in (server, port).to_socket_addrs().map_err(unreachable)? {
            match TcpStream::connect_timeout(&address, TIMEOUT) {
                Ok(stream) => {
                    tcp = Some(stream);
                    break;
                }
                Err(e) => last = e,
            }
        }
        let tcp = tcp.ok_or(last).map_err(unreachable)?;
        tcp.set_read_timeout(Some(TIMEOUT)).map_err(unreachable)?;
        tcp.set_write_timeout(Some(TIMEOUT)).map_err(unreachable)?;
        if !connected(&tcp) {
            return Err(Problem::Unreachable("it is no longer needed".into()));
        }
        let secure = |e: String| Problem::Unreachable(format!("no secure connection, {e}"));
        let connector = TlsConnector::new().map_err(|e| secure(e.to_string()))?;
        let stream = connector.connect(server, tcp).map_err(|e| secure(e.to_string()))?;
        let mut session = Self { stream, buffer: Vec::new(), tag: 0, deadline: Instant::now() + COMMAND };
        let greeting = session.response()?.text;
        if !greeting.to_ascii_uppercase().starts_with("* OK") {
            return Err(Problem::Unreachable(greeting));
        }
        Ok(session)
    }

    pub fn login(&mut self, user: &str, password: &str) -> Result<(), Problem> {
        self.send_tagged("LOGIN ")?;
        self.send_string(user)?;
        self.send(b" ")?;
        self.send_string(password)?;
        self.send(b"\r\n")?;
        match self.finish() {
            Err(Problem::Unreachable(answer)) if is_refusal(&answer) => Err(Problem::Refused(answer)),
            result => result.map(|_| ()),
        }
    }

    /// Opens the inbox for reading only.
    pub fn open(&mut self) -> Result<Opened, Problem> {
        self.send_tagged("EXAMINE INBOX\r\n")?;
        let mut opened = Opened { validity: 0, messages: 0, next: None };
        for response in self.finish()? {
            opened.messages = exists(&response.text).unwrap_or(opened.messages);
            opened.validity = number_after(&response.text, "UIDVALIDITY ").unwrap_or(opened.validity);
            opened.next = number_after(&response.text, "UIDNEXT ").or(opened.next);
        }
        Ok(opened)
    }

    /// The state of the inbox as of now. Gmail can answer from memory unless it gets a NOOP.
    pub fn open_again(&mut self) -> Result<Opened, Problem> {
        self.send_tagged("NOOP\r\n")?;
        self.finish()?;
        self.open()
    }

    /// The newest messages by position, where `messages` is how many there are.
    pub fn newest(&mut self, messages: u32, count: u32) -> Result<Vec<Arrival>, Problem> {
        if messages == 0 {
            return Ok(Vec::new());
        }
        let first = messages.saturating_sub(count - 1).max(1);
        self.arrivals(&format!("FETCH {first}:* (UID INTERNALDATE)\r\n"))
    }

    pub fn after(&mut self, uid: u32) -> Result<Vec<Arrival>, Problem> {
        let mut arrivals = self.arrivals(&format!("UID FETCH {}:* (UID INTERNALDATE)\r\n", uid.saturating_add(1)))?;
        // The range always includes the last message, even when it is an older one.
        arrivals.retain(|arrival| arrival.uid > uid);
        Ok(arrivals)
    }

    fn arrivals(&mut self, command: &str) -> Result<Vec<Arrival>, Problem> {
        self.send_tagged(command)?;
        Ok(self.finish()?.iter().filter_map(|response| arrival(&response.text)).collect())
    }

    /// Whether this server can search the way that Gmail does.
    pub fn is_gmail(&mut self) -> Result<bool, Problem> {
        self.send_tagged("CAPABILITY\r\n")?;
        Ok(self.finish()?.iter().any(|response| response.text.contains("X-GM-EXT-1")))
    }

    /// Whether Gmail put this recent message under Promotions. If the search does not
    /// work, the answer is no, so that no code gets lost.
    pub fn is_promotion(&mut self, uid: u32) -> Result<bool, Problem> {
        self.send_tagged("UID SEARCH X-GM-RAW \"category:promotions newer_than:1d\"\r\n")?;
        let tag = format!("a{} ", self.tag);
        let mut found = false;
        loop {
            let text = self.response()?.text;
            if text.starts_with(&tag) {
                return Ok(found);
            }
            if let Some(uids) = text.strip_prefix("* SEARCH") {
                found |= uids.split_whitespace().any(|found| found.parse() == Ok(uid));
            }
        }
    }

    /// The start of one message, or `None` if it is gone.
    pub fn message(&mut self, uid: u32) -> Result<Option<Vec<u8>>, Problem> {
        self.send_tagged(&format!("UID FETCH {uid} (UID BODY.PEEK[]<0.{MESSAGE}>)\r\n"))?;
        let responses = self.finish()?;
        Ok(responses.into_iter().filter(|r| r.text.contains("FETCH")).find_map(|r| r.data.into_iter().next()))
    }

    /// Waits until something arrives, for at most `time`, or until `wake` says so.
    pub fn idle(&mut self, time: Duration, mut wake: impl FnMut() -> bool) -> Result<Idle, Problem> {
        let tag = self.send_tagged("IDLE\r\n")?;
        let mut new = false;
        loop {
            let text = self.response()?.text;
            if text.starts_with('+') {
                break;
            } else if text.starts_with(&tag) {
                return Ok(Idle::Unsupported);
            }
            new |= exists(&text).is_some();
        }
        let end = Instant::now() + time;
        while !new && !wake() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            if let Some(response) = self.response_within(left.min(WAKE))? {
                new = exists(&response.text).is_some();
            }
        }
        self.send(b"DONE\r\n")?;
        new |= self.finish()?.iter().any(|response| exists(&response.text).is_some());
        Ok(if new { Idle::NewMail } else { Idle::Quiet })
    }

    pub fn logout(mut self) {
        if self.send_tagged("LOGOUT\r\n").is_ok() {
            let _ = self.finish();
        }
    }

    fn send(&mut self, bytes: &[u8]) -> Result<(), Problem> {
        self.stream.write_all(bytes).and_then(|()| self.stream.flush()).map_err(|e| Problem::Unreachable(e.to_string()))
    }

    fn send_tagged(&mut self, command: &str) -> Result<String, Problem> {
        self.tag += 1;
        self.deadline = Instant::now() + COMMAND;
        self.send(format!("a{} {command}", self.tag).as_bytes())?;
        Ok(format!("a{} ", self.tag))
    }

    /// Quoted if possible. Anything else has to be announced by its length first.
    fn send_string(&mut self, text: &str) -> Result<(), Problem> {
        if text.bytes().all(|byte| (b' '..=b'~').contains(&byte)) {
            return self.send(quoted(text).as_bytes());
        }
        self.send(format!("{{{}}}\r\n", text.len()).as_bytes())?;
        let answer = self.response()?.text;
        if !answer.starts_with('+') {
            return Err(Problem::Unreachable(answer));
        }
        self.send(text.as_bytes())
    }

    /// Everything up to the end of the last command, which has to have worked.
    fn finish(&mut self) -> Result<Vec<Response>, Problem> {
        let tag = format!("a{} ", self.tag);
        let mut responses = Vec::new();
        let mut size = 0;
        loop {
            let response = self.response()?;
            if let Some(result) = response.text.strip_prefix(&tag) {
                let ok = result.get(..2).is_some_and(|start| start.eq_ignore_ascii_case("OK"));
                return if ok { Ok(responses) } else { Err(Problem::Unreachable(result.into())) };
            }
            size += response.text.len() + response.data.iter().map(Vec::len).sum::<usize>();
            if size > LIMIT {
                return Err(too_much());
            }
            responses.push(response);
        }
    }

    fn response(&mut self) -> Result<Response, Problem> {
        self.response_within(TIMEOUT)?.ok_or_else(silent)
    }

    /// `None` if nothing starts to arrive in time.
    fn response_within(&mut self, time: Duration) -> Result<Option<Response>, Problem> {
        let mut response = Response::default();
        let Some(mut line) = self.line(time)? else { return Ok(None) };
        // A line that ends in {5} is followed by 5 bytes of data and then goes on.
        let mut total = 0;
        loop {
            let size = if is_status(&line) && response.data.is_empty() { None } else { announced(&line) };
            response.text.push_str(&line);
            let Some(size) = size else { return Ok(Some(response)) };
            // Also counts the line, so that many empty pieces have an end too.
            total = usize::saturating_add(total, size).saturating_add(line.len());
            if total > LIMIT {
                return Err(too_much());
            }
            while self.buffer.len() < size {
                self.receive_or_fail()?;
            }
            response.data.push(self.buffer.drain(..size).collect());
            line = self.line(TIMEOUT)?.ok_or_else(silent)?;
        }
    }

    fn line(&mut self, time: Duration) -> Result<Option<String>, Problem> {
        let end = Instant::now() + time;
        loop {
            if let Some(at) = self.buffer.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = self.buffer.drain(..=at).collect();
                return Ok(Some(String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n']).to_string()));
            }
            if self.buffer.len() > LIMIT {
                return Err(too_much());
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() || !self.receive(left)? {
                return Ok(None);
            }
        }
    }

    fn receive_or_fail(&mut self) -> Result<(), Problem> {
        match self.receive(TIMEOUT)? {
            true => Ok(()),
            false => Err(silent()),
        }
    }

    /// Returns false if nothing came in time.
    fn receive(&mut self, time: Duration) -> Result<bool, Problem> {
        if Instant::now() > self.deadline {
            return Err(Problem::Unreachable("the server took far too long".into()));
        }
        let lost = |e: std::io::Error| Problem::Unreachable(e.to_string());
        let waits = |e: &std::io::Error| matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut);
        let end = Instant::now() + time;
        let mut bytes = [0; 16 * 1024];
        loop {
            // Windows can lose data when a read times out. So this reads only what is there,
            // and waits with a peek, which takes nothing.
            self.stream.get_ref().set_nonblocking(true).map_err(lost)?;
            let read = self.stream.read(&mut bytes);
            self.stream.get_ref().set_nonblocking(false).map_err(lost)?;
            match read {
                Ok(0) => return Err(Problem::Unreachable("the server closed the connection".into())),
                Ok(count) => {
                    self.buffer.extend_from_slice(&bytes[..count]);
                    return Ok(true);
                }
                Err(e) if waits(&e) => {}
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(lost(e)),
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(false);
            }
            self.stream.get_ref().set_read_timeout(Some(left.max(Duration::from_millis(1)))).map_err(lost)?;
            match self.stream.get_ref().peek(&mut [0]) {
                Err(e) if waits(&e) => return Ok(false),
                Err(e) if e.kind() != ErrorKind::Interrupted => return Err(lost(e)),
                _ => {}
            }
        }
    }
}

fn silent() -> Problem {
    Problem::Unreachable("the server stopped answering".into())
}

/// Quoted in one go, so that no copy of a password stays behind in memory.
fn quoted(text: &str) -> Zeroizing<String> {
    let mut quoted = Zeroizing::new(String::with_capacity(text.len() * 2 + 2));
    quoted.push('"');
    for c in text.chars() {
        if matches!(c, '"' | '\\') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted.push('"');
    quoted
}

/// The 5 in a line that ends in {5}.
fn announced(line: &str) -> Option<usize> {
    line.strip_suffix('}')?.rsplit_once('{')?.1.parse().ok()
}

/// Whether this is a message for people, as in `* OK Hello {5}`, where that means nothing.
fn is_status(line: &str) -> bool {
    let mut words = line.split(' ');
    words.next() == Some("+")
        || words.next().is_some_and(|word| {
            ["OK", "NO", "BAD", "BYE", "PREAUTH"].iter().any(|status| word.eq_ignore_ascii_case(status))
        })
}

fn too_much() -> Problem {
    Problem::Unreachable("the server sent far too much".into())
}

/// Tells a wrong password from a server that has a bad moment.
fn is_refusal(answer: &str) -> bool {
    let upper = answer.to_ascii_uppercase();
    let passing = [
        "[UNAVAILABLE]",
        "[INUSE]",
        "[LIMIT]",
        "[OVERQUOTA]",
        "[THROTTLED]",
        "EXCEEDED",
        "TOO MANY",
        "TEMPORAR",
        "TRY AGAIN",
        "SYSTEM ERROR",
    ];
    (upper.starts_with("NO") || upper.starts_with("BAD")) && !passing.iter().any(|reason| upper.contains(reason))
}

/// The number in `* 23 EXISTS`.
fn exists(text: &str) -> Option<u32> {
    let mut words = text.strip_prefix("* ")?.split_whitespace();
    let count = words.next()?.parse().ok()?;
    words.next()?.eq_ignore_ascii_case("EXISTS").then_some(count)
}

fn number_after(text: &str, name: &str) -> Option<u32> {
    let rest = &text[text.find(name)? + name.len()..];
    rest[..rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len())].parse().ok()
}

fn arrival(text: &str) -> Option<Arrival> {
    let date = text.split_once("INTERNALDATE \"")?.1.split_once('"')?.0;
    Some(Arrival { uid: number_after(text, "UID ")?, arrived: unix(date)? })
}

/// Reads `28-Dec-2026 18:12:51 -0500`. The day can start with a space.
fn unix(date: &str) -> Option<i64> {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let mut parts = date.split_whitespace();
    let (day, time, zone) = (parts.next()?, parts.next()?, parts.next()?);
    let mut day = day.split('-');
    let mut time = time.split(':').map(|part| part.parse().ok());
    let (day, month, year) = (day.next()?.parse().ok()?, day.next()?, day.next()?.parse().ok()?);
    Some(
        DateTime {
            year,
            month: MONTHS.iter().position(|name| name.eq_ignore_ascii_case(month))? as u8 + 1,
            day,
            hour: time.next()??,
            minute: time.next()??,
            second: time.next()??,
            tz_before_gmt: zone.starts_with('-'),
            tz_hour: zone.get(1..3)?.parse().ok()?,
            tz_minute: zone.get(3..5)?.parse().ok()?,
        }
        .to_timestamp(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_answers() {
        assert_eq!(unix("28-Dec-2026 18:12:51 -0500"), Some(1798499571));
        assert_eq!(unix(" 1-Jan-1970 01:00:00 +0100"), Some(0));
        assert_eq!(unix("yesterday"), None);
        let text = "* 12 FETCH (INTERNALDATE \"01-Jan-1970 00:00:09 +0000\" UID 345)";
        assert_eq!(arrival(text), Some(Arrival { uid: 345, arrived: 9 }));
        assert_eq!(exists("* 23 EXISTS"), Some(23));
        assert_eq!(exists("* 23 EXPUNGE"), None);
        assert_eq!(number_after("* OK [UIDVALIDITY 77] UIDs valid", "UIDVALIDITY "), Some(77));
    }

    #[test]
    fn data_in_answers() {
        assert_eq!(announced("* 1 FETCH (UID 1 BODY[]<0> {345}"), Some(345));
        assert_eq!(announced("* 1 FETCH (UID 1 BODY[] {-5}"), None);
        assert!(is_status("* OK [ALERT] Read this {99}") && is_status("a12 no {5}") && is_status("+ go on {5}"));
        assert!(!is_status("* 1 FETCH (BODY[] {5}"));
        assert_eq!(quoted(r#"a"b\c"#).as_str(), r#""a\"b\\c""#);
    }

    #[test]
    fn wrong_password_or_bad_moment() {
        assert!(is_refusal("NO [AUTHENTICATIONFAILED] Invalid credentials (Failure)"));
        assert!(!is_refusal("NO [ALERT] Too many simultaneous connections. (Failure)"));
        assert!(!is_refusal("NO [UNAVAILABLE] Temporary authentication failure."));
    }
}
