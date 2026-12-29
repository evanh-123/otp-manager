//! Reads emails as JSON, one per line, or in the layout of `held_out_1.txt`, and prints what `train.py` needs to know about
//! them. With `check` it compares the model with the points instead.

#[path = "../src/email/code.rs"]
mod code;
#[path = "../src/email/model.rs"]
mod model;

use std::time::Instant;

#[derive(serde::Deserialize)]
struct Email {
    subject: String,
    text: String,
    /// Empty if there is none.
    code: String,
}

/// The layout of the `held_out` files: the code or "none", the subject, and then the text.
fn by_hand(part: &str) -> Email {
    let mut lines = part.splitn(3, '\n').map(str::to_string);
    let mut next = || lines.next().unwrap_or_default();
    let (code, subject, text) = (next(), next(), next());
    Email { subject, text, code: if code == "none" { String::new() } else { code.replace(' ', "") } }
}

fn main() {
    let check = std::env::args().nth(1).is_some_and(|argument| argument == "check");
    let input = std::io::read_to_string(std::io::stdin()).unwrap();
    let emails: Vec<Email> = match input.strip_prefix("### ") {
        Some(input) => input.split("\n### ").map(by_hand).collect(),
        None => input.lines().map(|line| serde_json::from_str(line).unwrap()).collect(),
    };
    if check {
        type Find = fn(&str, &str) -> Option<String>;
        for (name, find) in [("points", code::find_by_points as Find), ("model", code::find)] {
            find("Your code", "is 123456");
            let (mut found, mut missed, mut wrong, mut invented, mut quiet) = (0, 0, 0, 0, 0);
            let start = Instant::now();
            for Email { subject, text, code } in &emails {
                let result = find(subject, text).unwrap_or_default();
                let count = match (code.as_str(), result.as_str()) {
                    ("", "") => &mut quiet,
                    ("", _) => &mut invented,
                    (_, "") => &mut missed,
                    (code, result) if code == result => &mut found,
                    _ => &mut wrong,
                };
                *count += 1;
                if emails.len() < 1000 && *code != result {
                    println!("  {name}: {subject:?} gave {result:?}, not {code:?}");
                }
            }
            let each = start.elapsed().as_micros() as usize / emails.len();
            println!(
                "{name}: {found} found, {missed} missed, {wrong} wrong number; without a code: {quiet} right, {invented} invented; {each} µs each"
            );
        }
        return;
    }
    for email in &emails {
        let candidates = code::candidates(&code::clean(&email.subject), &code::clean(&email.text));
        let rows: Vec<_> = candidates.iter().map(|found| (found.code == email.code, &found.features)).collect();
        println!("{}", serde_json::to_string(&rows).unwrap());
    }
}
