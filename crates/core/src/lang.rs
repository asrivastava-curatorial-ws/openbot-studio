//! Language packs: the words the bot itself says, and those for yes, no, hello, thanks and goodbye.
//! Each ships as a JSON file in `crates/core/lang`; any other language is a file of the same shape.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Pack {
    pub code: String,
    /// English name, also used when telling the model which language to reply in.
    pub name: String,
    pub native: String,
    /// The writing system, as in ISO 15924: `Deva`, `Latn`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub script: String,
    pub rtl: bool,
    /// The phrases were translated by a machine and no native speaker has checked them yet.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub draft: bool,
    /// Its letters beyond a to z, in lower case. They help tell languages apart.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub alphabet: String,
    pub strings: BTreeMap<String, String>,
    pub yes: Vec<String>,
    pub no: Vec<String>,
    pub exit: Vec<String>,
    pub greet: Vec<String>,
    pub thank: Vec<String>,
    pub filler: Vec<String>,
    /// How to say digits, for voices that only know letters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub numbers: Option<Numbers>,
    /// How to say A to Z.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub letters: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dates: Option<Dates>,
}

/// How dates are named and written.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Dates {
    /// January to December, in full and shortened.
    pub months: Vec<String>,
    pub short: Vec<String>,
    /// Monday to Sunday.
    pub days: Vec<String>,
    /// Words for yesterday, today, tomorrow and the day after. Empty where a language has none.
    pub near: Vec<String>,
    /// Words for day, week, month and year.
    pub units: Vec<String>,
    /// How the parts are ordered in 25/12/2026: `dmy`, `mdy` or `ymd`.
    pub order: String,
    /// How a date is read out: `{d} {month} {y}`.
    pub long: String,
    /// Words that put a time before or after noon.
    pub am: Vec<String>,
    pub pm: Vec<String>,
    /// Words that stand beside an hour, such as "o'clock".
    pub clock: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Numbers {
    /// 0 to 99.
    pub words: Vec<String>,
    /// 100 to 900, alone and with more to follow.
    pub hundreds: Vec<String>,
    pub hundreds_joined: Vec<String>,
    /// Units above a hundred, largest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scales: Vec<Scale>,
    /// The same, as language files of version 0.1 have them.
    #[serde(skip_serializing_if = "blank")]
    pub crore: [String; 2],
    #[serde(skip_serializing_if = "blank")]
    pub lakh: [String; 2],
    #[serde(skip_serializing_if = "blank")]
    pub thousand: [String; 2],
    pub point: String,
    /// Other words with a value: `["million", 1000000]`, `["ढाई", 2.5]`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<(String, f64)>,
    /// First, second and so on, for days of the month and for choosing from a list. The last is -1.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub nth: Vec<(String, f64)>,
    /// Words that change the number after them: `["साढ़े", 0.5]`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub plus: Vec<(String, f64)>,
}

fn blank(names: &[String; 2]) -> bool {
    names.iter().all(String::is_empty)
}

/// How a unit such as a thousand is said: alone, and with more to follow.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Scale {
    pub value: u64,
    /// One of them: "tausend", "mil", "এক হাজার".
    pub one: [String; 2],
    /// After counts that end in 2, 3 or 4, where that differs: "tysiące" beside "tysięcy".
    #[serde(skip_serializing_if = "blank")]
    pub few: [String; 2],
    /// After any other count.
    pub many: [String; 2],
    /// Counts from 2 to 99 that melt into the unit: "இரண்டாயிரம்".
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub each: Vec<[String; 2]>,
}

impl Numbers {
    /// The units above a hundred, wherever the file keeps them.
    pub fn units(&self) -> Vec<Scale> {
        if !self.scales.is_empty() {
            return self.scales.clone();
        }
        let one = self.words.get(1).cloned().unwrap_or_default();
        let old = [(10_000_000, &self.crore), (100_000, &self.lakh), (1000, &self.thousand)];
        old.into_iter()
            .filter(|(_, names)| !blank(names))
            .map(|(value, names)| Scale { value, one: names.clone().map(|n| format!("{one} {n}")), many: names.clone(), ..Default::default() })
            .collect()
    }
}

#[derive(Clone, Debug)]
pub struct Packs(BTreeMap<String, Pack>);

/// The language files, joined by `build.rs`.
fn builtin() -> &'static BTreeMap<String, Pack> {
    static PACKS: OnceLock<BTreeMap<String, Pack>> = OnceLock::new();
    PACKS.get_or_init(|| {
        let packs: Vec<Pack> = serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/languages.json"))).expect("the language files");
        packs.into_iter().map(|p| (p.code.clone(), p)).collect()
    })
}

impl Default for Packs {
    fn default() -> Self {
        Packs(builtin().clone())
    }
}

/// Other codes the same languages go by: older ones, and those that name a country instead of a script.
fn alias(code: &str) -> Option<&'static str> {
    Some(match code.to_ascii_lowercase().replace('_', "-").as_str() {
        "zh-tw" | "zh-hk" | "zh-mo" | "zh-hant" | "cmn-hant" | "zh-hant-tw" | "zh-hant-hk" => "zh-Hant",
        "zh-cn" | "zh-sg" | "zh-hans" | "cmn" | "cmn-hans" | "cn" => "zh",
        "zh-yue" | "yue-hk" | "yue-hant" => "yue",
        "no" | "nn" | "no-no" | "nn-no" => "nb",
        "tl" | "tl-ph" | "tgl" => "fil",
        "iw" => "he",
        "in" => "id",
        "gom" => "kok",
        "npi" => "ne",
        "ory" => "or",
        "kmr" => "ku",
        "pes" | "prs" => "fa",
        "mo" => "ro",
        _ => return None,
    })
}

impl Packs {
    pub fn is_builtin(code: &str) -> bool {
        builtin().contains_key(code)
    }

    /// A pack as it came with the app, whatever was changed since.
    pub fn original(code: &str) -> Option<&'static Pack> {
        builtin().get(code)
    }

    /// Whether a few folded words are a greeting or thanks in any language: "hello" or "welcome".
    pub fn courtesy(said: &str) -> Option<&'static str> {
        static ALL: OnceLock<BTreeMap<String, &'static str>> = OnceLock::new();
        let all = ALL.get_or_init(|| {
            let of = |list: &[String], key: &'static str| list.iter().map(|w| (crate::text::words(w).join(" "), key)).collect::<Vec<_>>();
            let greet = builtin().values().flat_map(|p| of(&p.greet, "hello"));
            builtin().values().flat_map(|p| of(&p.thank, "welcome")).chain(greet).collect()
        });
        all.get(said).copied()
    }

    /// Adds a language, or an edited copy of one. What an older copy doesn't have comes from the app.
    pub fn add(&mut self, mut pack: Pack) {
        if let Some(own) = builtin().get(&pack.code) {
            for (key, text) in &own.strings {
                pack.strings.entry(key.clone()).or_insert_with(|| text.clone());
            }
            if pack.greet.is_empty() && pack.thank.is_empty() {
                (pack.greet, pack.thank) = (own.greet.clone(), own.thank.clone());
            }
        }
        self.0.insert(pack.code.clone(), pack);
    }

    pub fn all(&self) -> impl Iterator<Item = &Pack> {
        self.0.values()
    }

    /// The pack for a code, its base language (`en-IN` → `en`), or English.
    pub fn get(&self, code: &str) -> &Pack {
        self.find(code).unwrap_or_else(|| &self.0["en"])
    }

    /// The pack for exactly this language, or its base language.
    pub fn find(&self, code: &str) -> Option<&Pack> {
        self.0.get(code).or_else(|| self.0.get(alias(code)?)).or_else(|| self.0.get(code.split(['-', '_']).next().unwrap_or("")))
    }

    /// The one of a bot's languages that fits what a browser or messaging app asks for.
    pub fn choose<'a>(&self, wanted: &str, among: &'a [String]) -> Option<&'a String> {
        let base = |c: &str| c.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
        let exact = among.iter().find(|l| l.eq_ignore_ascii_case(wanted));
        let named = || self.find(wanted).and_then(|p| among.iter().find(|l| **l == p.code));
        exact.or_else(named).or_else(|| among.iter().find(|l| !wanted.is_empty() && base(l) == base(wanted)))
    }

    /// One of the bot's own phrases, in English when a pack has not translated it.
    pub fn text(&self, code: &str, key: &str) -> String {
        self.own_text(code, key).or_else(|| self.own_text("en", key)).unwrap_or_default()
    }

    /// The same, only when the language has it.
    pub fn own_text(&self, code: &str, key: &str) -> Option<String> {
        self.find(code)?.strings.get(key).filter(|s| !s.is_empty()).cloned()
    }

    /// Filler words of a language and of English, folded for matching. Those of scripts without
    /// spaces stay whole.
    pub fn filler(&self, code: &str) -> HashSet<String> {
        use crate::text::{fold, joined, words};
        let list = self.get(code).filler.iter().chain(&self.0["en"].filler);
        list.flat_map(|w| if w.contains(joined) { vec![fold(w)] } else { words(w) }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_browsers_ask_for() {
        let packs = Packs::default();
        let bot = ["en", "pt", "nb", "zh-Hant", "zh"].map(String::from);
        let ask = |w: &str| packs.choose(w, &bot).map(String::as_str);
        assert_eq!(["pt-BR", "no", "zh-TW", "zh-CN", "EN-in"].map(ask), [Some("pt"), Some("nb"), Some("zh-Hant"), Some("zh"), Some("en")]);
        assert_eq!([ask("de"), ask("")], [None, None]);
        // Better the other script than another language.
        assert_eq!(packs.choose("zh-TW", &["en".into(), "zh".into()]).unwrap(), "zh");
    }

    #[test]
    fn every_builtin_pack_is_complete() {
        let packs = Packs::default();
        let keys: Vec<_> = packs.get("en").strings.keys().cloned().collect();
        for pack in packs.all() {
            let theirs: Vec<_> = pack.strings.keys().cloned().collect();
            assert_eq!(theirs, keys, "{} strings", pack.code);
            for list in [&pack.yes, &pack.no, &pack.exit, &pack.greet, &pack.thank, &pack.filler] {
                assert!(!list.is_empty(), "{} word lists", pack.code);
            }
        }
    }

    #[test]
    fn falls_back() {
        let packs = Packs::default();
        assert_eq!(packs.get("hi-IN").code, "hi");
        assert_eq!(packs.get("xx").code, "en");
        assert_eq!(packs.text("xx", "send"), "Send");
    }
}
