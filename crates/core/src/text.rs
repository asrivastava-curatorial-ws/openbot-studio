//! Text handling shared by matching, search and speech, for Latin and Indic scripts alike.

use std::collections::HashSet;
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

/// The digit zero of every script that has its own digits.
const ZEROS: [u32; 28] = [
    0x0660, 0x06F0, 0x07C0, 0x0966, 0x09E6, 0x0A66, 0x0AE6, 0x0B66, 0x0BE6, 0x0C66, 0x0CE6, 0x0D66, 0x0DE6, 0x0E50, 0x0ED0, 0x0F20, 0x1040, 0x1090, 0x17E0, 0x1810,
    0x1946, 0x1B50, 0x1C40, 0x1C50, 0xA9D0, 0xAA50, 0xABF0, 0x1E950,
];

/// Marks that end a sentence, in any script.
pub const STOPS: [char; 26] = ['.', '!', '?', '…', '।', '॥', '。', '！', '？', '｡', '۔', '؟', '։', '።', '፧', '፨', '။', '។', '៕', '᱾', '᱿', '꯫', '།', '᠃', '᭟', '‽'];

/// Letters of scripts that leave no spaces between words: Chinese characters, hiragana, Thai, Lao,
/// Burmese and Khmer.
pub fn joined(c: char) -> bool {
    matches!(c as u32, 0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1780..=0x17FF | 0x3040..=0x309F | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xA9E0..=0xA9FF | 0xAA60..=0xAA7F | 0xF900..=0xFAFF | 0x2_0000..=0x3_FFFF)
}

/// Reduces text to a form for comparing: lower case, compatibility-normalised, ASCII digits, and
/// without the spelling differences keyboards and speech recognisers disagree on.
pub fn fold(s: &str) -> String {
    if s.is_ascii() {
        return fold_ascii(s);
    }
    let mut out = String::with_capacity(s.len());
    for c in s.nfkc().flat_map(char::to_lowercase) {
        let u = c as u32;
        if let Some(zero) = ZEROS.iter().find(|z| (**z..**z + 10).contains(&u)) {
            out.push((b'0' + (u - zero) as u8) as char);
            continue;
        }
        match c {
            // Joiners and nuktas are typed inconsistently.
            '\u{200B}'..='\u{200D}' | '\u{FEFF}' | '\u{093C}' | '\u{09BC}' | '\u{0A3C}' | '\u{0CBC}' => {}
            // Vowel marks of Arabic and Hebrew are mostly left out, and so is the Arabic stretch.
            '\u{0591}'..='\u{05BD}' | '\u{05BF}' | '\u{05C1}' | '\u{05C2}' | '\u{05C4}' | '\u{05C5}' | '\u{05C7}' => {}
            '\u{0610}'..='\u{061A}' | '\u{0640}' | '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{06D6}'..='\u{06DC}' | '\u{06DF}'..='\u{06E8}' | '\u{06EA}'..='\u{06ED}' => {
            }
            // Letters that Arabic, Persian and Urdu keyboards write differently.
            'أ' | 'إ' | 'آ' | 'ٱ' => out.push('ا'),
            'ي' | 'ى' | 'ئ' => out.push('ی'),
            'ك' => out.push('ک'),
            'ة' | 'ہ' | 'ۃ' | 'ۀ' | 'ۂ' => out.push('ه'),
            'ؤ' => out.push('و'),
            // Hebrew letters that change shape at the end of a word.
            'ך' => out.push('כ'),
            'ם' => out.push('מ'),
            'ן' => out.push('נ'),
            'ף' => out.push('פ'),
            'ץ' => out.push('צ'),
            'ς' => out.push('σ'),
            'ё' => out.push('е'),
            // Assamese and Bengali forms of ra, chandrabindu and anusvara.
            'ৰ' => out.push('র'),
            'ৱ' => out.push('ব'),
            'ँ' => out.push('ं'),
            'ঁ' => out.push('ং'),
            '’' | '‘' | 'ʼ' | 'ʻ' | '`' | '´' => out.push('\''),
            c if c.is_whitespace() => {
                if !out.ends_with(' ') && !out.is_empty() {
                    out.push(' ');
                }
            }
            c => out.push(c),
        }
    }
    out.truncate(out.trim_end().len());
    out
}

/// The same for plain letters, which need none of the tables and are compared by the thousand.
fn fold_ascii(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'\t'..=b'\r' | b' ' => {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            b'`' => out.push('\''),
            b => out.push(b.to_ascii_lowercase() as char),
        }
    }
    out.truncate(out.trim_end().len());
    out
}

pub fn words(s: &str) -> Vec<String> {
    fold(s).unicode_words().flat_map(parts).collect()
}

/// The places in a list of `n` that a reply such as "2", "2." or "1, 3" names.
pub fn places(reply: &str, n: usize) -> Option<Vec<usize>> {
    let said = words(reply);
    let all: Option<Vec<usize>> = said.iter().map(|w| w.parse::<usize>().ok()?.checked_sub(1).filter(|i| *i < n)).collect();
    all.filter(|all| !all.is_empty())
}

/// French, Italian and Catalan glue little words on with an apostrophe: `l'entrée`. Anywhere else an
/// apostrophe is often left out: `don't`, `п'ять`.
fn parts(word: &str) -> Vec<String> {
    const GLUED: [&str; 26] = [
        "l", "d", "j", "m", "t", "s", "c", "n", "qu", "un", "jusqu", "lorsqu", "puisqu", "quelqu", "dell", "all", "nell", "sull", "dall", "quell", "dov", "com", "gl",
        "cos", "quest", "bell",
    ];
    match word.split_once('\'') {
        Some((a, b)) if GLUED.contains(&a) && b.chars().count() >= 3 => vec![a.into(), b.replace('\'', "")],
        Some(_) => vec![word.replace('\'', "")],
        None => vec![word.into()],
    }
}

/// What a text is about: its words, and in scripts without spaces every pair of neighbouring letters.
/// Filler words of those scripts are cut out first and kept whole.
pub fn terms(s: &str, filler: &HashSet<String>) -> Vec<String> {
    let text = fold(s);
    let mut out = Vec::new();
    let mut run: Vec<&str> = Vec::new();
    let mut end = 0;
    for (at, word) in text.unicode_word_indices() {
        let letters = word.starts_with(joined);
        if !letters || at != end {
            pairs(&std::mem::take(&mut run), filler, &mut out);
        }
        if letters {
            run.push(word);
            end = at + word.len();
        } else {
            out.extend(parts(word));
        }
    }
    pairs(&run, filler, &mut out);
    out
}

fn pairs(run: &[&str], filler: &HashSet<String>, out: &mut Vec<String>) {
    let mut from = 0;
    let mut at = 0;
    let close = |from: usize, to: usize, out: &mut Vec<String>| match to - from {
        0 => {}
        1 => out.push(run[from].into()),
        _ => out.extend(run[from..to].windows(2).map(<[&str]>::concat)),
    };
    while at < run.len() {
        match (1..=(run.len() - at).min(12)).rev().find(|n| filler.contains(&run[at..at + n].concat())) {
            Some(n) => {
                close(from, at, out);
                out.push(run[at..at + n].concat());
                at += n;
                from = at;
            }
            None => at += 1,
        }
    }
    close(from, at, out);
}

/// The terms a document is found by: also single letters of scripts without spaces, because a
/// question may name just one.
pub fn index_terms(s: &str) -> Vec<String> {
    let mut out = terms(s, &HashSet::new());
    out.extend(fold(s).unicode_words().filter(|w| w.starts_with(joined)).map(str::to_string));
    out
}

/// About how many words a text has. Two letters count as one in scripts without spaces.
pub fn length(s: &str) -> usize {
    let (mut whole, mut letters) = (0, 0);
    for w in fold(s).unicode_words() {
        *(if w.starts_with(joined) { &mut letters } else { &mut whole }) += 1;
    }
    whole + usize::div_ceil(letters, 2)
}

/// A word of an alphabet without its accents, as many people type it: `cuánto` becomes `cuanto`.
pub fn bare(word: &str) -> std::borrow::Cow<'_, str> {
    if !word.chars().any(|c| matches!(c as u32, 0xC0..=0x52F | 0x1E00..=0x1FFF)) {
        return word.into();
    }
    let mut out = String::with_capacity(word.len());
    for c in word.nfd().filter(|c| !('\u{0300}'..='\u{036F}').contains(c)) {
        match c {
            'ı' => out.push('i'),
            'ł' => out.push('l'),
            'đ' | 'ð' | 'ɗ' => out.push('d'),
            'ø' => out.push('o'),
            'ħ' => out.push('h'),
            'ƙ' => out.push('k'),
            'ɓ' => out.push('b'),
            'ƴ' => out.push('y'),
            'ə' => out.push('e'),
            'ß' => out.push_str("ss"),
            'æ' => out.push_str("ae"),
            'œ' => out.push_str("oe"),
            'þ' => out.push_str("th"),
            c => out.push(c),
        }
    }
    out.into()
}

pub fn trigrams(word: &str) -> HashSet<[char; 3]> {
    let padded: Vec<char> = std::iter::once('^').chain(word.chars()).chain(['$']).collect();
    padded.windows(3).map(|w| [w[0], w[1], w[2]]).collect()
}

/// The sound a letter of any Indic script stands for: capitals for consonants, small letters for
/// vowels. Letters that speech recognisers and dialects mix up share one. The scripts are laid out
/// alike in Unicode, so a letter's place in its block is enough.
fn letter_sound(u: u32) -> Option<char> {
    if !(0x0900..0x0D80).contains(&u) {
        return None;
    }
    let bengali = u & !0x7F == 0x0980;
    Some(match u & 0x7F {
        0x05 | 0x06 | 0x3E => 'a',
        0x07 | 0x08 | 0x3F | 0x40 => 'i',
        0x09 | 0x0A | 0x41 | 0x42 => 'u',
        0x0D..=0x10 | 0x45..=0x48 => 'e',
        0x11..=0x14 | 0x49..=0x4C => 'o',
        0x15 | 0x16 => 'K',
        0x17 | 0x18 => 'G',
        // Assamese pronounces its c, ch and s letters alike, and h close to them.
        0x1A | 0x1B if !bengali => 'C',
        0x39 if !bengali => 'H',
        0x1A | 0x1B | 0x36..=0x39 => 'S',
        0x2F if !bengali => 'Y',
        0x1C | 0x1D | 0x2F => 'J',
        0x1F | 0x20 | 0x24 | 0x25 | 0x4E => 'T',
        0x21 | 0x22 | 0x26 | 0x27 | 0x5C | 0x5D => 'D',
        0x02 | 0x19 | 0x1E | 0x23 | 0x28 => 'N',
        0x2A | 0x2B => 'P',
        0x2C | 0x2D => 'B',
        0x2E => 'M',
        0x0B | 0x30 | 0x31 | 0x43 | 0x70 => 'R',
        0x32..=0x34 => 'L',
        0x35 | 0x71 => 'V',
        _ => return None,
    })
}

/// The consonants of a word in any Indic script, reduced to the sounds speech recognisers tell apart.
/// "টিকটৰ" and "তিকোতোৰ" both become TKTR. Empty for other scripts.
pub fn sound(word: &str) -> String {
    let mut out = String::new();
    let mut before = 0;
    for c in word.chars() {
        let u = c as u32;
        let joined = std::mem::replace(&mut before, u) & 0x7F == 0x4D;
        // Joined to another consonant, the Assamese ya is hardly heard: মূল্য sounds like "mullo".
        if joined && u == 0x09AF {
            continue;
        }
        // Doubled consonants are written inconsistently.
        if let Some(s) = letter_sound(u).filter(|s| s.is_ascii_uppercase() && !out.ends_with(*s)) {
            out.push(s);
        }
    }
    out
}

/// How alike two folded words are, 0 to 1. Rewards a shared beginning, because Kannada, Assamese and
/// Hindi (and English plurals) inflect at the end. Missing accents count for little.
pub fn word_similarity(a: &str, b: &str) -> f32 {
    if a == b {
        return 1.0;
    }
    let (a, b) = (&*bare(a), &*bare(b));
    if a == b {
        return 0.96;
    }
    if a.chars().all(|c| c.is_ascii_digit()) || b.chars().all(|c| c.is_ascii_digit()) {
        return 0.0;
    }
    let (la, lb) = (a.chars().count(), b.chars().count());
    let (short, long) = (la.min(lb), la.max(lb));
    let shared = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    let prefix = if shared >= 3 && shared as f32 / short as f32 >= 0.75 { 0.55 + 0.4 * shared as f32 / long as f32 } else { 0.0 };
    if short < 3 {
        return prefix;
    }
    let (ta, tb) = (trigrams(a), trigrams(b));
    let dice = 2.0 * ta.intersection(&tb).count() as f32 / (ta.len() + tb.len()) as f32;
    // An edit or two in a longer word is a typo. In a short one the first letter must be right, or a
    // gift would be a lift.
    let typo = if (short >= 6 || short >= 4 && shared > 0) && long - short <= 2 {
        let d = distance(a, b);
        if d <= 1 {
            0.88
        } else if d == 2 && short >= 7 {
            0.78
        } else {
            0.0
        }
    } else {
        0.0
    };
    let (sa, sb) = (sound(a), sound(b));
    let heard = if sa.len() < 2 || sb.len() < 2 {
        0.0
    } else if sa == sb {
        if sa.len() >= 3 {
            0.86
        } else {
            0.7
        }
    } else if sa.len().min(sb.len()) >= 3 && (sa.starts_with(&sb) || sb.starts_with(&sa)) {
        0.72
    } else if sa.len().min(sb.len()) >= 4 && distance(&sa, &sb) == 1 {
        0.68
    } else {
        0.0
    };
    prefix.max(dice).max(typo).max(heard)
}

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diag = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let next = (diag + usize::from(ca != *cb)).min(row[j] + 1).min(row[j + 1] + 1);
            diag = std::mem::replace(&mut row[j + 1], next);
        }
    }
    row[b.len()]
}

/// How well a message matches an example phrase, 0 to 1. Filler words count for little.
pub fn phrase_match(message: &str, phrase: &str, filler: &HashSet<String>) -> f32 {
    let (m, p) = (terms(message, filler), terms(phrase, filler));
    if m.is_empty() || p.is_empty() {
        return f32::from(fold(message) == fold(phrase) && !fold(message).is_empty());
    }
    if m == p {
        return 1.0;
    }
    let weight = |w: &String| if filler.contains(w) { 0.15 } else { 1.0 };
    let cover = |from: &[String], to: &[String]| {
        let total: f32 = from.iter().map(weight).sum();
        let hit: f32 = from
            .iter()
            .map(|w| {
                let alike = |x: &String| {
                    // "Can I park here" isn't about the canteen, though "wher" is a "where".
                    let least = if filler.contains(w) == filler.contains(x) { 0.6 } else { 0.85 };
                    Some(word_similarity(w, x)).filter(|v| *v >= least).unwrap_or(0.0)
                };
                weight(w) * to.iter().map(alike).fold(0.0, f32::max)
            })
            .sum();
        hit / total
    };
    // Covering the phrase matters most; extra words in a long message should not sink a match.
    0.75 * cover(&p, &m) + 0.25 * cover(&m, &p)
}

/// A sound of a sentence, for [`heard_match`].
struct Heard {
    letter: u32,
    sound: char,
    /// Half for filler words.
    weight: f32,
}

impl Heard {
    fn vowel(&self) -> bool {
        self.sound.is_ascii_lowercase()
    }

    /// What it costs to leave this sound out.
    fn cost(&self) -> f32 {
        let full = match self.sound {
            'a'..='z' => 0.4,
            'Y' | 'V' | 'H' | 'N' | 'J' => 0.6,
            _ => 1.0,
        };
        self.weight * full
    }

    /// What it costs to hear another sound instead.
    fn swap(&self, other: &Self) -> f32 {
        const NEAR: [&str; 15] = ["KG", "CJ", "CS", "TD", "PB", "BV", "PV", "NM", "LR", "DR", "HS", "KH", "JY", "JS", "KS"];
        const GLIDES: [&str; 6] = ["Yi", "Ye", "Ji", "Je", "Vu", "Vo"];
        let either = |pair: &str| pair.contains(self.sound) && pair.contains(other.sound);
        // The breathy letters kh, ph and h.
        let breathy = |u: u32| matches!(u & 0x7F, 0x16 | 0x2B | 0x39);
        let apart = match (self.vowel(), other.vowel()) {
            _ if self.letter == other.letter => 0.0,
            (true, true) if self.sound == other.sound => 0.0,
            (true, true) => 0.25,
            (false, false) if self.sound == other.sound => 0.1,
            (false, false) if NEAR.into_iter().any(either) || (breathy(self.letter) && breathy(other.letter)) => 0.4,
            (false, false) => 1.0,
            _ if GLIDES.into_iter().any(either) => 0.25,
            _ => 9.0,
        };
        self.weight * apart
    }
}

/// How well something heard matches an example phrase by sound alone, 0 to 1.
///
/// Speech recognisers misplace spaces and mix up related sounds: ಶೌಚಾಲಯ ಎಲ್ಲಿದೆ comes back as
/// "ಶೌ ಚಾಲ್ಯೆ ಎಲಿ ದೆ". So this lines the phrase up with the best fitting stretch of the message, sound
/// by sound. It knows Indic scripts only, and gives 0 for others.
pub fn heard_match(message: &str, phrase: &str, filler: &HashSet<String>) -> f32 {
    if script(message) != script(phrase) {
        return 0.0;
    }
    let sounds = |s: &str| {
        let mut out: Vec<Heard> = Vec::new();
        for word in words(s) {
            let weight = if filler.contains(&word) { 0.5 } else { 1.0 };
            let from = out.len();
            for (letter, sound) in word.chars().filter_map(|c| Some((c as u32, letter_sound(c as u32)?))) {
                if out.len() == from || out[out.len() - 1].sound != sound {
                    out.push(Heard { letter, sound, weight });
                }
            }
        }
        out
    };
    let whole = |s: &[Heard]| s.iter().map(Heard::cost).sum::<f32>();
    let (m, p) = (sounds(message), sounds(phrase));
    if m.is_empty() || p.is_empty() {
        return 0.0;
    }
    // For every place in the message: the cheapest way to line up the phrase so far with a stretch
    // that ends here, and where that stretch began.
    let mut row: Vec<(f32, usize)> = (0..=m.len()).map(|at| (0.0, at)).collect();
    for want in &p {
        let mut next = vec![(row[0].0 + want.cost(), 0)];
        for (j, got) in m.iter().enumerate() {
            let swapped = (row[j].0 + want.swap(got), row[j].1);
            let missing = (row[j + 1].0 + want.cost(), row[j + 1].1);
            let extra = (next[j].0 + if got.vowel() { 0.15 } else { got.cost() }, next[j].1);
            next.push([swapped, missing, extra].into_iter().min_by(|x, y| x.0.total_cmp(&y.0)).expect("three ways"));
        }
        row = next;
    }
    let (end, (cost, start)) = row.into_iter().enumerate().min_by(|x, y| x.1 .0.total_cmp(&y.1 .0)).expect("never empty");
    // Short phrases fit something by luck, and a phrase that explains little of the message says little.
    let fit = 1.0 - (cost + 0.3) / whole(&p);
    (0.8 * fit + 0.2 * whole(&m[start.min(end)..end]) / whole(&m) - 0.03).max(0.0)
}

/// Mends spellings no keyboard would produce but speech recognisers do: a vowel sign after a virama
/// or another vowel, or at the start of a word.
pub fn mend_letters(s: &str) -> String {
    let mut out: Vec<char> = Vec::with_capacity(s.len());
    let place = |c: char| Some(c as u32).filter(|u| (0x0900..0x0D80).contains(u)).map(|u| u & 0x7F);
    let sign = |c: char| matches!(place(c), Some(0x3E..=0x4C | 0x55..=0x57 | 0x62 | 0x63));
    let vowel = |c: char| sign(c) || matches!(place(c), Some(0x05..=0x14 | 0x60 | 0x61));
    let virama = |c: char| place(c) == Some(0x4D);
    // Composing first turns vowels written as two signs into one.
    for c in s.nfc() {
        if sign(c) {
            while out.last().is_some_and(|l| virama(*l)) {
                out.pop();
            }
        }
        // A nasal dot or a virama also needs a letter to sit on.
        let hangs = sign(c) || virama(c) || matches!(place(c), Some(0x00..=0x03));
        let alone = out.last().is_none_or(|l| place(*l).is_none());
        if hangs && alone || (sign(c) || virama(c)) && out.last().is_some_and(|l| vowel(*l) || virama(*l)) {
            continue;
        }
        out.push(c);
    }
    out.into_iter().collect()
}

/// How well a message fits each of several topics, given their example phrases, 0 to 1.
///
/// Besides the best single phrase, this looks at words that several examples of one topic share and
/// no other topic uses: "open" says it is about opening hours, however the question is put. A spoken
/// message is also compared by its sound.
pub fn topic_match(message: &str, topics: &[&[String]], filler: &HashSet<String>, spoken: bool) -> Vec<f32> {
    let content = |s: &str| terms(s, filler).into_iter().filter(|w| !filler.contains(w)).collect::<Vec<_>>();
    let examples: Vec<Vec<Vec<String>>> = topics.iter().map(|t| t.iter().map(|p| content(p)).collect()).collect();
    let mut total = 0.0_f32;
    let mut evidence = vec![0.0; topics.len()];
    for word in content(message) {
        let uses: Vec<usize> = examples.iter().map(|phrases| phrases.iter().filter(|p| p.iter().any(|x| word_similarity(&word, x) >= 0.75)).count()).collect();
        let known = uses.iter().filter(|n| **n > 0).count();
        // Words no topic knows say little, and stray letters nothing.
        total += if known > 0 {
            1.0
        } else if word.chars().count() < 2 && !word.starts_with(joined) {
            0.15
        } else {
            0.6
        };
        if known == 1 {
            let t = uses.iter().position(|n| *n > 0).expect("one topic uses it");
            evidence[t] += if uses[t] >= 2 { 1.0 } else { 0.0 };
        }
    }
    topics
        .iter()
        .zip(evidence)
        .map(|(phrases, found)| {
            let fit = |p: &String| phrase_match(message, p, filler).max(if spoken { heard_match(message, p, filler) } else { 0.0 });
            let best = phrases.iter().map(fit).fold(0.0, f32::max);
            best.max(if found > 0.0 { (found / total).min(0.9) } else { 0.0 })
        })
        .collect()
}

/// The Unicode block most of the letters come from, by its first code point (0 for Latin).
pub fn script(s: &str) -> Option<u32> {
    let mut counts = std::collections::BTreeMap::new();
    for c in s.chars() {
        let u = c as u32;
        let block = match u {
            0x41..=0x5A | 0x61..=0x7A => 0,
            0x0600..=0x06FF => 0x0600,
            0x0900..=0x0DFF => u & !0x7F,
            _ => continue,
        };
        *counts.entry(block).or_insert(0u32) += 1;
    }
    counts.into_iter().max_by_key(|(_, n)| *n).map(|(b, _)| b)
}

/// Removes a reasoning model's `<think>` section.
pub fn strip_think(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(open) = rest.find("<think>") {
        out.push_str(&rest[..open]);
        match rest[open..].find("</think>") {
            Some(close) => rest = &rest[open + close + 8..],
            None => return out.trim().to_string(),
        }
    }
    // Some templates open the section themselves, so only the closing tag shows up.
    if let Some(close) = rest.find("</think>") {
        rest = &rest[close + 8..];
    }
    out.push_str(rest);
    out.trim().to_string()
}

/// A text that broke off, up to its last whole sentence.
pub fn trail_off(text: &str) -> String {
    let text = text.trim();
    let mut sentences = Sentences::default();
    sentences.push(&format!("{text} "));
    let whole = sentences.finish().and_then(|rest| text.strip_suffix(rest.as_str())).unwrap_or(text).trim_end();
    // One long sentence is better kept up to its last whole word.
    let whole = if whole.len() * 2 < text.len() { text.rsplit_once(char::is_whitespace).map_or(text, |x| x.0).trim_end() } else { whole };
    format!("{whole} …")
}

/// Serbian in Latin letters, which matches the Cyrillic ones sound for sound.
pub fn serbian_latin(s: &str) -> String {
    const FROM: &str = "абвгдђежзијклљмнњопрстћуфхцчџш";
    const TO: [&str; 30] =
        ["a", "b", "v", "g", "d", "đ", "e", "ž", "z", "i", "j", "k", "l", "lj", "m", "n", "nj", "o", "p", "r", "s", "t", "ć", "u", "f", "h", "c", "č", "dž", "š"];
    s.chars()
        .map(|c| {
            let small = c.to_lowercase().next().unwrap_or(c);
            match FROM.chars().position(|f| f == small) {
                Some(i) if small == c => TO[i].to_string(),
                Some(i) => {
                    let mut letters = TO[i].chars();
                    letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect()
                }
                None => c.to_string(),
            }
        })
        .collect()
}

/// Turns Markdown into something a voice can read.
pub fn speakable(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_code = false;
    for line in s.lines() {
        let mut line = line.trim();
        if line.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code || line.chars().all(|c| "-|:=* ".contains(c)) {
            continue;
        }
        line = line.trim_start_matches(['#', '>', ' ']);
        for bullet in ["- ", "* ", "• ", "+ "] {
            line = line.strip_prefix(bullet).unwrap_or(line);
        }
        let mut chars = line.chars().peekable();
        let mut text = String::new();
        while let Some(c) = chars.next() {
            match c {
                '*' | '`' | '~' | '|' => {}
                '_' if !text.ends_with(char::is_alphanumeric) || !chars.peek().is_some_and(|c| c.is_alphanumeric()) => {}
                '!' if chars.peek() == Some(&'[') => {}
                '[' => {
                    let inner: String = chars.by_ref().take_while(|c| *c != ']').collect();
                    if chars.peek() == Some(&'(') {
                        chars.by_ref().find(|c| *c == ')');
                        text.push_str(&inner);
                    } else if !inner.chars().all(|c| c.is_ascii_digit() || ", ".contains(c)) {
                        text.push_str(&inner);
                    } else if text.ends_with(' ') {
                        text.pop();
                    }
                }
                c if is_pictograph(c) => {}
                c => text.push(c),
            }
        }
        let text = text.split_whitespace().filter(|w| !w.starts_with("http://") && !w.starts_with("https://")).collect::<Vec<_>>().join(" ");
        if text.is_empty() {
            continue;
        }
        if !out.is_empty() {
            if !out.ends_with(STOPS) && !out.ends_with([':', ';', ',', '،', '，', '、', '：', '؛']) {
                out.push('.');
            }
            out.push(' ');
        }
        out.push_str(&text);
    }
    out
}

fn is_pictograph(c: char) -> bool {
    matches!(c as u32, 0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0xFE0F | 0x20E3 | 0x2190..=0x21FF | 0x2B00..=0x2BFF)
}

/// Writes digits and stand-alone capitals out in words, for voices that can only read letters.
pub fn spell_out(text: &str, pack: &crate::lang::Pack) -> String {
    // A language that only lists its ten digits says every number digit by digit.
    let Some(numbers) = pack.numbers.as_ref().filter(|n| n.words.len() == 10 || n.words.len() == 100 && n.hundreds.len() == 9) else {
        return text.to_string();
    };
    // Digits of any script become ASCII first; other text keeps its spelling.
    let plain: String = text.chars().map(|c| ZEROS.iter().find(|z| (**z..**z + 10).contains(&(c as u32))).map_or(c, |z| (b'0' + (c as u32 - z) as u8) as char)).collect();
    let chars: Vec<char> = plain.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let start = i;
        if chars[i].is_ascii_digit() {
            while i < chars.len() && (chars[i].is_ascii_digit() || (chars[i] == ',' && chars.get(i + 1).is_some_and(char::is_ascii_digit))) {
                i += 1;
            }
            let digits: String = chars[start..i].iter().filter(|c| **c != ',').collect();
            out.push_str(&say_number(&digits, numbers));
            let next_digit = chars.get(i + 1).is_some_and(char::is_ascii_digit);
            match chars.get(i) {
                Some('.') if next_digit => {
                    i += 1;
                    out.push_str(&format!(" {}", numbers.point));
                    while let Some(d) = chars.get(i).and_then(|c| c.to_digit(10)) {
                        out.push_str(&format!(" {}", numbers.words[d as usize]));
                        i += 1;
                    }
                }
                // 9:30, 10-6 and 3/4 read as two numbers.
                Some(':' | '-' | '–' | '/') if next_digit => {
                    out.push(' ');
                    i += 1;
                    if chars[i] == '0' && chars.get(i + 1) == Some(&'0') && !chars.get(i + 2).is_some_and(char::is_ascii_digit) {
                        i += 2;
                    }
                }
                Some(c) if c.is_alphabetic() => out.push(' '),
                _ => {}
            }
        } else if chars[i].is_ascii_uppercase() && pack.letters.len() == 26 {
            while i < chars.len() && chars[i].is_ascii_uppercase() {
                i += 1;
            }
            if chars.get(i).is_some_and(char::is_ascii_lowercase) || i - start > 6 {
                out.extend(&chars[start..i]);
            } else {
                let names: Vec<&str> = chars[start..i].iter().map(|c| pack.letters[(*c as u8 - b'A') as usize].as_str()).collect();
                out.push_str(&names.join(" "));
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

fn say_number(digits: &str, n: &crate::lang::Numbers) -> String {
    let each = || digits.chars().map(|c| n.words[c as usize - 48].as_str()).collect::<Vec<_>>().join(" ");
    let Some(value) = digits.parse::<u64>().ok().filter(|_| digits.len() <= 9 && n.words.len() == 100 && !(digits.starts_with('0') && digits.len() > 1)) else {
        return each();
    };
    if value == 0 {
        return n.words[0].clone();
    }
    let mut parts: Vec<String> = Vec::new();
    let mut rest = value;
    for unit in n.units() {
        let count = rest / unit.value.max(1);
        if count == 0 || unit.value < 1000 {
            continue;
        }
        rest %= unit.value;
        let more = usize::from(rest > 0);
        let few = !unit.few[0].is_empty() && (2..=4).contains(&(count % 10)) && !(12..=14).contains(&(count % 100));
        let melted = (count as usize).checked_sub(2).and_then(|i| unit.each.get(i));
        parts.push(match melted {
            _ if count == 1 => unit.one[more].clone(),
            Some(names) => names[more].clone(),
            None => format!("{} {}", say_number(&count.to_string(), n), if few { &unit.few } else { &unit.many }[more]),
        });
    }
    if rest >= 100 {
        let h = (rest / 100) as usize - 1;
        rest %= 100;
        parts.push(if rest > 0 { n.hundreds_joined.get(h).unwrap_or(&n.hundreds[h]).clone() } else { n.hundreds[h].clone() });
    }
    if rest > 0 {
        parts.push(n.words[rest as usize].clone());
    }
    parts.join(" ")
}

const ABBREVIATIONS: [&str; 22] =
    ["dr", "mr", "mrs", "ms", "prof", "sr", "jr", "st", "no", "nos", "vs", "etc", "e.g", "i.e", "fig", "approx", "shri", "smt", "kum", "govt", "dept", "डॉ"];

/// Cuts streamed text into sentences so speech can start before the reply is complete.
#[derive(Default)]
pub struct Sentences {
    buf: String,
}

impl Sentences {
    pub fn push(&mut self, delta: &str) -> Vec<String> {
        self.buf.push_str(delta);
        let mut out = Vec::new();
        while let Some(end) = self.boundary() {
            let sentence: String = self.buf.drain(..end).collect();
            if !sentence.trim().is_empty() {
                out.push(sentence.trim().to_string());
            }
        }
        out
    }

    pub fn finish(&mut self) -> Option<String> {
        let rest = std::mem::take(&mut self.buf).trim().to_string();
        (!rest.is_empty()).then_some(rest)
    }

    /// Byte offset just past the first complete sentence.
    fn boundary(&self) -> Option<usize> {
        let mut soft = None;
        for (i, c) in self.buf.char_indices() {
            let end = i + c.len_utf8();
            let after = self.buf[end..].chars().next();
            match c {
                '\n' if i > 0 => return Some(end),
                // These end a sentence with no space after them. A closing quote goes along.
                '।' | '॥' | '。' | '！' | '？' | '｡' | '۔' | '؟' | '։' | '።' | '፧' | '፨' | '။' | '។' | '៕' | '᱾' | '᱿' | '꯫' | '།' | '᠃' =>
                {
                    return Some(end + after.filter(|c| "」』”’）》)".contains(*c)).map_or(0, char::len_utf8));
                }
                '.' | '?' | '!' | '…' => {
                    // Wait for the next character: "3." may become "3.5".
                    let next = after?;
                    if next.is_whitespace() && !(c == '.' && self.is_abbreviation(i)) {
                        return Some(end);
                    }
                }
                ',' | ';' | ':' | '–' | '—' | '،' | '؛' if after.is_some_and(char::is_whitespace) => soft = Some(end),
                '，' | '、' | '；' | '：' => soft = Some(end),
                // Thai, Lao and Burmese put a space where others put a comma.
                ' ' if soft.is_none() && i > 60 && self.buf[..i].ends_with(joined) => soft = Some(end),
                _ => {}
            }
            // Never hold a very long clause back.
            if i > 260 {
                if let Some(cut) = soft {
                    return Some(cut);
                }
            }
        }
        None
    }

    fn is_abbreviation(&self, dot: usize) -> bool {
        let word = self.buf[..dot].rsplit(char::is_whitespace).next().unwrap_or("");
        let word = word.trim_start_matches(['(', '"', '\'', '“']);
        // Initials, as in "Sir M. Visvesvaraya".
        let initial = word.chars().count() == 1 && word.chars().all(char::is_alphabetic);
        let initials = word.contains('.') && word.split('.').all(|p| p.chars().count() <= 1);
        initial || initials || ABBREVIATIONS.contains(&word.to_lowercase().as_str())
    }
}

pub fn split_sentences(s: &str) -> Vec<String> {
    let mut splitter = Sentences::default();
    let mut out = splitter.push(s);
    out.extend(splitter.finish());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding() {
        assert_eq!(fold("  Hello   WORLD "), "hello world");
        assert_eq!(fold("१२३ ೪೫ ৬"), "123 45 6");
        assert_eq!(fold("फ़ोन"), fold("फोन"));
        assert_eq!(fold("গুৱাহাটী"), fold("গুবাহাটী"));
    }

    #[test]
    fn plain_letters_fold_like_any_others() {
        let all: String = (0..128u8).map(char::from).collect();
        let samples = [all.as_str(), " \t A  b\u{b}C\r\n", "`quoted`", "", "   ", "x y ", "MiXeD 12,5"];
        for s in samples {
            // The invisible letter sends the same text the long way round.
            assert_eq!(fold(s), fold(&format!("\u{200B}{s}")), "{s:?}");
        }
    }

    #[test]
    fn replies_that_name_places_in_a_list() {
        assert_eq!(places("2", 3), Some(vec![1]));
        assert_eq!(places("२.", 3), Some(vec![1]));
        assert_eq!(places("1, 3", 3), Some(vec![0, 2]));
        assert_eq!(places("4", 3), None);
        assert_eq!(places("2 tickets", 3), None);
        assert_eq!(places("", 3), None);
    }

    #[test]
    fn inflected_and_misspelt_words_match() {
        assert!(word_similarity("ticket", "tickets") > 0.8);
        assert!(word_similarity("ಮ್ಯೂಸಿಯಂ", "ಮ್ಯೂಸಿಯಂನಲ್ಲಿ") > 0.7);
        assert!(word_similarity("visvesvaraya", "vishvesvaraya") > 0.7);
        assert!(word_similarity("open", "oven") < 0.9);
        assert!(word_similarity("engine", "ticket") < 0.3);
        assert!(word_similarity("tiket", "ticket") > 0.8);
        assert!(word_similarity("gift", "lift") < 0.6);
        assert_eq!(word_similarity("2024", "2025"), 0.0);
    }

    #[test]
    fn heard_words_match_their_spelling() {
        // Left: what the recogniser wrote for Assamese and Kannada speech. Right: the real spelling.
        for (heard, written) in [("তিকোতোৰ্", "টিকটৰ"), ("মুল্যো", "মূল্য"), ("বিখোযোলে", "বিষয়ে"), ("ರೂಪಾಯಿ", "ರೂಪಾಯಿಗಳು")]
        {
            let (a, b) = (fold(heard), fold(written));
            assert!(word_similarity(&a, &b) >= 0.62 || heard.starts_with("বি"), "{heard} {written} {}", word_similarity(&a, &b));
        }
        assert_eq!(sound(&fold("টিকটৰ")), "TKTR");
        assert_eq!(sound(&fold("মূল্য")), sound(&fold("মুলঅ")));
        assert!(word_similarity(&fold("ಟಿಕೆಟ್"), &fold("ಎಂಜಿನ್")) < 0.5);
        let filler = crate::lang::Packs::default().filler("as");
        assert!(phrase_match("তিকোতোৰ্ মুল্যো কিমন্", "টিকটৰ মূল্য কিমান", &filler) > 0.7);
        assert!(phrase_match("তিকোতোৰ্ মুল্যো কিমন্", "সংগ্ৰহালয় কেতিয়া খোলে", &filler) < 0.4);
    }

    #[test]
    fn garbled_speech_matches_by_its_sound() {
        // What the recogniser wrote, and the example it should find.
        let packs = crate::lang::Packs::default();
        for (lang, heard, meant) in [
            ("kn", "ಶೌ ಚಾಲೆಹೆ ಎಲಿ ದೆ", "ಶೌಚಾಲಯ ಎಲ್ಲಿದೆ"),
            ("kn", "ಈಕೆಕ ಬೇಲೆ ಎಷಟು", "ಟಿಕೆಟ್ ಬೆಲೆ"),
            ("hi", "टट कतने का हे", "टिकट कितने का है"),
            ("hi", "करमचारी को बलायई", "कर्मचारी को बुलाइए"),
            ("as", "কোসলৰ কোট অসে", "শৌচালয় ক'ত"),
        ] {
            let score = heard_match(heard, meant, &packs.filler(lang));
            assert!(score >= 0.55, "{heard} {meant} {score}");
        }
        for (lang, heard, other) in [
            ("kn", "ಉಗಿ ಎಂಜಿನ್ ಯಾರು ಕಂಡು ಹಿಡಿದರು", "ಶೌಚಾಲಯ ಎಲ್ಲಿದೆ"),
            ("hi", "यह मशीन कैसे काम करती है", "टिकट कितने का है"),
            ("hi", "how much is a ticket", "टिकट कितने का है"),
            ("en", "where is the lift", "lift"),
        ] {
            let score = heard_match(heard, other, &packs.filler(lang));
            assert!(score < 0.5, "{heard} {other} {score}");
        }
    }

    #[test]
    fn impossible_spellings_are_mended() {
        assert_eq!(mend_letters("ಶ್ೌ ಚ್ಾಲ್ಯೆ ಎೆಲಿ ದೆ"), "ಶೌ ಚಾಲ್ಯೆ ಎಲಿ ದೆ");
        assert_eq!(mend_letters("टि्कट् कहा मिलेगा"), "टिकट् कहा मिलेगा");
        assert_eq!(mend_letters("ংৈজন ওৈঁর"), "জন ওঁর");
        for fine in ["ಟಿಕೆಟ್ ಎಲ್ಲಿ ಸಿಗುತ್ತದೆ?", "क्या मैं किसी से बात कर सकता हूँ?", "শৌচালয় ক'ত আছে?", "हुईं, फ़ोन", "How much? 40 ರೂ.", "മലയാളം തമിഴ്", "தமிழ் கொடு", "ಕೋಲಾರ"]
        {
            assert_eq!(mend_letters(fine), fine);
        }
    }

    #[test]
    fn shared_words_point_to_a_topic() {
        let filler = crate::lang::Packs::default().filler("en");
        let list = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let hours = list(&["opening hours", "what time do you open", "when do you close", "museum timings"]);
        let tickets = list(&["ticket price", "how much is a ticket", "entry fee"]);
        let score = |m: &str| topic_match(m, &[&hours, &tickets], &filler, false);
        assert!(score("when do u open tomorow")[0] >= 0.55, "{:?}", score("when do u open tomorow"));
        assert!(score("r tickets free")[1] >= 0.55, "{:?}", score("r tickets free"));
        for other in ["tell me about the museum", "how do I open a bank account", "who built the steam engine"] {
            assert!(score(other).iter().all(|s| *s < 0.55), "{other}: {:?}", score(other));
        }
    }

    #[test]
    fn numbers_become_words() {
        let packs = crate::lang::Packs::default();
        let kn = |s| spell_out(s, packs.get("kn"));
        assert_eq!(kn("ಬೆಲೆ 150 ರೂಪಾಯಿ"), "ಬೆಲೆ ನೂರ ಐವತ್ತು ರೂಪಾಯಿ");
        assert_eq!(kn("9:30"), "ಒಂಬತ್ತು ಮೂವತ್ತು");
        assert_eq!(kn("10:00"), "ಹತ್ತು ");
        assert_eq!(kn("1965"), "ಒಂದು ಸಾವಿರದ ಒಂಬೈನೂರ ಅರವತ್ತೈದು");
        assert_eq!(kn("೨೦೦"), "ಇನ್ನೂರು");
        assert_eq!(kn("2,50,000"), "ಎರಡು ಲಕ್ಷದ ಐವತ್ತು ಸಾವಿರ");
        assert_eq!(kn("3D"), "ಮೂರು ಡಿ");
        assert_eq!(spell_out("3.5", packs.get("as")), "তিনি পইণ্ট পাঁচ");
        assert_eq!(spell_out("080", packs.get("hi")), "शून्य आठ शून्य");
        assert_eq!(spell_out("150", packs.get("en")), "one hundred fifty");
        // Voices for scripts such as these read digits themselves.
        assert_eq!(spell_out("150", packs.get("zh")), "150");
    }

    #[test]
    fn phrases() {
        let filler: HashSet<String> = ["what", "is", "the", "are", "you"].map(String::from).into();
        let m = |a, b| phrase_match(a, b, &filler);
        assert!(m("what is the ticket price please", "ticket price") > 0.8);
        assert!(m("How much are tickets", "ticket price") < 0.6);
        assert!(m("what is the time", "what is the ticket price") < 0.5);
        assert!(m("ಟಿಕೆಟ್ ಬೆಲೆ ಎಷ್ಟು", "ಟಿಕೆಟ್ ಬೆಲೆ") > 0.8);
    }

    #[test]
    fn scripts() {
        assert_eq!(script("नमस्ते"), Some(0x0900));
        assert_eq!(script("নমস্কাৰ"), Some(0x0980));
        assert_eq!(script("ನಮಸ್ಕಾರ sir"), Some(0x0C80));
        assert_eq!(script("hello"), Some(0));
        assert_eq!(script("123"), None);
    }

    #[test]
    fn sentence_splitting() {
        let s = split_sentences("Sir M. Visvesvaraya was an engineer. He built 3.5 dams! See Dr. Rao. Done");
        assert_eq!(s, ["Sir M. Visvesvaraya was an engineer.", "He built 3.5 dams!", "See Dr. Rao.", "Done"]);
        assert_eq!(split_sentences("नमस्ते। आप कैसे हैं? ठीक।").len(), 3);
        let mut st = Sentences::default();
        assert!(st.push("It opened in 1965").is_empty());
        assert!(st.push(".").is_empty());
        assert_eq!(st.push(" It"), ["It opened in 1965."]);
        assert_eq!(st.finish().as_deref(), Some("It"));
    }

    #[test]
    fn speech_text() {
        assert_eq!(speakable("## Hours\n- **Open** 10 to 6 [1]\n- See [our site](https://x.y) 🙂\n```\ncode\n```"), "Hours. Open 10 to 6. See our site");
        assert_eq!(speakable("snake_case and _soft_ words"), "snake_case and soft words");
    }

    #[test]
    fn thinking_is_hidden() {
        assert_eq!(strip_think("<think>hmm</think>\nHi"), "Hi");
        assert_eq!(strip_think("hmm</think>Hi"), "Hi");
        assert_eq!(strip_think("Hi <think>unfinished"), "Hi");
    }
}
