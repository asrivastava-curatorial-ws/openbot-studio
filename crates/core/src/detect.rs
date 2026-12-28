//! Which language a message is written in, out of the few it could be.

use crate::lang::{Pack, Packs};
use crate::text::words;
use std::collections::HashSet;

/// Letters of each writing system, by ISO 15924 code.
const SCRIPTS: [(u32, u32, &str); 62] = [
    (0x41, 0x5A, "Latn"),
    (0x61, 0x7A, "Latn"),
    (0xC0, 0x24F, "Latn"),
    (0x250, 0x2AF, "Latn"),
    (0x1E00, 0x1EFF, "Latn"),
    (0x370, 0x3FF, "Grek"),
    (0x1F00, 0x1FFF, "Grek"),
    (0x400, 0x52F, "Cyrl"),
    (0x530, 0x58F, "Armn"),
    (0x590, 0x5FF, "Hebr"),
    (0x600, 0x6FF, "Arab"),
    (0x700, 0x74F, "Syrc"),
    (0x750, 0x77F, "Arab"),
    (0x780, 0x7BF, "Thaa"),
    (0x7C0, 0x7FF, "Nkoo"),
    (0x8A0, 0x8FF, "Arab"),
    (0x900, 0x97F, "Deva"),
    (0x980, 0x9FF, "Beng"),
    (0xA00, 0xA7F, "Guru"),
    (0xA80, 0xAFF, "Gujr"),
    (0xB00, 0xB7F, "Orya"),
    (0xB80, 0xBFF, "Taml"),
    (0xC00, 0xC7F, "Telu"),
    (0xC80, 0xCFF, "Knda"),
    (0xD00, 0xD7F, "Mlym"),
    (0xD80, 0xDFF, "Sinh"),
    (0xE00, 0xE7F, "Thai"),
    (0xE80, 0xEFF, "Laoo"),
    (0xF00, 0xFFF, "Tibt"),
    (0x1000, 0x109F, "Mymr"),
    (0x10A0, 0x10FF, "Geor"),
    (0x1100, 0x11FF, "Kore"),
    (0x1200, 0x139F, "Ethi"),
    (0x13A0, 0x13FF, "Cher"),
    (0x1400, 0x167F, "Cans"),
    (0x1780, 0x17FF, "Khmr"),
    (0x1800, 0x18AF, "Mong"),
    (0x1B00, 0x1B7F, "Bali"),
    (0x1B80, 0x1BBF, "Sund"),
    (0x1C50, 0x1C7F, "Olck"),
    (0x1C90, 0x1CBF, "Geor"),
    (0x2D30, 0x2D7F, "Tfng"),
    (0x3040, 0x30FF, "Jpan"),
    (0x3130, 0x318F, "Kore"),
    (0x3400, 0x9FFF, "Hani"),
    (0xA000, 0xA4CF, "Yiii"),
    (0xA4D0, 0xA4FF, "Lisu"),
    (0xA500, 0xA63F, "Vaii"),
    (0xA980, 0xA9DF, "Java"),
    (0xAAE0, 0xAAFF, "Mtei"),
    (0xABC0, 0xABFF, "Mtei"),
    (0xAC00, 0xD7AF, "Kore"),
    (0xF900, 0xFAFF, "Hani"),
    (0xFB1D, 0xFB4F, "Hebr"),
    (0xFB50, 0xFDFF, "Arab"),
    (0xFE70, 0xFEFF, "Arab"),
    (0x11100, 0x1114F, "Cakm"),
    (0x11180, 0x111DF, "Shrd"),
    (0x11300, 0x1137F, "Gran"),
    (0x11600, 0x1165F, "Modi"),
    (0x1E900, 0x1E95F, "Adlm"),
    (0x20000, 0x2FA1F, "Hani"),
];

/// Languages the statistical model knows, with their ISO 639-3 codes.
const MODELLED: [(&str, &str); 72] = [
    ("af", "afr"),
    ("ak", "aka"),
    ("am", "amh"),
    ("ar", "ara"),
    ("az", "aze"),
    ("be", "bel"),
    ("bn", "ben"),
    ("bg", "bul"),
    ("ca", "cat"),
    ("cs", "ces"),
    ("zh", "cmn"),
    ("cy", "cym"),
    ("da", "dan"),
    ("de", "deu"),
    ("el", "ell"),
    ("en", "eng"),
    ("eo", "epo"),
    ("et", "est"),
    ("fi", "fin"),
    ("fr", "fra"),
    ("gu", "guj"),
    ("he", "heb"),
    ("hi", "hin"),
    ("hr", "hrv"),
    ("hu", "hun"),
    ("hy", "hye"),
    ("id", "ind"),
    ("it", "ita"),
    ("jv", "jav"),
    ("ja", "jpn"),
    ("kn", "kan"),
    ("ka", "kat"),
    ("km", "khm"),
    ("ko", "kor"),
    ("la", "lat"),
    ("lv", "lav"),
    ("lt", "lit"),
    ("ml", "mal"),
    ("mr", "mar"),
    ("mk", "mkd"),
    ("my", "mya"),
    ("ne", "nep"),
    ("nl", "nld"),
    ("nb", "nob"),
    ("no", "nob"),
    ("or", "ori"),
    ("pa", "pan"),
    ("fa", "pes"),
    ("pl", "pol"),
    ("pt", "por"),
    ("ro", "ron"),
    ("ru", "rus"),
    ("si", "sin"),
    ("sk", "slk"),
    ("sl", "slv"),
    ("sn", "sna"),
    ("es", "spa"),
    ("sr", "srp"),
    ("sv", "swe"),
    ("ta", "tam"),
    ("te", "tel"),
    ("tl", "tgl"),
    ("fil", "tgl"),
    ("th", "tha"),
    ("tk", "tuk"),
    ("tr", "tur"),
    ("uk", "ukr"),
    ("ur", "urd"),
    ("uz", "uzb"),
    ("vi", "vie"),
    ("yi", "yid"),
    ("zu", "zul"),
];

/// Our code for a language the model names, and the other way round.
pub fn from_iso3(iso3: &str) -> Option<&'static str> {
    MODELLED.iter().find(|x| x.1 == iso3).map(|x| x.0)
}

fn iso3(code: &str) -> &str {
    let base = code.split(['-', '_']).next().unwrap_or(code);
    MODELLED.iter().find(|x| x.0 == base).map_or(base, |x| x.1)
}

/// The writing system most of a text is in. Chinese characters count as Japanese beside kana.
pub fn script(text: &str) -> Option<&'static str> {
    let mut counts: Vec<(&'static str, usize)> = Vec::new();
    for c in text.chars().filter(|c| c.is_alphabetic()) {
        let u = c as u32;
        let Some((.., name)) = SCRIPTS.iter().find(|(a, b, _)| (*a..=*b).contains(&u)) else { continue };
        match counts.iter_mut().find(|(n, _)| n == name) {
            Some(x) => x.1 += 1,
            None => counts.push((name, 1)),
        }
    }
    if counts.iter().any(|(n, _)| *n == "Jpan") {
        return Some("Jpan");
    }
    counts.into_iter().max_by_key(|(_, n)| *n).map(|(n, _)| n)
}

/// Whether a letter belongs to a writing system, given by its ISO 15924 code.
pub fn belongs(c: char, script: &str) -> bool {
    let u = c as u32;
    let own = |name: &str| SCRIPTS.iter().any(|(a, b, n)| *n == name && (*a..=*b).contains(&u));
    match script {
        "Hans" | "Hant" | "Hani" => own("Hani"),
        "Jpan" => own("Jpan") || own("Hani"),
        "Kore" | "Hang" => own("Kore") || own("Hani"),
        "Aran" => own("Arab"),
        // Marks that sit on Latin and Cyrillic letters, and the letters that look like apostrophes.
        "Latn" | "Cyrl" => own(script) || matches!(u, 0x2B0..=0x36F),
        _ => own(script),
    }
}

/// Whether a language is written in a script, as [`script`] names it.
fn writes(pack: &Pack, script: &str) -> bool {
    let theirs = if pack.script.is_empty() { self::script(&pack.native).unwrap_or("Latn") } else { pack.script.as_str() };
    match theirs {
        "Hans" | "Hant" | "Hani" => script == "Hani",
        "Jpan" => matches!(script, "Jpan" | "Hani"),
        "Kore" | "Hang" => matches!(script, "Kore" | "Hani"),
        "Aran" => script == "Arab",
        s => s == script,
    }
}

/// Picks the language a message is in from `candidates`. Nothing when it could as well be `current`.
pub fn language<'a>(text: &str, candidates: &[&'a str], current: &str, packs: &Packs) -> Option<&'a str> {
    let script = script(text)?;
    let same: Vec<(&'a str, &Pack)> = candidates.iter().filter_map(|c| Some((*c, packs.find(c)?))).filter(|(_, p)| writes(p, script)).collect();
    if let [(code, _)] = same[..] {
        // A lone letter is more likely a slip or a symbol.
        return (text.chars().filter(|c| c.is_alphabetic()).count() > 1).then_some(code);
    }
    let said = words(text);
    let letters: HashSet<char> = text.chars().flat_map(char::to_lowercase).filter(|c| c.is_alphabetic() && !c.is_ascii()).collect();
    let guess = guess(text);
    let score = |code: &str, p: &Pack| {
        let lists = [&p.filler, &p.yes, &p.no, &p.exit];
        let known: HashSet<String> = lists.into_iter().flatten().chain(p.strings.values()).flat_map(|w| words(w)).collect();
        let familiar = said.iter().filter(|w| known.contains(*w)).count() as f32;
        // Letters the language doesn't have speak against it.
        let foreign = if p.alphabet.is_empty() && p.dates.is_none() { 0 } else { letters.iter().filter(|c| !p.alphabet.contains(**c)).count() } as f32;
        let model = guess.as_ref().map_or(0.0, |(g, sure)| if iso3(code) == *g { 2.0 * sure } else { 0.0 });
        familiar - 1.5 * foreign + model
    };
    let mut scored: Vec<(&'a str, f32)> = same.iter().map(|(c, p)| (*c, score(c, p))).collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (best, high) = *scored.first()?;
    let mine = scored.iter().find(|(c, _)| *c == current).map(|x| x.1);
    match mine {
        Some(mine) => (best != current && high >= mine + 1.4 && high > 0.9).then_some(best),
        // The conversation's own language isn't written this way, so take the likeliest.
        None => Some(best),
    }
}

/// What a statistical model makes of a text: an ISO 639-3 code and how sure it is, 0 to 1.
#[cfg(feature = "detect")]
pub fn guess(text: &str) -> Option<(&'static str, f32)> {
    let info = whatlang::detect(text)?;
    Some((info.lang().code(), info.confidence() as f32))
}

#[cfg(not(feature = "detect"))]
pub fn guess(_: &str) -> Option<(&'static str, f32)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_scripts_apart() {
        for (text, name) in [
            ("Where is it?", "Latn"),
            ("टिकट कितने का है", "Deva"),
            ("ಶೌಚಾಲಯ ಎಲ್ಲಿದೆ", "Knda"),
            ("ਟਿਕਟ ਕਿੰਨੇ ਦੀ ਹੈ", "Guru"),
            ("トイレはどこですか", "Jpan"),
            ("厕所在哪里", "Hani"),
            ("화장실이 어디예요", "Kore"),
            ("أين المتحف", "Arab"),
            ("ᱡᱚᱦᱟᱨ", "Olck"),
            ("ꯍꯥꯌ ꯆꯠꯂꯨ", "Mtei"),
        ] {
            assert_eq!(script(text), Some(name), "{text}");
        }
        assert_eq!(script("12:30 !"), None);
    }

    #[test]
    fn picks_among_the_bots_languages() {
        let packs = Packs::default();
        let ours = ["en", "hi", "kn", "as"];
        assert_eq!(language("ಟಿಕೆಟ್ ಬೆಲೆ ಎಷ್ಟು", &ours, "en", &packs), Some("kn"));
        assert_eq!(language("how much is a ticket", &ours, "hi", &packs), Some("en"));
        assert_eq!(language("how much is a ticket", &ours, "en", &packs), Some("en"));
        assert_eq!(language("75", &ours, "hi", &packs), None);
        assert_eq!(language("ok", &["hi", "kn"], "hi", &packs), None);
    }
}
