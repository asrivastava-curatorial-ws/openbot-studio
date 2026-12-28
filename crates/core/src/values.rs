//! Numbers, dates and times in people's own words, in any language with a pack.

use crate::expr::{civil, days_from_civil};
use crate::lang::{Numbers, Pack};
use crate::text::{fold, word_similarity, words};

/// A calendar date as year, month and day.
pub type Day = (i64, u32, u32);

/// The words a language has for a number, longest first: "twenty one" before "twenty".
struct Table {
    values: Vec<(Vec<String>, f64)>,
    plus: Vec<(String, f64)>,
}

impl Table {
    /// With `nth`, "the fifth" counts as five.
    fn new(packs: &[&Pack], nth: bool) -> Self {
        let mut values: Vec<(Vec<String>, f64)> = Vec::new();
        let mut have = std::collections::HashSet::new();
        let mut plus = Vec::new();
        for n in packs.iter().filter_map(|p| p.numbers.as_ref()) {
            let mut add = |word: &str, v: f64| {
                let w = words(word);
                if !w.is_empty() && have.insert(w.clone()) {
                    values.push((w, v));
                }
            };
            n.words.iter().enumerate().for_each(|(i, w)| add(w, i as f64));
            for list in [&n.hundreds, &n.hundreds_joined] {
                list.iter().enumerate().for_each(|(i, w)| add(w, (i as f64 + 1.0) * 100.0));
            }
            for unit in n.units() {
                let v = unit.value as f64;
                // "One thousand" is one times a thousand; "eintausend" and "mil" are words of their own.
                let one = unit.one.iter().filter(|w| words(w).len() == 1);
                unit.many.iter().chain(&unit.few).chain(one).for_each(|w| add(w, v));
                // "Isáng libó" is one thousand, where one by itself is "isá".
                for w in unit.one.iter().map(|w| words(w)).filter(|w| w.len() == 2) {
                    add(&w[1], v);
                }
                unit.each.iter().enumerate().for_each(|(i, pair)| pair.iter().for_each(|w| add(w, (i as f64 + 2.0) * v)));
            }
            n.more.iter().for_each(|(w, v)| add(w, *v));
            n.nth.iter().filter(|(_, v)| nth && *v > 0.0).for_each(|(w, v)| add(w, *v));
            plus.extend(n.plus.iter().filter_map(|(w, v)| Some((words(w).pop()?, *v))));
        }
        values.sort_by_key(|(w, _)| std::cmp::Reverse(w.len()));
        Self { values, plus }
    }

    /// The number word at the start of `said`, and how many words it takes.
    fn at(&self, said: &[String]) -> Option<(f64, usize)> {
        let fits = |w: &Vec<String>, close: bool| {
            said.len() >= w.len() && w.iter().zip(said).all(|(a, b)| a == b || (close && a.chars().count() > 4 && word_similarity(a, b) > 0.86))
        };
        let find = |close| self.values.iter().find(|(w, _)| fits(w, close)).map(|(w, v)| (*v, w.len()));
        find(false).or_else(|| find(true))
    }
}

/// Splits digits from the letters beside them, so "5pm" is two words.
fn tokens(text: &str) -> Vec<String> {
    let mut spaced = String::new();
    let mut last = ' ';
    for c in fold(text).chars() {
        if c.is_ascii_digit() != last.is_ascii_digit() && !c.is_whitespace() && !last.is_whitespace() && (c.is_alphabetic() || last.is_alphabetic()) {
            spaced.push(' ');
        }
        spaced.push(c);
        last = c;
    }
    words(&spaced)
}

/// A number written with digits: `1,50,000`, `2.5`, `-3`, `1,5`.
fn digits(token: &str) -> Option<f64> {
    let t = token.trim_matches(|c: char| !(c.is_ascii_digit() || c == '-'));
    if !t.contains(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let comma_decimals = t.matches(',').count() == 1 && !t.contains('.') && t.rsplit(',').next().is_some_and(|d| d.len() == 1);
    if comma_decimals { t.replace(',', ".") } else { t.replace(',', "") }.parse().ok()
}

/// Which one of `count` things a message picks by its place: "the second one", "आख़िरी वाला".
pub fn place(text: &str, packs: &[&Pack], count: usize) -> Option<usize> {
    let said = tokens(text);
    let mut names: Vec<(Vec<String>, f64)> = packs.iter().filter_map(|p| p.numbers.as_ref()).flat_map(|n| &n.nth).map(|(w, v)| (words(w), *v)).collect();
    names.sort_by_key(|(w, _)| std::cmp::Reverse(w.len()));
    let (_, at) = names.iter().find(|(w, _)| !w.is_empty() && said.windows(w.len()).any(|x| x == w))?;
    let at = if *at < 0.0 { count.checked_sub(1)? } else { (*at as usize).checked_sub(1)? };
    (at < count).then_some(at)
}

/// The first number in a message, in digits or in words: "two and a half lakh" aside, most of what
/// people say for tickets, ages and prices.
pub fn number(text: &str, packs: &[&Pack]) -> Option<f64> {
    let said = tokens(text);
    let table = Table::new(packs, false);
    // Minus signs are lost when a message is split into words.
    let sign = if said.first().is_some_and(|w| fold(text).trim_start().starts_with(&format!("-{w}"))) { -1.0 } else { 1.0 };
    (0..said.len()).find_map(|i| read_number(&said[i..], &table)).map(|(v, _)| v * sign)
}

/// Reads as many words as belong to one number.
fn read_number(said: &[String], table: &Table) -> Option<(f64, usize)> {
    let (mut total, mut part) = (0.0, None::<f64>);
    let (mut i, mut plus) = (0, None::<f64>);
    while i < said.len() {
        if part.is_none() && plus.is_none() {
            if let Some((_, v)) = table.plus.iter().find(|(w, _)| *w == said[i]) {
                plus = Some(*v);
                i += 1;
                continue;
            }
        }
        let (v, n, written) = match digits(&said[i]) {
            Some(v) => (v, 1, true),
            None => match table.at(&said[i..]) {
                Some((v, n)) => (v, n, false),
                None => break,
            },
        };
        part = Some(match part {
            // "Mil doscientos": a unit without a count is one of it.
            None if v >= 1000.0 && !written && plus.is_none() => {
                total += v;
                0.0
            }
            None => v + plus.take().unwrap_or(0.0),
            Some(p) if v >= 100.0 && !written && p > 0.0 && p < v => {
                if v >= 1000.0 {
                    total += p * v;
                    0.0
                } else {
                    p * v
                }
            }
            // "One hundred" then "five", or "twenty" then "one".
            Some(p) if v < 100.0 && !written && (p == 0.0 && total > 0.0 || p >= 100.0 && p % 100.0 == 0.0 || v < 10.0 && v > 0.0 && p >= 20.0 && p % 10.0 == 0.0) => {
                p + v
            }
            Some(p) if v < 1000.0 && !written && p == 0.0 && total > 0.0 => p + v,
            Some(_) => break,
        });
        i += n;
    }
    // "Half" with nothing after it was no number.
    part.map(|p| (total + p, i))
}

/// Digits spoken or written one after another, for phone numbers and PIN codes.
pub fn digit_string(text: &str, packs: &[&Pack]) -> String {
    let table = Table::new(packs, false);
    let said = tokens(text);
    let mut out = String::new();
    let mut i = 0;
    let mut times = 1;
    while i < said.len() {
        if said[i].chars().all(|c| c.is_ascii_digit()) {
            out.push_str(&said[i]);
            i += 1;
        } else if let Some(n) = ["double", "triple"].iter().position(|w| *w == said[i]) {
            times = n + 2;
            i += 1;
            continue;
        } else if let Some((v, n)) = table.at(&said[i..]).filter(|(v, _)| v.fract() == 0.0 && *v < 100.0) {
            out.push_str(&(v as u32).to_string().repeat(if v < 10.0 { times } else { 1 }));
            i += n;
        } else {
            i += 1;
        }
        times = 1;
    }
    out
}

pub fn iso(d: Day) -> String {
    format!("{:04}-{:02}-{:02}", d.0, d.1, d.2)
}

pub fn parse_iso(s: &str) -> Option<Day> {
    let s = s.trim();
    let mut parts = s.get(..10)?.split('-');
    let (y, m, d) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    (s.len() == 10 || s.as_bytes()[10] == b'T' || s.as_bytes()[10] == b' ').then_some(())?;
    valid((y, m, d))
}

fn valid(d: Day) -> Option<Day> {
    ((1..=12).contains(&d.1) && (1..=31).contains(&d.2) && civil(days_from_civil(d)) == d).then_some(d)
}

/// The entry of a list that a message names best, allowing for typing and recognition mistakes: its
/// place, where it begins in the message and how many words it takes. A bar separates other ways to
/// say the same.
fn named(list: &[String], said: &[String]) -> Option<(usize, usize, usize)> {
    let mut best: Option<(usize, usize, f32, usize)> = None;
    let ways = list.iter().enumerate().flat_map(|(i, names)| names.split('|').map(move |n| (i, n)));
    for (i, name) in ways {
        let n = tokens(name);
        if n.is_empty() || n.len() > said.len() {
            continue;
        }
        for at in 0..=said.len() - n.len() {
            let fit = n
                .iter()
                .zip(&said[at..])
                .map(|(a, b)| {
                    if a == b {
                        1.0
                    } else if a.chars().count() < 4 {
                        0.0
                    } else {
                        word_similarity(a, b)
                    }
                })
                .fold(1.0, f32::min);
            // 十二月 holds 二月, so of two that fit, the longer one is meant.
            if fit > 0.8 && best.is_none_or(|b| fit > b.2 || fit == b.2 && n.len() > b.3) {
                best = Some((i, at, fit, n.len()));
            }
        }
    }
    best.map(|(i, at, _, len)| (i, at, len))
}

/// A date in any of the ways people give one: 25/12, "25 December", "next Friday", "tomorrow",
/// "in three days". `today` counts days since 1970. Dates without a year are the next to come.
pub fn date(text: &str, packs: &[&Pack], today: i64) -> Option<Day> {
    find_date(text, packs, today, true)
}

/// A date that is one for sure, so that "two seats" or "the 3D film" isn't taken for a day of the month.
pub fn clear_date(text: &str, packs: &[&Pack], today: i64) -> Option<Day> {
    find_date(text, packs, today, false)
}

fn find_date(text: &str, packs: &[&Pack], today: i64, asked: bool) -> Option<Day> {
    if let Some(d) = fold(text).split_whitespace().find_map(parse_iso) {
        return Some(d);
    }
    let now = civil(today);
    let next = |d: Day| if days_from_civil(d) >= today { d } else { (d.0 + 1, d.1, d.2) };
    let order = packs.iter().filter_map(|p| p.dates.as_ref()).map(|d| d.order.as_str()).find(|o| !o.is_empty()).unwrap_or("dmy");
    // 25/12/2026, 25-12-26, 25.12.
    for chunk in fold(text).split(|c: char| !(c.is_ascii_digit() || "/-.".contains(c))) {
        let parts: Vec<i64> = chunk.split(['/', '-', '.']).filter_map(|p| p.parse().ok()).collect();
        // "10-12 pupils" and "3.5 stars" look like dates only to someone who waits for one.
        if !asked && !chunk.contains('/') && !parts.iter().any(|p| *p > 1000) {
            continue;
        }
        let (a, b, year) = match parts[..] {
            [a, b] => (a, b, None),
            [y, m, d] if y > 31 => (if order == "mdy" { m } else { d }, if order == "mdy" { d } else { m }, Some(y)),
            [a, b, y] => (a, b, Some(if y < 100 { 2000 + y } else { y })),
            _ => continue,
        };
        let day_first = order != "mdy" && !(order == "ymd" && year.is_none());
        let (d, m) = if day_first && b <= 12 || a > 12 { (a, b) } else { (b, a) };
        let guess = (year.unwrap_or(now.0), u32::try_from(m).ok()?, u32::try_from(d).ok()?);
        return valid(guess).map(|d| if year.is_none() { next(d) } else { d });
    }
    let said = tokens(text);
    let table = Table::new(packs, true);
    let lists = || packs.iter().filter_map(|p| p.dates.as_ref());
    if let Some((month, at, len)) = lists().find_map(|d| named(&d.months, &said).or_else(|| named(&d.short, &said))) {
        // The day stands right before or after the month, whatever else is counted in the message. A year
        // has four digits.
        let mut others: Vec<(usize, f64)> = Vec::new();
        for (from, side) in [(0, &said[..at]), ((at + len).min(said.len()), &said[(at + len).min(said.len())..])] {
            let mut i = 0;
            while i < side.len() {
                match read_number(&side[i..], &table) {
                    Some((v, n)) => {
                        let place = from + i;
                        others.push((if place < at { at - (place + n - 1) } else { place - (at + len - 1) }, v));
                        i += n.max(1);
                    }
                    None => i += 1,
                }
            }
        }
        others.sort_by_key(|x| x.0);
        let year = others.iter().find(|x| x.1 >= 1000.0 && x.1 < 3000.0).map(|x| x.1 as i64);
        let day = others.iter().find(|x| x.1 >= 1.0 && x.1 <= 31.0 && x.1.fract() == 0.0).map_or(1, |x| x.1 as u32);
        let guess = valid((year.unwrap_or(now.0), month as u32 + 1, day)).or_else(|| valid((now.0 + 1, month as u32 + 1, day)))?;
        return Some(if year.is_none() { next(guess) } else { guess });
    }
    for d in lists() {
        // "Day after tomorrow" holds "tomorrow", so look for the longest first.
        for i in [3usize, 2, 1, 0] {
            if d.near.get(i).is_some_and(|w| named(std::slice::from_ref(w), &said).is_some()) {
                return Some(civil(today + i as i64 - 1));
            }
        }
    }
    for d in lists() {
        // Units take endings: days, दिनों, ದಿನಗಳು.
        let ends = |w: &&String| d.units.iter().any(|u| u.chars().count() > 2 && w.starts_with(&fold(u)) && w.chars().count() <= u.chars().count() + 3);
        let unit = said.iter().position(|w| ends(&w)).and_then(|at| Some((d.units.iter().position(|u| u.chars().count() > 2 && said[at].starts_with(&fold(u)))?, at)));
        if let Some((unit, at)) = unit.or_else(|| named(&d.units, &said).map(|x| (x.0, x.1))) {
            let n = (0..at).find_map(|i| read_number(&said[i..], &table)).map_or(1.0, |(v, _)| v) as i64;
            return Some(match unit {
                0 => civil(today + n),
                1 => civil(today + 7 * n),
                _ => {
                    let months = now.0 * 12 + i64::from(now.1) - 1 + if unit == 2 { n } else { 12 * n };
                    let (y, m) = (months.div_euclid(12), months.rem_euclid(12) as u32 + 1);
                    (1..=now.2).rev().find_map(|d| valid((y, m, d)))?
                }
            });
        }
    }
    if let Some((day, ..)) = lists().find_map(|d| named(&d.days, &said)) {
        let weekday = (today + 3).rem_euclid(7);
        return Some(civil(today + (day as i64 - weekday).rem_euclid(7)));
    }
    // "The 25th", or only "25" when a date was asked for.
    let nth = said.windows(2).find(|w| ["st", "nd", "rd", "th"].contains(&w[1].as_str())).and_then(|w| digits(&w[0]));
    let day = nth.or_else(|| {
        // The word for one is mostly an article: "un autre jour".
        let read = |i: usize| read_number(&said[i..], &table).map(|(v, _)| v).filter(|v| *v != 1.0 || digits(&said[i]).is_some());
        (0..said.len()).filter(|_| asked).find_map(read)
    });
    let day = day.filter(|v| (1.0..=31.0).contains(v) && v.fract() == 0.0)? as u32;
    let this = valid((now.0, now.1, day)).filter(|d| days_from_civil(*d) >= today);
    this.or_else(|| valid(if now.1 == 12 { (now.0 + 1, 1, day) } else { (now.0, now.1 + 1, day) }))
}

/// A telephone number, also inside a longer message: one run of digits with the usual marks between.
pub fn phone(text: &str) -> Option<String> {
    let plain = fold(text);
    plain.split(|c: char| !(c.is_ascii_digit() || " +()-.".contains(c))).map(str::trim).find_map(|run| {
        let groups: Vec<&str> = run.split(|c: char| !c.is_ascii_digit()).filter(|g| !g.is_empty()).collect();
        let digits = groups.concat();
        // 25-12-2026 has eight digits as well.
        let date = groups.len() == 3 && groups.iter().all(|g| g.len() <= 2 || g.len() == 4) && digits.len() <= 8;
        let one = groups.len() == 1 || digits.len() >= 10 || run.starts_with(['+', '0', '(']);
        let plus = if run.starts_with('+') { "+" } else { "" };
        ((7..=15).contains(&digits.len()) && one && !date).then(|| format!("{plus}{digits}"))
    })
}

/// What stands between hours and minutes in "15 h 30", 3時30分 and "3 giờ 30".
const HOURS: [&str; 20] = ["h", "hr", "hrs", "uhr", "時", "时", "点", "點", "시", "giờ", "ч", "год", "óra", "kell", "klo", "kl", "orë", "ч", "ሰዓት", "horas"];
/// Half an hour, after the hour.
const HALVES: [&str; 6] = ["半", "반", "rưỡi", "ครึ่ง", "ເຄິ່ງ", "半分"];

/// A time of day as `HH:MM`: 10:30, 5 pm, "half past nine", "साढ़े नौ बजे". An hour from 1 to 6 on its
/// own is taken as afternoon, unless `from` and `to` rule that out.
pub fn time(text: &str, packs: &[&Pack], from: Option<&str>, to: Option<&str>) -> Option<String> {
    let plain = fold(text);
    let said = tokens(text);
    let table = Table::new(packs, false);
    let lists = || packs.iter().filter_map(|p| p.dates.as_ref());
    let has = |list: &[String]| list.iter().any(|w| !w.trim().is_empty() && named(std::slice::from_ref(w), &said).is_some());
    let short = |w: &str| plain.split(|c: char| !(c.is_alphabetic() || c == '.')).any(|t| t.replace('.', "") == w);
    let pm = short("pm") || lists().any(|d| has(&d.pm));
    let am = !pm && (short("am") || lists().any(|d| has(&d.am)));
    let clock = plain.split(|c: char| !(c.is_ascii_digit() || c == ':' || c == '.')).find_map(|t| {
        let (h, m) = t.split_once([':', '.'])?;
        Some((h.parse::<u32>().ok()?, m.get(..2)?.parse::<u32>().ok()?))
    });
    let (mut h, m) = match clock {
        Some(t) => t,
        None => {
            let word = |w: &str| said.iter().position(|s| s == w);
            if word("noon").is_some() || word("midday").is_some() {
                (12, 0)
            } else if word("midnight").is_some() {
                return Some("00:00".into());
            } else {
                // The hour stands beside "pm" or "o'clock"; without either, the first number counts.
                let mut starts = Vec::new();
                let mut i = 0;
                while i < said.len() {
                    let n = read_number(&said[i..], &table).map(|x| x.1.max(1));
                    match (n, starts.last_mut()) {
                        // "Ten thirty" belongs together.
                        (Some(n), Some((_, to))) if *to + 1 == i => *to = i + n - 1,
                        (Some(n), _) => starts.push((i, i + n - 1)),
                        _ => {}
                    }
                    i += n.unwrap_or(1);
                }
                let marks: Vec<usize> = said
                    .iter()
                    .enumerate()
                    .filter(|(_, w)| {
                        ["am", "pm"].contains(&w.as_str())
                            || HOURS.contains(&w.as_str())
                            || lists().any(|d| [&d.am, &d.pm, &d.clock].into_iter().any(|l| l.iter().any(|m| words(m).first() == Some(w))))
                    })
                    .map(|x| x.0)
                    .collect();
                let gap = |&(from, to): &(usize, usize)| marks.iter().map(|m| if *m > to { m - to } else { from.saturating_sub(*m) }).min().unwrap_or(0);
                let start = starts.iter().min_by_key(|x| gap(x)).map(|x| x.0);
                let to_or_past = [word("past"), word("to")].into_iter().flatten().max();
                let lead = to_or_past.map(|i| {
                    let minutes = if said[..i].iter().any(|w| w == "half") {
                        30.0
                    } else if said[..i].iter().any(|w| w == "quarter") {
                        15.0
                    } else {
                        (0..i).find_map(|k| read_number(&said[k..i], &table)).map_or(0.0, |x| x.0)
                    };
                    (i, minutes, said[i] == "to")
                });
                match lead.filter(|l| l.1 > 0.0) {
                    Some((i, minutes, before)) => {
                        let (hour, _) = (i + 1..said.len()).find_map(|k| read_number(&said[k..], &table))?;
                        if before {
                            ((hour as u32 + 23) % 24, 60 - minutes as u32)
                        } else {
                            (hour as u32, minutes as u32)
                        }
                    }
                    None => {
                        let (v, n) = read_number(&said[start?..], &table)?;
                        let mut rest = &said[(start? + n).min(said.len())..];
                        let hours = rest.first().is_some_and(|w| HOURS.contains(&w.as_str()));
                        rest = &rest[usize::from(hours)..];
                        let half = rest.first().is_some_and(|w| HALVES.iter().any(|h| words(h).first() == Some(w)));
                        let after = if half { Some(30.0) } else { read_number(rest, &table).map(|x| x.0) };
                        let rest = after.filter(|v| (1.0..60.0).contains(v) && v.fract() == 0.0);
                        (v as u32, if v.fract() > 0.0 { (v.fract() * 60.0).round() as u32 } else { rest.unwrap_or(0.0) as u32 })
                    }
                }
            }
        }
    };
    if h > 24 || m > 59 {
        return None;
    }
    h %= 24;
    let show = |h: u32| format!("{h:02}:{m:02}");
    let fits = |h: u32| from.is_none_or(|f| show(h).as_str() >= f) && to.is_none_or(|t| show(h).as_str() <= t);
    if pm && h < 12 {
        h += 12;
    } else if am && h == 12 {
        h = 0;
    } else if !am && !pm && (1..12).contains(&h) && !plain.contains(&format!("0{h}:")) {
        let later = h + 12;
        if (h < 7 && fits(later)) || (!fits(h) && fits(later)) {
            h = later;
        }
    }
    Some(show(h))
}

/// Reads a date out: `2026-12-25` becomes "25 December 2026", or "25 ಡಿಸೆಂಬರ್ 2026".
pub fn say_date(d: Day, pack: &Pack) -> Option<String> {
    let dates = pack.dates.as_ref().filter(|x| x.months.len() == 12 && !x.long.is_empty())?;
    let month = dates.months[d.1 as usize - 1].split('|').next()?;
    Some(dates.long.replace("{month}", month).replace("{m}", &d.1.to_string()).replace("{d}", &d.2.to_string()).replace("{y}", &d.0.to_string()))
}

/// Stored dates look like dates to people. Anything else stays as it is.
pub fn friendly(value: String, packs: &[&Pack]) -> String {
    match (value.len() == 10).then(|| parse_iso(&value)).flatten() {
        Some(d) => packs.iter().find_map(|p| say_date(d, p)).unwrap_or(value),
        None => value,
    }
}

/// Whether a language can tell numbers apart when they are spoken.
pub fn counts(n: Option<&Numbers>) -> bool {
    n.is_some_and(|n| n.words.len() >= 10)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::Packs;

    /// Tuesday, 22 December 2026.
    fn today() -> i64 {
        days_from_civil((2026, 12, 22))
    }

    #[test]
    fn reads_numbers() {
        let packs = Packs::default();
        for (lang, text, want) in [
            ("en", "two", Some(2.0)),
            ("en", "I need twenty-one tickets", Some(21.0)),
            ("en", "one hundred and five", Some(100.0)),
            ("en", "one hundred five", Some(105.0)),
            ("en", "three thousand two hundred forty", Some(3240.0)),
            ("en", "1,50,000", Some(150_000.0)),
            ("en", "2 million", Some(2_000_000.0)),
            ("en", "-4", Some(-4.0)),
            ("en", "2.5 kg", Some(2.5)),
            ("en", "none at all", None),
            ("hi", "मुझे दो टिकट चाहिए", Some(2.0)),
            ("hi", "ढाई हज़ार", Some(2500.0)),
            ("hi", "साढ़े तीन", Some(3.5)),
            ("hi", "एक लाख पच्चीस हज़ार", Some(125_000.0)),
            ("hi", "१२", Some(12.0)),
            ("kn", "ಹನ್ನೆರಡು ಟಿಕೆಟ್", Some(12.0)),
            ("as", "পাঁচ", Some(5.0)),
            ("as", "দুই লাখ", Some(200_000.0)),
        ] {
            assert_eq!(number(text, &[packs.get(lang), packs.get("en")]), want, "{text}");
        }
        assert_eq!(digit_string("नौ आठ सात zero triple one", &[packs.get("hi"), packs.get("en")]), "9870111");
    }

    #[test]
    fn counts_the_way_people_do() {
        let packs = Packs::default();
        for (lang, text, want) in [
            ("es", "una", 1.0),
            ("de", "eins", 1.0),
            ("ru", "две", 2.0),
            ("ru", "нас трое", 3.0),
            ("pl", "dwie", 2.0),
            ("pt", "duas", 2.0),
            ("ta", "ஒன்று", 1.0),
            ("ta", "ரெண்டு பேர்", 2.0),
            ("te", "ఇద్దరు", 2.0),
            ("kn", "ನಾವು ಮೂವರು", 3.0),
            ("kn", "ಇಬ್ಬರಿಗೆ", 2.0),
            ("ml", "ഒന്ന്", 1.0),
            ("mr", "दोघांसाठी", 2.0),
            ("as", "দুখন", 2.0),
            ("as", "তিনিজনৰ বাবে", 3.0),
            ("bn", "দুটি টিকিট", 2.0),
            ("or", "ଦୁଇଟି", 2.0),
            ("ko", "두 명", 2.0),
            ("ko", "두명이요", 2.0),
            ("ko", "셋이요", 3.0),
            ("zh", "两张", 2.0),
            ("zh", "两百", 200.0),
            ("ja", "ふたり", 2.0),
            ("nb", "to", 2.0),
            ("nb", "tjueen", 21.0),
            ("nb", "tre hundre", 300.0),
            ("ar", "تذكرتين", 2.0),
            ("he", "שתיים", 2.0),
            ("hu", "két", 2.0),
            ("id", "berdua", 2.0),
            ("fil", "dalawang tao", 2.0),
            ("sw", "watu wawili", 2.0),
            ("yo", "meji", 2.0),
            ("zu", "ababili", 2.0),
            ("ny", "zisanu ndi ziwiri", 7.0),
            ("uz", "ikkita", 2.0),
            ("si", "දෙන්නෙක්", 2.0),
            ("sd", "ٻه", 2.0),
            ("eu", "hogeita hamar", 30.0),
            ("gl", "dúas", 2.0),
            ("mn", "хоёр", 2.0),
            ("ckb", "دوو", 2.0),
        ] {
            assert_eq!(number(text, &[packs.get(lang), packs.get("en")]), Some(want), "{lang}: {text}");
        }
        assert_eq!(number("네", &[packs.get("ko")]), None, "that is a yes");
    }

    #[test]
    fn reads_dates() {
        let packs = Packs::default();
        for (lang, text, want) in [
            ("en", "2027-01-05", "2027-01-05"),
            ("en", "25/12", "2026-12-25"),
            ("en", "1/2/27", "2027-02-01"),
            ("en", "12/25/2026", "2026-12-25"),
            ("en", "3.1.", "2027-01-03"),
            ("en", "25th December", "2026-12-25"),
            ("en", "on January the third", "2027-01-03"),
            ("en", "Feb 14 2028", "2028-02-14"),
            ("en", "2 people on 24 dec", "2026-12-24"),
            ("en", "tomorrow", "2026-12-23"),
            ("en", "the day after tomorrow", "2026-12-24"),
            ("en", "next friday", "2026-12-25"),
            ("en", "tuesday", "2026-12-22"),
            ("en", "in three days", "2026-12-25"),
            ("en", "two weeks", "2027-01-05"),
            ("en", "in a month", "2027-01-22"),
            ("en", "the 5th", "2027-01-05"),
            ("en", "decmber 30", "2026-12-30"),
            ("hi", "कल", "2026-12-23"),
            ("hi", "परसों", "2026-12-24"),
            ("hi", "२६ जनवरी", "2027-01-26"),
            ("hi", "पच्चीस दिसंबर को", "2026-12-25"),
            ("hi", "शनिवार", "2026-12-26"),
            ("kn", "ನಾಳೆ", "2026-12-23"),
            ("kn", "ಇವತ್ತು", "2026-12-22"),
            ("kn", "ಜನವರಿ 5", "2027-01-05"),
            ("kn", "ಮೂರು ದಿನಗಳ ನಂತರ", "2026-12-25"),
            ("hi", "दो दिनों में", "2026-12-24"),
            ("en", "maybe the 28th", "2026-12-28"),
            ("en", "the first of March", "2027-03-01"),
            ("ru", "пятое января", "2027-01-05"),
            ("de", "am dritten Januar", "2027-01-03"),
            ("es", "primero de febrero", "2027-02-01"),
            ("as", "কাইলৈ", "2026-12-23"),
            ("as", "২৬ জানুৱাৰী", "2027-01-26"),
        ] {
            assert_eq!(date(text, &[packs.get(lang), packs.get("en")], today()).map(iso).as_deref(), Some(want), "{text}");
        }
        for text in ["31/02/2027", "no idea", "45"] {
            assert_eq!(date(text, &[packs.get("en")], today()), None, "{text}");
        }
        assert_eq!(date("12", &[packs.get("en")], today()).map(iso).as_deref(), Some("2027-01-12"));
        let clear = |text: &str| clear_date(text, &[packs.get("en"), packs.get("hi"), packs.get("kn")], today()).map(iso);
        for text in ["I want 12 tickets", "two seats", "the 3D film", "10-12 pupils", "3.5 stars", "मुझे दो सीटें चाहिए", "ಎರಡು ಆಸನ", "31/02/2027"]
        {
            assert_eq!(clear(text), None, "{text}");
        }
        for (text, want) in [
            ("12 tickets for the 25th", "2026-12-25"),
            ("कल के लिए दो सीटें", "2026-12-23"),
            ("ನಾಳೆಗೆ ಎರಡು ಆಸನ", "2026-12-23"),
            ("5 of us on 3/1", "2027-01-03"),
            ("2 on 3-1-2027", "2027-01-03"),
        ] {
            assert_eq!(clear(text).as_deref(), Some(want), "{text}");
        }
    }

    #[test]
    fn finds_phone_numbers() {
        for (text, want) in [
            ("98450 12345", "9845012345"),
            ("my number is 98450-12345, call after 5", "9845012345"),
            ("+91 98450 12345", "+919845012345"),
            ("(080) 2345 6789", "08023456789"),
            ("two seats on 25/12/2026, 9845012345", "9845012345"),
            ("९८४५० १२३४५", "9845012345"),
        ] {
            assert_eq!(phone(text).as_deref(), Some(want), "{text}");
        }
        for text in ["2 seats on 25/12/2026 at 10:30", "25-12-2026", "05.12.2026", "12 people", "1,50,000"] {
            assert_eq!(phone(text), None, "{text}");
        }
    }

    #[test]
    fn reads_times() {
        let packs = Packs::default();
        for (lang, text, want) in [
            ("en", "10:30", "10:30"),
            ("en", "5pm", "17:00"),
            ("en", "5 p.m.", "17:00"),
            ("en", "12 am", "00:00"),
            ("en", "noon", "12:00"),
            ("en", "at four", "16:00"),
            ("en", "ten thirty in the morning", "10:30"),
            ("en", "half past two", "14:30"),
            ("en", "quarter to nine", "08:45"),
            ("en", "ten past eleven", "11:10"),
            ("en", "3 people at 7 pm", "19:00"),
            ("hi", "साढ़े नौ बजे", "09:30"),
            ("hi", "शाम पाँच बजे", "17:00"),
            ("hi", "सुबह 10 बजे", "10:00"),
            ("kn", "ಸಂಜೆ 5 ಗಂಟೆ", "17:00"),
            ("kn", "ಒಂಬತ್ತೂವರೆ", "09:30"),
            ("as", "পুৱা চাৰে ন বজাত", "09:30"),
        ] {
            assert_eq!(time(text, &[packs.get(lang), packs.get("en")], None, None).as_deref(), Some(want), "{text}");
        }
        assert_eq!(time("8", &[packs.get("en")], Some("14:00"), Some("22:00")).as_deref(), Some("20:00"));
        assert_eq!(time("25:00", &[packs.get("en")], None, None), None);
    }

    #[test]
    fn says_dates() {
        let packs = Packs::default();
        assert_eq!(friendly("2026-12-25".into(), &[packs.get("en")]), "25 December 2026");
        assert_eq!(friendly("2026-12-25".into(), &[packs.get("hi")]), "25 दिसंबर 2026");
        assert_eq!(friendly("2026-13-25".into(), &[packs.get("en")]), "2026-13-25");
        assert_eq!(friendly("ಬೆಂಗಳೂರು".into(), &[packs.get("kn")]), "ಬೆಂಗಳೂರು");
    }
}
