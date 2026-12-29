//! A very small neural network that says how likely it is that a number in an email is a
//! one time code. It sees the words around the number, the words of the whole email and
//! what the number looks like. `training/` has the program and emails that made it.

/// Words are numbered by a hash, so that there is no list of words to keep.
pub const WORDS: usize = 8192;
/// Numbers that stand for the meaning of one word.
const SIZE: usize = 12;
/// Before the number, after it, in the subject, in the whole email, and its looks.
pub const PARTS: usize = 5;
const HIDDEN: usize = 24;

/// The scale of the words, the words as i8, and then the two layers as f32.
static MODEL: &[u8] = include_bytes!("model.bin");
const LAYERS: usize = 4 + WORDS * SIZE;

/// Numbers of the words in each part.
pub type Features = [Vec<u16>; PARTS];

pub struct Place<'a> {
    pub subject: &'a str,
    /// Subject and text in one.
    pub whole: &'a str,
    pub at: usize,
    pub code: &'a str,
    /// The points from `code.rs`.
    pub points: i32,
    /// How many different numbers could be a code.
    pub others: usize,
}

fn hash(part: usize, kind: u8, words: &[&str]) -> u16 {
    let mut hash: u32 = 0x811c_9dc5;
    let mut add = |byte: u8| hash = (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
    add(part as u8);
    add(kind);
    for word in words {
        word.bytes().for_each(&mut add);
        add(0);
    }
    ((hash ^ (hash >> 15)) % WORDS as u32) as u16
}

/// Words in lower case, signs, line ends, and numbers by their length only.
fn words(text: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut last = ' ';
    for c in text.chars() {
        // Chinese, Japanese and Korean have no spaces to go by.
        let dense = matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}');
        let kind = |c: char| if c.is_ascii_digit() { 1 } else { u8::from(c.is_alphabetic()) * 2 };
        if c == '\n' {
            if words.last().is_some_and(|word| word != "\n") {
                words.push("\n".into());
            }
        } else if c.is_whitespace() || (c == '\'' && last.is_alphabetic()) {
        } else if !dense && kind(c) > 0 && kind(c) == kind(last) {
            if let Some(word) = words.last_mut() {
                word.extend(c.to_lowercase());
            }
        } else {
            words.push(c.to_lowercase().collect());
        }
        last = if dense { ' ' } else { c };
    }
    for word in &mut words {
        if word.starts_with(|c: char| c.is_ascii_digit()) {
            *word = format!("#{}", word.len().min(9));
        }
    }
    words
}

fn start(word: &str) -> &str {
    word.char_indices().nth(5).map_or(word, |(at, _)| &word[..at])
}

fn near(part: usize, words: &[&str], features: &mut Vec<u16>) {
    for (distance, word) in words.iter().enumerate() {
        features.push(hash(part, 0, &[word]));
        features.push(hash(part, 1, &[start(word)]));
        if distance < 4 {
            features.push(hash(part, 2 + distance as u8, &[word]));
        }
        if let Some(next) = words.get(distance + 1) {
            features.push(hash(part, 8, &[word, next]));
        }
    }
}

pub fn features(place: &Place) -> Features {
    let mut features = Features::default();
    let (before, after) = (&place.whole[..place.at], &place.whole[place.at + place.code.len()..]);
    // Enough of a long newsletter to know what it is about.
    let start_of_mail = place.whole.char_indices().nth(3000).map_or(place.whole, |(at, _)| &place.whole[..at]);
    let from = before.char_indices().rev().nth(160).map_or(0, |(at, _)| at);
    let to = after.char_indices().nth(120).map_or(after.len(), |(at, _)| at);
    let (left, right) = (words(&before[from..]), words(&after[..to]));
    near(0, &left.iter().rev().take(12).map(String::as_str).collect::<Vec<_>>(), &mut features[0]);
    near(1, &right.iter().take(9).map(String::as_str).collect::<Vec<_>>(), &mut features[1]);
    let (subject, start_words) = (words(place.subject), words(start_of_mail));
    for (part, words, most) in [(2, &subject, 30), (3, &start_words, 250)] {
        for word in words.iter().take(most) {
            features[part].extend([hash(part, 0, &[word]), hash(part, 1, &[start(word)])]);
        }
        features[part].sort_unstable();
        features[part].dedup();
    }

    let digits = place.code.chars().filter(char::is_ascii_digit).count();
    let letters = place.code.chars().filter(char::is_ascii_uppercase).count();
    let alone_before = before.rsplit('\n').next().unwrap_or("").trim().is_empty();
    let alone_after = after.split('\n').next().unwrap_or("").trim().is_empty();
    let year = digits == 4 && letters == 0 && (place.code.starts_with("19") || place.code.starts_with("20"));
    let times = place.whole.matches(place.code).count();
    let mut look = |kind: u8, value: usize| features[4].push(hash(4, kind, &[&value.to_string()]));
    look(0, digits);
    look(1, letters.min(6));
    look(2, usize::from(alone_before) + 2 * usize::from(alone_after));
    look(3, usize::from(year));
    look(4, times.min(3));
    look(5, usize::from(place.at < place.subject.len()));
    look(6, place.others.min(6));
    look(7, usize::from(place.code.contains('-')) + 2 * usize::from(place.code.contains(' ')));
    look(8, (place.points + 12).clamp(0, 26) as usize / 2);
    // An email can start with nothing but thousands of spaces, and then there are no words.
    look(9, start_words.len().clamp(1, 255).ilog2() as usize);
    features
}

/// Above 0 means that it is more likely a code than not.
pub fn score(features: &Features) -> f32 {
    let number = |at: usize| f32::from_le_bytes([MODEL[at], MODEL[at + 1], MODEL[at + 2], MODEL[at + 3]]);
    let layer = |at: usize| number(LAYERS + at * 4);
    let scale = number(0);
    let mut input = [0.0; PARTS * SIZE];
    for (part, words) in features.iter().enumerate() {
        let share = scale / (words.len().max(1) as f32).sqrt();
        for word in words {
            let from = 4 + usize::from(*word) * SIZE;
            for (at, byte) in MODEL[from..from + SIZE].iter().enumerate() {
                input[part * SIZE + at] += f32::from(*byte as i8) * share;
            }
        }
    }
    let row = PARTS * SIZE + 1;
    let mut result = layer(HIDDEN * row + HIDDEN);
    for hidden in 0..HIDDEN {
        let sum: f32 = input.iter().enumerate().map(|(at, input)| input * layer(hidden * row + at)).sum();
        result += (sum + layer(hidden * row + row - 1)).max(0.0) * layer(HIDDEN * row + hidden);
    }
    result
}

/// The size that the file has to have.
const _: () = assert!(MODEL.len() == LAYERS + (HIDDEN * (PARTS * SIZE + 1) + HIDDEN + 1) * 4);
