//! Finds the one time code in an email. Every service writes these differently, so
//! nothing here knows any service. Everything that could be a code gets points for
//! what stands around it. The small neural network in `model.rs` sees those points and
//! the words, and decides.

use super::model::{self, Features, Place};
use regex::Regex;
use std::sync::LazyLock;

/// The score from which a number counts as a code. A false alarm can replace what someone
/// copied, so this asks for more than just "likely".
const SURE: f32 = 2.0;
/// Added for wording as plain as "your code is 49205", which should work in any email.
const CLEAR: f32 = 4.0;
/// A number this far down an email is hardly the code.
const MOST: usize = 300;
/// Fewer points than this, and there is no code in the email.
const ENOUGH: i32 = 5;

/// Words that say a message is about signing in or proving who you are.
static STRONG: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"verif|authenti|\botp\b|\b2fa\b|\bmfa\b|one[- ]?time|single[- ]use|pass ?code|two[- ](factor|step)|2[- ]step",
        r"|(security|log[- ]?in|sign[- ]?in|sign[- ]?up|access|confirmation|activation|temporary|magic|device) (code|pin|password)",
        r"|(code|pin) (to|for) (log|sign|verify|confirm|access|continue|complete)|confirm (your|it'?s|that)|activate|reset (your|the) password|finish (signing|setting up)|(log|sign)(ging|ing)? ?in",
        // Spanish, Portuguese, French, Italian, German, Dutch, Polish, Turkish, Russian.
        r"|c[oó]digo|vérifi|connexion|codice|bestätigung|sicherheitscode|anmelde|zugangscode|einmal|verificatie|inlog",
        r"|weryfikac|logowani|doğrulama|giriş kodu|подтвержд|код",
        // Chinese, Japanese, Korean.
        r"|验证码|驗證碼|校验码|動態密碼|确认码|認証|確認コード|認證|인증",
    ))
});
/// The word right before a code, as in "Your code is: 123456".
static LEADS: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"(code|pin|otp|passcode|password|c[oó]digo|codice|kod|kodu|код|码|碼|コード|코드|번호)",
        r"(\s+(below|here|you (asked|requested)( for)?|to\s[\w ]{1,30}|for\s[\w .]{1,30}))?\s*(is|es|é|est|ist|lautet|to|jest|è|是|は|为|為)?\s*[:：\-–—]?\s*[\x22'“»*\[(]*\s*$",
    ))
});
/// What comes right after one, as in "123456 is your code" and "123456 to sign in".
static FOLLOWS: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"^[\x22'”*\])]*\s*((is|es|est|ist|è|é|as)\s+(your|the|tu|su|votre|ihr|dein|il|o seu|seu)\b[^.\n]{0,40}(code|pin|otp|password|c[oó]dig|codice)",
        r"|to (verify|confirm|log|sign|continue|complete|finish|access|activate|reset)\b)",
    ))
});
static ENDS_IN_CODE: LazyLock<Regex> = LazyLock::new(|| regex(r"(code|pin|otp|passcode|password)\s*$"));
static CODE_WORD: LazyLock<Regex> =
    LazyLock::new(|| regex(r"code|\bpin\b|\botp\b|kod|код|c[oó]dig|codice|码|碼|コード|코드"));
/// Words before other kinds of numbers.
static OTHER_BEFORE: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"(order|sort|post|area|country|error|status|product|door|invoice|receipt|ticket|case|reference|\bref|tracking|ending( in| with)?|zip|postal|phone|\btel|call|suite|\bbox|room|flight|gate",
        r"|booking|reservation|customer|member(ship)?|transaction|amount|total|promo|discount|coupon|voucher|gift|referral|invite|pedido|commande|bestellung",
        r"|version|build|©|copyright|\(c\)|since|\bip|account|a/c|\bid|article|issue|request|street|road|p\.?o\.?|(?-i:,\s*[A-Z]{2})",
        r"|(jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*\.?(\s+\d{1,2},?)?)",
        r"\s*(code|number|no\.?|nr\.?|id)?\s*(is|was)?\s*(\.? ?|[:#\-]?\s*)$",
    ))
});
/// Words after them.
static OTHER_AFTER: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"^\s*(%|°|off\b|min(ute)?s?\b|hours?\b|hrs?\b|days?\b|sec(ond)?s?\b|usd\b|eur\b|gbp\b|dollars|euros|points|people|users|members|followers|miles",
        r"|km\b|kb\b|mb\b|gb\b|[ap]\.?m\b|[A-Z]?[a-z]+ (street|st|avenue|ave|road|rd|blvd|boulevard|drive|dr|way|lane|parkway|pkwy)\b|(street|avenue|road|blvd)\b",
        r"|inc\b|llc\b|ltd\b|all rights)",
    ))
});
/// Mail that is about something else, where the word "code" means little.
static ELSEWHERE: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"% off|\bdiscount|\bcoupon|promo(tion)?s?\b|\bcheckout\b|\bflash sale|free shipping|\bitinerary|boarding|check-in|\bshipped|out for delivery|gift card",
    )
});

/// Invitations have passcodes too, but those are not for signing in.
static MEETING: LazyLock<Regex> = LazyLock::new(|| regex(r"meeting id|webinar id|conference id|dial[- ]in"));

/// Digits together, in two or three groups, or one by one; or letters with digits.
static CANDIDATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"[0-9](?:[ \n]{1,3}[0-9]){3,7}|[0-9]{3,4}[ \-–][0-9]{3,4}(?-u:\b)|(?:[A-Z]{1,3}-)?[0-9]{4,8}(?-u:\b)|[0-9]{2}[ \-][0-9]{2}[ \-][0-9]{2}",
        r"|[A-Z0-9]{3,5}-[A-Z0-9]{3,5}|[A-Z0-9]{5,10}",
    ))
    .expect("the pattern is valid")
});
static LINKS: LazyLock<Regex> = LazyLock::new(|| regex(r"(https?://|www\.)\S+|\S+@\S+\.\S+"));

fn regex(pattern: &str) -> Regex {
    Regex::new(&format!("(?i){pattern}")).expect("the pattern is valid")
}

/// A number that could be a code.
pub struct Candidate {
    pub code: String,
    pub points: i32,
    pub features: Features,
}

/// The code, ready to paste, or `None` if the email has none.
pub fn find(subject: &str, text: &str) -> Option<String> {
    let (subject, text) = (clean(subject), clean(text));
    if let Some(code) = only_number(&subject, &text) {
        return Some(code);
    }
    let meeting = MEETING.is_match(&subject) || MEETING.is_match(&text);
    let candidates = candidates(&subject, &text).into_iter().map(|found| {
        let clear = if found.points >= ENOUGH && !meeting { CLEAR } else { 0.0 };
        (model::score(&found.features) + clear, found.code)
    });
    candidates.filter(|(score, _)| *score > SURE).max_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, code)| code)
}

/// The same by points only, to compare with.
#[allow(dead_code)]
pub fn find_by_points(subject: &str, text: &str) -> Option<String> {
    let (subject, text) = (clean(subject), clean(text));
    if let Some(code) = only_number(&subject, &text) {
        return Some(code);
    }
    let whole = format!("{subject}\n{text}");
    if !(STRONG.is_match(&whole) || CODE_WORD.is_match(&whole)) || MEETING.is_match(&whole) {
        return None;
    }
    let mut best: Option<Candidate> = None;
    for found in candidates(&subject, &text) {
        if best.as_ref().is_none_or(|best| found.points > best.points) {
            best = Some(found);
        }
    }
    best.filter(|best| best.points >= ENOUGH).map(|best| best.code)
}

/// Nothing but a number, as in a test that someone sends to themselves.
fn only_number(subject: &str, text: &str) -> Option<String> {
    let only = if text.trim().is_empty() { subject.trim() } else { text.trim() };
    let whole = CANDIDATE.find(only).is_some_and(|found| found.len() == only.len());
    (whole && only.starts_with(|c: char| c.is_ascii_digit())).then(|| tidy(only))
}

/// Every number that could be a code, from text that went through `clean`.
pub fn candidates(subject: &str, text: &str) -> Vec<Candidate> {
    let whole = format!("{subject}\n{text}");
    let mail = Mail { signing_in: STRONG.is_match(&whole), elsewhere: ELSEWHERE.is_match(&whole) };
    let found = mail.candidates(&whole);
    let mut codes: Vec<_> = found.iter().map(|(_, _, code)| tidy(code)).collect();
    codes.sort_unstable();
    codes.dedup();
    let others = codes.len();
    let candidate = |(at, mut points, code): (usize, i32, &str)| {
        let tidy = tidy(code);
        if at < subject.len() {
            // Many services put the code in the subject and again in the text.
            points += if text.contains(code) || text.contains(&tidy) { 3 } else { 1 };
        }
        let features = model::features(&Place { subject, whole: &whole, at, code, points, others });
        Candidate { code: tidy, points, features }
    };
    found.into_iter().map(candidate).collect()
}

struct Mail {
    signing_in: bool,
    elsewhere: bool,
}

impl Mail {
    /// Where each possible code is, its points, and the code.
    fn candidates<'a>(&self, text: &'a str) -> Vec<(usize, i32, &'a str)> {
        let mut found = Vec::new();
        let mut from = 0;
        while found.len() < MOST
            && let Some(at) = CANDIDATE.find_at(text, from)
        {
            let (before, after) = (&text[..at.start()], &text[at.end()..]);
            if stands_alone(before, after) {
                from = at.end();
                if let Some(points) = self.points(before, at.as_str(), after) {
                    found.push((at.start(), points, at.as_str()));
                }
            } else {
                // Skips the rest of the longer word or number that this is part of.
                let rest = &text[at.start()..];
                from = at.start() + rest.find(char::is_whitespace).unwrap_or(rest.len()).max(1);
            }
        }
        found
    }

    fn points(&self, before: &str, code: &str, after: &str) -> Option<i32> {
        let digits = code.chars().filter(char::is_ascii_digit).count();
        let letters = code.chars().filter(char::is_ascii_uppercase).count();
        let mixed = letters > 0 && !code.split_once('-').is_some_and(|(_, rest)| rest.len() == digits && letters <= 3);
        let near = last(before, 90);
        let next = first(after, 70);
        let leads = LEADS.is_match(near);
        let follows = FOLLOWS.is_match(next);
        // Words in capitals are far more common than codes of only letters.
        if mixed && digits == 0 && !(code.contains('-') && leads) {
            return None;
        }

        let mut points = 0;
        if leads || follows {
            points += 4;
            // "Your code is 49205" says enough by itself, unlike "VS Code 49205".
            let joined = near.trim_end().ends_with(|c: char| c.is_alphanumeric()) && ENDS_IN_CODE.is_match(near);
            if !mixed && (follows || !joined) {
                points += 1;
            }
        } else if CODE_WORD.is_match(last(before, 60)) || CODE_WORD.is_match(first(after, 40)) {
            points += 2;
        }
        if STRONG.is_match(near) || STRONG.is_match(next) {
            points += 3;
        } else if self.signing_in {
            points += 1;
        }
        let line_before = before.rsplit('\n').next().unwrap_or("").trim();
        let line_after = after.split('\n').next().unwrap_or("").trim();
        if line_before.is_empty() && line_after.is_empty() {
            points += if self.signing_in { 4 } else { 2 };
        }
        if digits == 6 && letters == 0 {
            points += 1;
        }

        if OTHER_BEFORE.is_match(last(before, 40)) {
            points -= 6;
        }
        if OTHER_AFTER.is_match(next) {
            points -= 6;
        }
        let year = code.len() == 4 && (code.starts_with("19") || code.starts_with("20"));
        if year && !leads && !follows {
            points -= 4;
        }
        if self.elsewhere {
            points -= if mixed { 6 } else { 3 };
        }
        Some(points)
    }
}

/// Whether this is a word of its own, and not part of a price, date or longer number.
fn stands_alone(before: &str, after: &str) -> bool {
    let mut before = before.chars().rev();
    let mut after = after.chars();
    let (previous, earlier) = (before.next(), before.next());
    let (next, later) = (after.next(), after.next());
    let part = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    let joins = |c: Option<char>, beyond: Option<char>| {
        c.is_some_and(|c| "-./,:'’+&=".contains(c)) && beyond.is_some_and(|c| c.is_ascii_digit())
    };
    let money = |c: Option<char>| c.is_some_and(|c| "#$€£¥+".contains(c));
    // "$ 4500", and "(555) 010 1234".
    let apart = previous == Some(' ') && (money(earlier) || earlier == Some(')'));
    let longer =
        |space: Option<char>, digit: Option<char>| space == Some(' ') && digit.is_some_and(|c| c.is_ascii_digit());
    !(part(previous)
        || part(next)
        || money(previous)
        || joins(previous, earlier)
        || joins(next, later)
        || apart
        || longer(previous, earlier)
        || longer(next, later)
        || next.is_some_and(|c| "%€£$".contains(c))
        || (previous == Some('-') && part(earlier))
        || (next == Some('-') && part(later)))
}

/// Digits are pasted without their spaces and dashes, and without a prefix like the
/// `G-` that Google shows. Dashes between letters belong to the code.
fn tidy(code: &str) -> String {
    let digits: String = code.chars().filter(char::is_ascii_digit).collect();
    let prefix = code.split_once('-').is_some_and(|(start, rest)| {
        start.len() <= 3
            && start.chars().all(|c| c.is_ascii_uppercase())
            && rest.len() >= 5
            && rest.len() == digits.len()
    });
    if prefix || !code.chars().any(|c| c.is_ascii_uppercase()) { digits } else { code.into() }
}

/// Drops links and addresses, and the invisible characters that some services put
/// between the digits.
pub fn clean(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\u{ad}'
            | '\u{34f}'
            | '\u{61c}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}'
            | '\u{feff}'
            | '\r' => {}
            '\u{ff10}'..='\u{ff19}' => plain.push((b'0' + (c as u32 - 0xff10) as u8) as char),
            '\n' => plain.push('\n'),
            c if c.is_whitespace() => plain.push(' '),
            c => plain.push(c),
        }
    }
    LINKS.replace_all(&plain, " ").into_owned()
}

fn last(text: &str, count: usize) -> &str {
    text.char_indices().rev().nth(count - 1).map_or(text, |(at, _)| &text[at..])
}

fn first(text: &str, count: usize) -> &str {
    text.char_indices().nth(count).map_or(text, |(at, _)| &text[..at])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_codes_in_many_layouts() {
        // Made up, in the styles that services use.
        let emails = [
            (
                "[GitHub] Please verify your device",
                "Hey sam!\n\nA sign in attempt requires further verification because we did not recognize your device. To complete the sign in, enter the verification code on the unrecognized device.\n\nDevice: Firefox on Windows\nVerification code: 402913\n\nIf you did not attempt to sign in, reset your password.",
                "402913",
            ),
            (
                "Your login code",
                "Your login code is\n\n835 201\n\nThis code expires in 10 minutes.\n\nExample Inc, 548 Market Street, San Francisco, CA 94104",
                "835201",
            ),
            ("G-482913 is your verification code", "Use it to finish signing in.", "482913"),
            (
                "Verify your email address",
                "Verify your new account\nTo verify your email address, please use the following One Time Password (OTP):\n\n019384\n\nDo not share this OTP with anyone. Customer Service will never ask for it.\n\n© 2026 Example.com, Inc. All rights reserved.",
                "019384",
            ),
            (
                "Single-use code",
                "Hi sa**@example.com,\nWe received your request for a single-use code to use with your account.\nYour single-use code is: 7731024\nOnly enter this code on an official website.",
                "7731024",
            ),
            ("Your access code: 1984", "Use 1984 to sign in.", "1984"),
            ("", "Your code is 49205", "49205"),
            ("test", "Your code is 4920\n", "4920"),
            ("(no subject)", "your code is: 49205", "49205"),
            ("Hi", "Your code: 7719204", "7719204"),
            ("Code", "49206 is your code", "49206"),
            ("", "482 913\n", "482913"),
            ("test", "\n482914\n", "482914"),
            ("482915", "", "482915"),
            ("Your PIN", "Your one-time PIN is 2047. It is valid for 15 minutes.", "2047"),
            (
                "Sign in to Workspace",
                "Confirm your email address\nYour confirmation code is below. Enter it in your open browser window.\n\nK7Q-9ZD\n\nQuestions? Email us at help@example.com or call 1-800-555-0199.",
                "K7Q-9ZD",
            ),
            ("Confirmation code", "Your confirmation code is below\n\nKQT-ZDM\n\nEnter it in your browser.", ""),
            (
                "Your temporary login code",
                "Copy and paste this temporary login code:\n\nX4T9Q2\n\nIf you didn't try to log in, ignore this.",
                "X4T9Q2",
            ),
            (
                "Steam",
                "Here is the Steam Guard code you need to login to account sam:\n\nB7K2M\n\nThis email was generated because of a login attempt from a computer located at 203.0.113.57 (US).",
                "B7K2M",
            ),
            ("Your code", "Enter this code to continue:\n\n5\n0\n8\n1\n4\n6\n\nThanks", "508146"),
            ("Your code", "Your verification code: 5 0 8 1 4 7", "508147"),
            ("Security alert", "482 is not it. Your security code is 55-20-91. It expires in 5 minutes.", "552091"),
            (
                "Tu código de verificación",
                "Hola:\nTu código de verificación es 660218. Caduca en 10 minutos.",
                "660218",
            ),
            (
                "Ihr Bestätigungscode",
                "Guten Tag,\nIhr Bestätigungscode lautet: 771 902\nEr ist 30 Minuten gültig.",
                "771902",
            ),
            ("Votre code de connexion", "Bonjour,\n\n204958 est votre code de connexion.\n", "204958"),
            ("Codice di verifica", "Il tuo codice è 118273", "118273"),
            ("验证码", "您的验证码是：884210，请在5分钟内输入。", "884210"),
            ("認証コードのお知らせ", "認証コード：３０４８２１\n有効期限は10分です。", "304821"),
            ("Код подтверждения", "Ваш код: 550173", "550173"),
            (
                "Your bank code",
                "Never share this code. Use code 903 441 to confirm your payment of $1,250.00 to ACCT ending in 4821. Ref 77120934",
                "903441",
            ),
            ("Order access", "Enter 640027 to verify your email and see order 10029384.", "640027"),
            (
                "Your Example code",
                "Hi Sam,\n\nHere's the code you asked for: 48 20 17\n\nIt works once and expires in 20 minutes.\nSent to sam@example.com on 12/28/2026 at 18:12.",
                "482017",
            ),
            (
                "Action required: confirm your sign-in",
                "Case ID 55812047\n\nWe noticed a sign in from Denver, CO 80202.\n\nIf this was you, type this number into the page:\n\n9402\n\nThe Example team",
                "9402",
            ),
            ("Email verification", "Verification Code\n\n  63 1 0 27\n\n", ""),
            ("2FA", "2FA code\n091827\nValid until 2026-12-28 18:30 UTC", "091827"),
            ("Your one-time passcode", "Passcode   |   70551834\nReference  |   10299384", "70551834"),
            ("Kod weryfikacyjny", "Twój kod weryfikacyjny to 339120", "339120"),
            ("Doğrulama kodu", "Doğrulama kodunuz: 402118", "402118"),
            ("인증번호 안내", "인증번호: 771203 (3분 이내 입력)", "771203"),
            ("Seu código de acesso", "Olá! Seu código de acesso é: 5582", "5582"),
            ("Approve sign-in", "Requested 28 Dec 2026, 6:12 PM\n\nCODE\n\nFX93-K2LQ\n\nIP 203.0.113.9", "FX93-K2LQ"),
            ("Discord Verify", "*Your login verification code:* **A1B2C3**", "A1B2C3"),
            (
                "Forgot password",
                "Enter this PIN to reset your password. 830114. Didn't ask? Call 555 010 0199.",
                "830114",
            ),
            (
                "Finish setting up your account",
                "Almost there, Sam.\n\nPop this into the app within the next hour:\n\n  7F3K9P  \n\nSee you inside,\nExample",
                "7F3K9P",
            ),
            ("Sam, here's your PIN", "3391\n\nThat's it! It stops working at 6:45 PM.", "3391"),
            (
                "Your authentication code",
                "Account: sam@example.com\nTime: 2026-12-28 18:12:51\nCode: 004512\nLocation: Paris 75001",
                "004512",
            ),
            (
                "Log in to Example",
                "Click the button to log in, or type in the code 291-840 yourself.\n\nhttps://example.com/login/abcdef123456",
                "291840",
            ),
            (
                "Welcome!",
                "Thanks for joining on December 28, 2026.\nPlease enter the code below to activate your account.\n\u{200b}4\u{200c}4\u{200b}1093\n\nPO Box 12345, Austin, TX 78701",
                "441093",
            ),
        ];
        let mut wrong = Vec::new();
        for (subject, text, code) in emails {
            let found = find(subject, text).unwrap_or_default();
            if found != code {
                wrong.push(format!("{subject:?}: {found:?} instead of {code:?}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn leaves_other_mail_alone() {
        let emails = [
            (
                "Your order has shipped",
                "Order #10293847 is on its way. Tracking number: 940011189. Call 1-800-555-0199 with questions.",
            ),
            (
                "Save 20% this weekend",
                "Use code SAVE20 at checkout for 20% off. Offer ends 12/31/2026. Discount code: WINTER26",
            ),
            (
                "Your receipt",
                "Invoice 482913\nTotal: $1,204.50\nCard ending in 4242\nVerify your billing details in your account.\nDec 28, 2026",
            ),
            (
                "Your verification is complete",
                "Thanks, your account was verified on December 28, 2026. Our office: 1600 Main Street, Springfield, IL 62701. © 2026 Example Inc.",
            ),
            (
                "Security alert",
                "New sign-in on Windows\nsam@example.com\nWe noticed a new sign-in to your account. If this was you, you don't need to do anything.\n1600 Example Parkway, Mountain View, CA 94043, USA",
            ),
            ("Plans", "VS Code 49205 is out. Area code is 20500, zip code: 90210."),
            ("Sale", "Your discount code is 49205. 20% off at checkout."),
            ("Parcel", "Your order code is 49205. Your tracking code: 77192041."),
            ("Lunch?", "Are you free at 12:30? The door code changed, ask Kim."),
            (
                "Meeting notes",
                "We reviewed issue 48213 and pull request 5512 for the code cleanup. 2027 roadmap attached.",
            ),
            (
                "Your flight is confirmed",
                "Itinerary\nFlight 1482 to Denver, gate 22\nBooking reference: QX7R2P\nBoarding 0745",
            ),
            (
                "Weekly digest",
                "HTML5 and ES2022 features in VS Code, plus 100000 new users. Read more: https://example.com/a/123456",
            ),
            (
                "Rent reminder",
                "Hi, rent of 1850 is due on 1 January 2027. Pay to account 48201957, sort code 20-31-44.",
            ),
            (
                "Statement ready",
                "Your December statement is ready. Account number: 7730 4821. Sign in to view it. Balance 4,210.00.",
            ),
            (
                "Password changed",
                "Your password was changed at 18:12 on 28.12.2026 from IP 203.0.113.57. Request 88120394.",
            ),
            (
                "Two-factor authentication turned on",
                "You turned on two-factor authentication. Keep your recovery codes safe. Example Ltd, 221 Baker Street, London NW1 6XE. Company number 08123456.",
            ),
            ("Gift card inside", "Your gift card code: 8KQ2-77LM. Worth $25.00."),
            (
                "Job alert",
                "15000 new jobs. Security engineer, 94105. Coding experience with authentication wanted. Salary 120000.",
            ),
            ("Your refund", "We sent $45.00 back to the card ending 1234. Case 88273645 is closed. Sign in to see it."),
            (
                "Invitation: Standup",
                "When: Tue Jan 5, 2027 09:30\nMeeting ID: 834 2910 4471\nPasscode: 582930\nJoin: https://example.com/j/83429104471",
            ),
            (
                "Reset your password",
                "Click the link to verify it's you: https://example.com/r?code=123456 The link works for 60 minutes.",
            ),
        ];
        let wrong: Vec<_> = emails.iter().filter_map(|(subject, text)| Some((subject, find(subject, text)?))).collect();
        assert!(wrong.is_empty(), "{wrong:#?}");
    }
}
