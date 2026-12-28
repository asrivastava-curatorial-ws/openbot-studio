//! More functions for expressions: patterns, files, dates, lists and signatures.

use crate::convert;
use crate::expr::{base64, civil, days_from_civil, eval, is_empty, list, num, order, regex, same, sorted, to_num, to_text, truthy, Clock, Expr, Scope};
use crate::values;
use serde_json::{json, Map, Value};
use sha2::Digest;

/// Name, and how many values it takes at least and at most.
pub const MORE: &[(&str, usize, usize)] = &[
    ("lines", 1, 1),
    ("extract", 2, 2),
    ("extract_all", 2, 2),
    ("replace_pattern", 3, 3),
    ("pad", 3, 3),
    ("slug", 1, 1),
    ("plain", 1, 1),
    ("html", 1, 1),
    ("select", 2, 3),
    ("csv", 1, 1),
    ("read_csv", 1, 1),
    ("read_xml", 1, 1),
    ("read_feed", 1, 1),
    ("decode", 1, 1),
    ("read_base64", 1, 1),
    ("hash", 1, 2),
    ("sign", 2, 4),
    ("format_number", 1, 3),
    ("average", 1, 2),
    ("smallest", 1, 2),
    ("largest", 1, 2),
    ("group", 2, 2),
    ("range", 2, 2),
    ("values", 1, 1),
    ("entries", 1, 1),
    ("from_entries", 1, 1),
    ("merge", 2, 9),
    ("pick", 2, 20),
    ("omit", 2, 20),
    ("push", 2, 2),
    ("kind", 1, 1),
    ("stamp", 0, 0),
    ("unix", 0, 1),
    ("from_unix", 1, 1),
    ("utc", 0, 1),
    ("format", 2, 2),
    ("add_time", 3, 3),
    ("between", 3, 3),
    ("read_date", 1, 1),
    // These work through a list with an expression on `it`.
    ("filter", 2, 2),
    ("map", 2, 2),
    ("find", 2, 2),
    ("any", 2, 2),
    ("all", 2, 2),
    ("count", 1, 2),
    ("sort_by", 2, 3),
];

/// What each function is for, in groups, with examples: a JSON list for the studio and the documentation.
pub const ABOUT: &str = include_str!("functions.json");

/// Functions that evaluate their second value for every entry of a list.
pub fn through(name: &str, args: &[Expr], scope: &Scope) -> Option<Result<Value, String>> {
    crate::expr::THROUGH.contains(&name).then(|| go_through(name, args, scope))
}

fn go_through(name: &str, args: &[Expr], scope: &Scope) -> Result<Value, String> {
    let items = list(&eval(&args[0], scope)?);
    let Some(rule) = args.get(1) else { return Ok(items.len().into()) };
    // `map(rows, it.name)` says what to do with each entry; `map(rows, rule)` has it in a text.
    let mut inside = Vec::new();
    crate::expr::names(rule, &mut inside);
    let read;
    let rule = if inside.iter().any(|n| n == "it" || n == "i") {
        rule
    } else {
        read = crate::expr::parse(&to_text(&eval(rule, scope)?)).map_err(|e| e.to_string())?;
        &read
    };
    let mut out = Vec::with_capacity(items.len());
    for (i, it) in items.into_iter().enumerate() {
        let v = eval(rule, &with_item(scope, &it, i))?;
        out.push((it, v));
    }
    let good = |v: &Value| truthy(v);
    Ok(match name {
        "map" => out.into_iter().map(|(_, v)| v).collect(),
        "filter" => out.into_iter().filter(|(_, v)| good(v)).map(|(it, _)| it).collect(),
        "find" => out.into_iter().find(|(_, v)| good(v)).map(|(it, _)| it).unwrap_or(Value::Null),
        "any" => out.iter().any(|(_, v)| good(v)).into(),
        "all" => out.iter().all(|(_, v)| good(v)).into(),
        "count" => out.iter().filter(|(_, v)| good(v)).count().into(),
        _ => {
            let down = args.get(2).map(|a| eval(a, scope)).transpose()?.is_some_and(|v| truthy(&v));
            sorted(out, down, |(_, v)| v.clone()).into_iter().map(|(it, _)| it).collect()
        }
    })
}

/// The same scope with one entry of a list as `it`, and its place as `i`.
pub fn with_item<'a>(scope: &Scope<'a>, it: &Value, i: usize) -> Scope<'a> {
    let mut extra = vec![("it", it.clone()), ("i", (i + 1).into())];
    extra.extend(scope.extra.iter().filter(|(k, _)| *k != "it" && *k != "i").cloned());
    Scope { vars: scope.vars, extra, clock: scope.clock }
}

pub fn call(name: &str, args: &[Value], clock: Clock) -> Result<Value, String> {
    let t = |i: usize| args.get(i).map(to_text).unwrap_or_default();
    let n = |i: usize| args.get(i).and_then(to_num).ok_or_else(|| format!("\"{}\" is not a number", t(i)));
    let column = |v: &Value| if args.len() > 1 { v[t(1)].clone() } else { v.clone() };
    Ok(match name {
        "lines" => t(0).lines().map(str::trim).filter(|l| !l.is_empty()).map(Value::from).collect(),
        "extract" | "extract_all" => {
            let (text, re) = (t(0), regex(&t(1))?);
            // The part in brackets, if the pattern has one.
            let found = re.captures_iter(&text).filter_map(|c| c.get(1).or(c.get(0)).map(|m| Value::from(m.as_str())));
            if name == "extract" {
                found.into_iter().next().unwrap_or(Value::Null)
            } else {
                found.collect()
            }
        }
        "replace_pattern" => regex(&t(1))?.replace_all(&t(0), t(2).as_str()).into_owned().into(),
        "pad" => {
            let (text, fill) = (t(0), t(2).chars().next().unwrap_or(' '));
            let missing = (n(1)?.clamp(0.0, 1000.0) as usize).saturating_sub(text.chars().count());
            (String::from_iter(std::iter::repeat_n(fill, missing)) + &text).into()
        }
        "slug" => {
            let mut out = String::new();
            for c in crate::text::fold(&t(0)).chars() {
                if c.is_alphanumeric() || (!c.is_ascii() && !c.is_whitespace() && !c.is_control()) {
                    out.push(c);
                } else if !out.is_empty() && !out.ends_with('-') {
                    out.push('-');
                }
            }
            out.trim_end_matches('-').into()
        }
        "plain" => convert::plain(&t(0)).into(),
        "html" => convert::html(&t(0)).into(),
        "select" => convert::pick(&t(0), &t(1), &t(2)).into(),
        "csv" => convert::write_csv(&convert::lines(&args[0])).trim_start_matches('\u{FEFF}').into(),
        "read_csv" => convert::rows(convert::read_csv(&t(0))),
        "read_xml" => convert::read_xml(&t(0)),
        "read_feed" => convert::feed(&t(0)).into(),
        "decode" => url_unescape(&t(0)).into(),
        "read_base64" => String::from_utf8_lossy(&unbase64(&t(0))).into(),
        "hash" => hex(&digest(t(0).as_bytes(), &t(1))?).into(),
        "sign" => {
            let mac = hmac(t(1).as_bytes(), t(0).as_bytes(), &t(2))?;
            if t(3) == "base64" { base64(&mac) } else { hex(&mac) }.into()
        }
        "format_number" => {
            let places = if args.len() > 1 { n(1)?.clamp(0.0, 9.0) as usize } else { 0 };
            grouped(n(0)?, places, t(2) == "in").into()
        }
        "average" => {
            let all: Vec<f64> = list(&args[0]).iter().filter_map(|v| to_num(&column(v))).collect();
            if all.is_empty() {
                Value::Null
            } else {
                num(all.iter().sum::<f64>() / all.len() as f64)
            }
        }
        "smallest" | "largest" => {
            let all = list(&args[0]).iter().map(column).filter(|v| !is_empty(v)).collect::<Vec<_>>();
            let better = |a: &Value, b: &Value| if name == "smallest" { order(a, b).is_lt() } else { order(a, b).is_gt() };
            all.into_iter().reduce(|a, b| if better(&b, &a) { b } else { a }).unwrap_or(Value::Null)
        }
        "group" => {
            let mut out = Map::new();
            for v in list(&args[0]) {
                let key = to_text(&v[t(1)]);
                if let Some(all) = out.entry(key).or_insert_with(|| json!([])).as_array_mut() {
                    all.push(v);
                }
            }
            out.into()
        }
        "range" => {
            let (from, to) = (n(0)? as i64, n(1)? as i64);
            (from..=to.min(from.saturating_add(9_999))).map(Value::from).collect()
        }
        "values" => args[0].as_object().map(|m| m.values().cloned().collect()).unwrap_or(args[0].clone()),
        "entries" => args[0].as_object().into_iter().flatten().map(|(k, v)| json!({ "key": k, "value": v })).collect(),
        "from_entries" => Value::Object(list(&args[0]).iter().map(|e| (to_text(&e["key"]), e["value"].clone())).collect()),
        "merge" => {
            if args.iter().any(Value::is_array) {
                return Ok(args.iter().flat_map(list).collect());
            }
            let mut out = Map::new();
            for m in args.iter().filter_map(Value::as_object) {
                out.extend(m.clone());
            }
            out.into()
        }
        "pick" | "omit" => {
            let names: Vec<String> = args[1..].iter().flat_map(list).map(|v| to_text(&v)).collect();
            let part = |v: &Value| match v {
                Value::Object(m) if name == "pick" => Value::Object(names.iter().filter_map(|k| Some((k.clone(), m.get(k)?.clone()))).collect()),
                Value::Object(m) => Value::Object(m.iter().filter(|(k, _)| !names.contains(k)).map(|(k, v)| (k.clone(), v.clone())).collect()),
                v => v.clone(),
            };
            match &args[0] {
                Value::Array(all) => all.iter().map(part).collect(),
                v => part(v),
            }
        }
        "push" => {
            let mut all = list(&args[0]);
            all.push(args[1].clone());
            all.into()
        }
        "kind" => match &args[0] {
            Value::Null => "nothing",
            Value::Bool(_) => "yesno",
            Value::Number(_) => "number",
            Value::String(_) => "text",
            Value::Array(_) => "list",
            Value::Object(_) => "object",
        }
        .into(),
        "stamp" => stamp(clock.unix, clock.offset_min).into(),
        "unix" => match args.first() {
            None => clock.unix.into(),
            Some(v) => moment(&to_text(v), clock.offset_min).map_or(Value::Null, Value::from),
        },
        "from_unix" => local(n(0)? as i64, clock.offset_min).into(),
        "utc" => {
            let at = args.first().map_or(Some(clock.unix), |v| moment(&to_text(v), clock.offset_min));
            at.map_or(Value::Null, |at| stamp(at, 0).replace("+00:00", "Z").into())
        }
        "read_date" => moment(&t(0), clock.offset_min).map_or(Value::Null, |at| {
            let text = local(at, clock.offset_min);
            // A date alone stays one.
            if values::parse_iso(&t(0)).is_some() && t(0).trim().len() == 10 {
                text[..10].into()
            } else {
                text.into()
            }
        }),
        "format" => {
            let at = moment(&t(0), clock.offset_min).ok_or_else(|| format!("\"{}\" is not a date", t(0)))?;
            format_date(at + i64::from(clock.offset_min) * 60, &t(1)).into()
        }
        "add_time" => {
            let at = moment(&t(0), clock.offset_min).ok_or_else(|| format!("\"{}\" is not a date", t(0)))?;
            let (count, unit) = (n(1)?, t(2));
            let whole = t(0).trim().len() == 10;
            let shifted = local(add_time(at, count, &unit, clock.offset_min)?, clock.offset_min);
            let days_only = !unit.starts_with("min") && !unit.starts_with("hour") && !unit.starts_with("sec");
            if whole && days_only {
                shifted[..10].into()
            } else {
                shifted.into()
            }
        }
        "between" => {
            let read = |i: usize| moment(&t(i), clock.offset_min).ok_or_else(|| format!("\"{}\" is not a date", t(i)));
            num(((read(1)? - read(0)?) as f64 / unit_seconds(&t(2))? * 1e6).round() / 1e6)
        }
        _ => return Err(format!("there is no function \"{name}\"")),
    })
}

// ---- Dates -----------------------------------------------------------------------------------------

/// A moment in Unix seconds: `2026-12-22`, `2026-12-22 14:30`, with or without a zone, the way emails write
/// dates, or Unix seconds themselves. Without a zone it is local time.
pub fn moment(text: &str, offset_min: i32) -> Option<i64> {
    let s = text.trim();
    if let Ok(n) = s.parse::<f64>() {
        // Milliseconds are what JavaScript counts in.
        return (n.abs() > 1e8).then_some(if n.abs() > 1e11 { (n / 1000.0) as i64 } else { n as i64 });
    }
    if let Some(day) = values::parse_iso(s) {
        let rest = s.get(10..).unwrap_or("").trim_start_matches(['T', ' ']);
        let (clock, zone) = split_zone(rest);
        let time = if clock.trim().is_empty() { 0 } else { seconds(clock)? };
        return Some(days_from_civil(day) * 86_400 + time - zone.unwrap_or(i64::from(offset_min) * 60));
    }
    // "Tue, 22 Dec 2026 10:00:00 +0530"
    let words: Vec<&str> = s.split([' ', ',']).filter(|w| !w.is_empty()).collect();
    let words = if words.first()?.starts_with(|c: char| c.is_ascii_digit()) { &words[..] } else { &words[1..] };
    let [day, month, year, rest @ ..] = words else { return None };
    let month = MONTHS.iter().position(|m| m[..3].eq_ignore_ascii_case(month.get(..3).unwrap_or("")))? as u32 + 1;
    let year: i64 = year.parse().ok()?;
    let year = if year < 100 { year + 2000 } else { year };
    let day = values::parse_iso(&values::iso((year, month, day.parse().ok()?)))?;
    let time = rest.first().map_or(Some(0), |t| seconds(t))?;
    let zone = rest.get(1).and_then(|z| if z.starts_with(['+', '-']) { split_zone(z).1 } else { Some(0) });
    Some(days_from_civil(day) * 86_400 + time - zone.unwrap_or(i64::from(offset_min) * 60))
}

fn seconds(clock: &str) -> Option<i64> {
    let mut parts = clock.trim().split(':');
    let h: i64 = parts.next()?.trim().parse().ok()?;
    let m: i64 = parts.next()?.trim().parse().ok()?;
    let s: f64 = parts.next().map_or(Some(0.0), |s| s.parse().ok())?;
    ((0..=24).contains(&h) && (0..60).contains(&m)).then_some(h * 3600 + m * 60 + s as i64)
}

/// Divides "14:30:00+05:30" into the time and the zone's distance in seconds.
fn split_zone(s: &str) -> (&str, Option<i64>) {
    if let Some(clock) = s.strip_suffix(['Z', 'z']) {
        return (clock, Some(0));
    }
    let Some(at) = s.rfind(['+', '-']) else { return (s, None) };
    let digits: String = s[at + 1..].chars().filter(char::is_ascii_digit).collect();
    let (h, m) = (digits.get(..2).and_then(|h| h.parse::<i64>().ok()), digits.get(2..4).map_or(Some(0), |m| m.parse::<i64>().ok()));
    match (h, m) {
        (Some(h), Some(m)) => (&s[..at], Some((h * 3600 + m * 60) * if s[at..].starts_with('-') { -1 } else { 1 })),
        _ => (s, None),
    }
}

fn local(unix: i64, offset_min: i32) -> String {
    let at = unix + i64::from(offset_min) * 60;
    format!("{} {:02}:{:02}", values::iso(civil(at.div_euclid(86_400))), at.rem_euclid(86_400) / 3600, at.rem_euclid(3600) / 60)
}

/// `2026-12-22T14:30:00+05:30`
pub fn stamp(unix: i64, offset_min: i32) -> String {
    let at = unix + i64::from(offset_min) * 60;
    let zone = if offset_min == 0 { "Z".into() } else { format!("{}{:02}:{:02}", if offset_min < 0 { '-' } else { '+' }, offset_min.abs() / 60, offset_min.abs() % 60) };
    format!("{}T{:02}:{:02}:{:02}{zone}", values::iso(civil(at.div_euclid(86_400))), at.rem_euclid(86_400) / 3600, at.rem_euclid(3600) / 60, at.rem_euclid(60))
}

fn unit_seconds(unit: &str) -> Result<f64, String> {
    Ok(match unit.trim().trim_end_matches('s') {
        "second" | "sec" => 1.0,
        "minute" | "min" => 60.0,
        "hour" => 3600.0,
        "day" | "" => 86_400.0,
        "week" => 604_800.0,
        other => return Err(format!("\"{other}\" is not a unit of time; use minutes, hours, days or weeks")),
    })
}

pub fn add_time(unix: i64, count: f64, unit: &str, offset_min: i32) -> Result<i64, String> {
    let months = match unit.trim().trim_end_matches('s') {
        "month" => count,
        "year" => count * 12.0,
        _ => return Ok(unix + (count * unit_seconds(unit)?) as i64),
    };
    let at = unix + i64::from(offset_min) * 60;
    let (y, m, d) = civil(at.div_euclid(86_400));
    let total = y * 12 + i64::from(m) - 1 + months as i64;
    let (y, m) = (total.div_euclid(12), total.rem_euclid(12) as u32 + 1);
    // 31 January and a month is the last day of February.
    let day = (1..=d).rev().map(|d| (y, m, d)).find(|day| civil(days_from_civil(*day)) == *day).unwrap_or((y, m, 1));
    Ok(days_from_civil(day) * 86_400 + at.rem_euclid(86_400) - i64::from(offset_min) * 60)
}

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// Writes local time by a pattern: `dd.MM.yyyy HH:mm`, `d MMMM yyyy`, `EEEE`.
fn format_date(at: i64, pattern: &str) -> String {
    let (y, m, d) = civil(at.div_euclid(86_400));
    let (h, min, sec) = (at.rem_euclid(86_400) / 3600, at.rem_euclid(3600) / 60, at.rem_euclid(60));
    let weekday = DAYS[(at.div_euclid(86_400) + 3).rem_euclid(7) as usize];
    let month = MONTHS[(m as usize).saturating_sub(1).min(11)];
    let mut out = String::new();
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let run = chars[i..].iter().take_while(|x| **x == c).count();
        i += run;
        let digits = |n: i64| if run > 1 { format!("{n:02}") } else { n.to_string() };
        match c {
            'y' if run == 2 => out.push_str(&format!("{:02}", y.rem_euclid(100))),
            'y' => out.push_str(&y.to_string()),
            'M' if run > 3 => out.push_str(month),
            'M' if run == 3 => out.push_str(&month[..3]),
            'M' => out.push_str(&digits(m.into())),
            'd' => out.push_str(&digits(d.into())),
            'E' if run > 3 => out.push_str(weekday),
            'E' => out.push_str(&weekday[..3]),
            'H' => out.push_str(&digits(h)),
            'h' => out.push_str(&digits(if h % 12 == 0 { 12 } else { h % 12 })),
            'm' => out.push_str(&digits(min)),
            's' => out.push_str(&digits(sec)),
            'a' => out.push_str(if h < 12 { "am" } else { "pm" }),
            // Letters between single quotes stand for themselves.
            '\'' => {
                let end = chars[i..].iter().position(|x| *x == '\'').map_or(chars.len(), |n| i + n);
                out.extend(&chars[i..end]);
                i = (end + 1).min(chars.len());
            }
            c => out.extend(std::iter::repeat_n(c, run)),
        }
    }
    out
}

/// 1234567.5 as `1,234,567.50`, or in the Indian way as `12,34,567.50`.
fn grouped(n: f64, places: usize, indian: bool) -> String {
    let text = format!("{:.places$}", n.abs());
    let (whole, rest) = text.split_once('.').map_or((text.as_str(), String::new()), |(w, r)| (w, format!(".{r}")));
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        let left = whole.len() - i;
        let mark = if indian { left == 3 || (left > 3 && (left - 3).is_multiple_of(2)) } else { left.is_multiple_of(3) };
        if i > 0 && mark {
            out.push(',');
        }
        out.push(c);
    }
    format!("{}{out}{rest}", if n < 0.0 && !text.trim_start_matches(['0', '.']).is_empty() { "-" } else { "" })
}

// ---- Codes -----------------------------------------------------------------------------------------

fn url_unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let code = if b[i] == b'%' { s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) } else { None };
        match code {
            Some(c) => {
                out.push(c);
                i += 3;
            }
            None => {
                out.push(if b[i] == b'+' { b' ' } else { b[i] });
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Reads both kinds of Base64, and passes over what doesn't belong there.
pub fn unbase64(s: &str) -> Vec<u8> {
    let (mut out, mut bits, mut have) = (Vec::with_capacity(s.len() * 3 / 4), 0u32, 0);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        bits = bits << 6 | u32::from(v);
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((bits >> have) as u8);
            bits &= (1 << have) - 1;
        }
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn digest(bytes: &[u8], how: &str) -> Result<Vec<u8>, String> {
    Ok(match how {
        "" | "sha256" => sha2::Sha256::digest(bytes).to_vec(),
        "sha512" => sha2::Sha512::digest(bytes).to_vec(),
        "sha1" => sha1::Sha1::digest(bytes).to_vec(),
        "md5" => md5(bytes).to_vec(),
        other => return Err(format!("\"{other}\" is not a kind of hash; use sha256, sha512, sha1 or md5")),
    })
}

fn hmac(key: &[u8], text: &[u8], how: &str) -> Result<Vec<u8>, String> {
    let size = if how == "sha512" { 128 } else { 64 };
    let mut block = if key.len() > size { digest(key, how)? } else { key.to_vec() };
    block.resize(size, 0);
    let with = |pad: u8, rest: &[u8]| -> Vec<u8> { block.iter().map(|b| b ^ pad).chain(rest.iter().copied()).collect() };
    let inner = digest(&with(0x36, text), how)?;
    digest(&with(0x5c, &inner), how)
}

/// RFC 1321. Only for services that still ask for it.
fn md5(bytes: &[u8]) -> [u8; 16] {
    const S: [u32; 16] = [7, 12, 17, 22, 5, 9, 14, 20, 4, 11, 16, 23, 6, 10, 15, 21];
    let mut state = [0x6745_2301u32, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    let mut data = bytes.to_vec();
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0);
    }
    data.extend((bytes.len() as u64 * 8).to_le_bytes());
    for chunk in data.chunks(64) {
        let words: Vec<u32> = chunk.chunks(4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])).collect();
        let [mut a, mut b, mut c, mut d] = state;
        for i in 0..64usize {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let k = ((i as f64 + 1.0).sin().abs() * 4_294_967_296.0) as u32;
            let turned = a.wrapping_add(f).wrapping_add(k).wrapping_add(words[g]).rotate_left(S[i / 16 * 4 + i % 4]);
            (a, d, c, b) = (d, c, b, b.wrapping_add(turned));
        }
        state = [state[0].wrapping_add(a), state[1].wrapping_add(b), state[2].wrapping_add(c), state[3].wrapping_add(d)];
    }
    let mut out = [0; 16];
    state.iter().enumerate().for_each(|(i, s)| out[i * 4..i * 4 + 4].copy_from_slice(&s.to_le_bytes()));
    out
}

/// Entries that are in one list but not in the other, by a key. Used by lists' "join".
pub fn has_key(rows: &[Value], key: &str, v: &Value) -> Option<usize> {
    rows.iter().position(|r| same(&r[key], v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expr::eval_str;

    fn run(src: &str) -> Value {
        let vars = json!({ "rows": [{ "n": "A", "p": 3 }, { "n": "B", "p": 10 }, { "n": "A", "p": 5 }], "page": "<p>One</p><a href='/x'>Two</a>", "limit": 4 });
        let scope = Scope { vars: vars.as_object().unwrap(), extra: vec![], clock: Clock { unix: 1_797_930_000, offset_min: 330 } };
        eval_str(src, &scope).unwrap_or_else(|e| panic!("{src}: {e}"))
    }

    #[test]
    fn every_function_does_what_its_description_says() {
        let about: Value = serde_json::from_str(ABOUT).unwrap();
        let all: Vec<&Value> = about.as_array().unwrap().iter().flat_map(|g| g["list"].as_array().unwrap()).collect();
        for f in &all {
            if let (Some(example), false) = (f["try"].as_str(), f["gives"].is_null()) {
                assert!(crate::expr::same(&run(example), &f["gives"]), "{example} gives {}", run(example));
            }
        }
        for (name, ..) in crate::expr::FUNCTIONS.iter().chain(MORE) {
            assert!(all.iter().any(|f| f["name"] == *name), "{name} isn't described");
        }
        for f in &all {
            let name = f["name"].as_str().unwrap();
            assert!(crate::expr::FUNCTIONS.iter().chain(MORE).any(|k| k.0 == name), "{name} doesn't exist");
        }
    }

    #[test]
    fn lists_with_rules() {
        assert_eq!(run("filter(rows, 'it.p > limit')"), json!([{ "n": "B", "p": 10 }, { "n": "A", "p": 5 }]));
        assert_eq!(run("map(rows, 'it.n + i')"), json!(["A1", "B2", "A3"]));
        assert_eq!(run("find(rows, 'it.n == \"B\"').p"), json!(10));
        assert_eq!((run("any(rows, 'it.p > 9')"), run("all(rows, 'it.p > 9')")), (json!(true), json!(false)));
        assert_eq!((run("count(rows)"), run("count(rows, 'it.n == \"A\"')")), (json!(3), json!(2)));
        assert_eq!(run("column(sort_by(rows, 'it.p', true), 'p')"), json!([10, 5, 3]));
        assert_eq!(run("filter(map(rows, 'it.p'), 'it > 3')"), json!([10, 5]));
        assert_eq!((run("average(rows, 'p')"), run("smallest(rows, 'p')"), run("largest(rows, 'p')")), (json!(6), json!(3), json!(10)));
        assert_eq!(run("len(group(rows, 'n').A)"), json!(2));
        assert_eq!(run("range(2, 4)"), json!([2, 3, 4]));
        assert_eq!(run("entries(pick(rows[0], 'p'))"), json!([{ "key": "p", "value": 3 }]));
        assert_eq!(run("omit(rows, 'p')[1]"), json!({ "n": "B" }));
        assert_eq!(run("merge(rows[0], from_entries([]))"), json!({ "n": "A", "p": 3 }));
        assert_eq!(run("push(merge([1], [2]), 3)"), json!([1, 2, 3]));
    }

    #[test]
    fn texts_and_files() {
        assert_eq!(run("extract('Order #4711 of today', '#([0-9]+)')"), json!("4711"));
        assert_eq!(run("extract_all('a1 b22', '[0-9]+')"), json!(["1", "22"]));
        assert_eq!(run("replace_pattern('2026-12-22', '([0-9]+)-([0-9]+)-([0-9]+)', '$3/$2/$1')"), json!("22/12/2026"));
        assert_eq!((run("pad(7, 3, 0)"), run("slug(' Hello, Wörld! ')")), (json!("007"), json!("hello-wörld")));
        assert_eq!((run("plain(page)"), run("select(page, 'a', 'href')")), (json!("One\nTwo"), json!(["/x"])));
        assert_eq!(run("read_csv(csv(rows))"), run("rows"));
        assert_eq!(run("decode('a%20b+c%C3%A9')"), json!("a b cé"));
        assert_eq!(run("read_base64(base64('ಕನ್ನಡ'))"), json!("ಕನ್ನಡ"));
        assert_eq!(run("format_number(1234567.5, 2)"), json!("1,234,567.50"));
        assert_eq!((run("format_number(1234567, 0, 'in')"), run("format_number(-999)"), run("format_number(-0.2)")), (json!("12,34,567"), json!("-999"), json!("0")));
    }

    #[test]
    fn hashes_and_signatures() {
        assert_eq!(run("hash('abc')"), json!("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
        assert_eq!(run("hash('abc', 'sha1')"), json!("a9993e364706816aba3e25717850c26c9cd0d89d"));
        assert_eq!(run("hash('abc', 'md5')"), json!("900150983cd24fb0d6963f7d28e17f72"));
        assert_eq!(run("hash('', 'md5')"), json!("d41d8cd98f00b204e9800998ecf8427e"));
        assert_eq!(run("sign('what do ya want for nothing?', 'Jefe')"), json!("5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"));
        assert_eq!(run("sign('what do ya want for nothing?', 'Jefe', 'sha1', 'base64')"), json!("7/zfauXrL6LSdBbV8YTfnCWafHk="));
        assert_eq!(run("len(sign('x', 'y', 'sha512'))"), json!(128));
    }

    #[test]
    fn dates() {
        assert_eq!(run("stamp()"), json!("2026-12-22T14:30:00+05:30"));
        assert_eq!(run("format('2026-12-22 14:05', \"EEE, d MMMM yyyy 'at' h:mm a\")"), json!("Tue, 22 December 2026 at 2:05 pm"));
        assert_eq!((run("format(stamp(), 'dd.MM.yy HH:mm')"), run("format('2026-01-05', 'd/M')")), (json!("22.12.26 14:30"), json!("5/1")));
        assert_eq!((run("add_time('2026-01-31', 1, 'months')"), run("add_time('2026-12-22 23:30', 45, 'minutes')")), (json!("2026-02-28"), json!("2026-12-23 00:15")));
        assert_eq!((run("add_time('2026-12-22', -1, 'year')"), run("add_time('2026-12-22', 2, 'hours')")), (json!("2025-12-22"), json!("2026-12-22 02:00")));
        assert_eq!((run("between('2026-12-22', '2026-12-25', 'days')"), run("between('2026-12-22 10:00', '2026-12-22 11:30', 'hours')")), (json!(3), json!(1.5)));
        assert_eq!(run("read_date('Tue, 22 Dec 2026 10:00:00 GMT')"), json!("2026-12-22 15:30"));
        assert_eq!(run("read_date('22 Dec 2026 10:00 +0530')"), json!("2026-12-22 10:00"));
        assert_eq!(
            (run("read_date('2026-12-22T09:00:00Z')"), run("read_date('2026-12-22')"), run("read_date('soon')")),
            (json!("2026-12-22 14:30"), json!("2026-12-22"), json!(null))
        );
        assert_eq!(
            (run("unix()"), run("from_unix(unix('2026-12-22 14:30'))"), run("from_unix(1797930000)")),
            (json!(1_797_930_000), json!("2026-12-22 14:30"), json!("2026-12-22 14:30"))
        );
        for bad in ["", "x", "99 Foo 2026", "2026-13-40", "Tue,", "Tue, 1", "2026-12-22T", "2026-12-22 aa:bb+"] {
            let _ = moment(bad, 0);
        }
    }
}
