//! JSON Schema as far as tools need it: checking what a model filled in, and mending what it nearly got
//! right, such as a number written as text.

use crate::expr::to_text;
use crate::model::Param;
use crate::values;
use regex_lite::Regex;
use serde_json::{json, Map, Value};

/// How times of day are asked for.
const CLOCK: &str = "^[0-2][0-9]:[0-5][0-9]$";

/// How deep schemas are followed. They come from other people's servers.
const DEEP: usize = 12;

/// Checks a tool's input. Returns it in the types that were asked for, or says what is wrong in words the
/// model can act on.
pub fn settle(schema: &Value, input: &Value) -> Result<Value, String> {
    // Some models write the whole input as text.
    let read = input.as_str().and_then(|s| serde_json::from_str::<Value>(if s.trim().is_empty() { "{}" } else { s }).ok());
    let input = read.as_ref().unwrap_or(input);
    let input = if input.is_null() { json!({}) } else { input.clone() };
    if !input.is_object() {
        return Err("The input must be a JSON object.".into());
    }
    fit(schema, schema, &input, "", 0)
}

/// Whether a value is of a kind already, without changing it.
fn is(kind: &str, v: &Value) -> bool {
    match kind {
        "string" => v.is_string(),
        "number" => v.is_number(),
        "integer" => v.as_f64().is_some_and(|n| n.fract() == 0.0),
        "boolean" => v.is_boolean(),
        "array" => v.is_array(),
        "object" => v.is_object(),
        _ => false,
    }
}

fn fit(root: &Value, schema: &Value, v: &Value, at: &str, deep: usize) -> Result<Value, String> {
    let schema = follow(root, schema);
    let Some(rules) = schema.as_object().filter(|_| deep < DEEP) else { return Ok(v.clone()) };
    for key in ["anyOf", "oneOf"] {
        if let Some(any) = rules.get(key).and_then(Value::as_array) {
            let mut last = Ok(v.clone());
            // What fits as it is comes before what would have to be changed.
            let own = |one: &&Value| follow(root, one)["type"].as_str().is_some_and(|k| is(k, v));
            for one in any.iter().filter(own).chain(any.iter().filter(|o| !own(o))) {
                last = fit(root, one, v, at, deep + 1);
                if last.is_ok() {
                    return last;
                }
            }
            return last;
        }
    }
    let kinds: Vec<&str> = match rules.get("type") {
        Some(Value::String(t)) => vec![t],
        Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).collect(),
        _ if rules.contains_key("properties") => vec!["object"],
        _ => vec![],
    };
    if v.is_null() && (kinds.contains(&"null") || rules.get("nullable") == Some(&Value::Bool(true))) {
        return Ok(Value::Null);
    }
    let what = if at.is_empty() { "The input" } else { at };
    let kind = kinds.iter().copied().find(|k| is(k, v)).or_else(|| kinds.iter().copied().find(|k| *k != "null")).unwrap_or("");
    let v = match kind {
        "string" => match v {
            Value::Number(_) | Value::Bool(_) => to_text(v).into(),
            Value::String(text) => shaped(rules, text).map_err(|form| format!("{what} must be {form}."))?.into(),
            _ => return Err(format!("{what} must be text.")),
        },
        "number" | "integer" => {
            let n = match v {
                Value::Number(n) => n.as_f64(),
                Value::String(s) => s.trim().replace(',', "").parse().ok(),
                _ => None,
            };
            let n = n.filter(|n: &f64| n.is_finite()).ok_or_else(|| format!("{what} must be a number."))?;
            if kind == "integer" && n.fract() != 0.0 {
                return Err(format!("{what} must be a whole number."));
            }
            let bound = |key: &str| rules.get(key).and_then(Value::as_f64);
            if let Some(min) = bound("minimum").filter(|min| n < *min) {
                return Err(format!("{what} must be at least {min}."));
            }
            if let Some(max) = bound("maximum").filter(|max| n > *max) {
                return Err(format!("{what} must be at most {max}."));
            }
            crate::expr::num(n)
        }
        "boolean" => match v {
            Value::Bool(_) => v.clone(),
            Value::String(s) if ["true", "yes", "1"].contains(&s.trim().to_lowercase().as_str()) => true.into(),
            Value::String(s) if ["false", "no", "0"].contains(&s.trim().to_lowercase().as_str()) => false.into(),
            _ => return Err(format!("{what} must be true or false.")),
        },
        "array" => {
            let read = v.as_str().filter(|s| s.trim_start().starts_with('[')).and_then(|s| serde_json::from_str::<Value>(s).ok());
            let list = match read.as_ref().unwrap_or(v) {
                Value::Array(a) => a.clone(),
                one => vec![one.clone()],
            };
            let items = rules.get("items").unwrap_or(&Value::Null);
            list.iter().enumerate().map(|(i, x)| fit(root, items, x, &format!("{what}[{i}]"), deep + 1)).collect::<Result<Vec<_>, _>>()?.into()
        }
        "object" => {
            let read = v.as_str().filter(|s| s.trim_start().starts_with('{')).and_then(|s| serde_json::from_str::<Value>(s).ok());
            let given = read.as_ref().unwrap_or(v).as_object().cloned().ok_or_else(|| format!("{what} must be a JSON object."))?;
            object(root, rules, given, at, deep)?
        }
        _ => v.clone(),
    };
    if let Some(allowed) = rules.get("enum").and_then(Value::as_array).filter(|a| !a.is_empty()) {
        let same = |x: &&Value| **x == v || to_text(x).trim().eq_ignore_ascii_case(to_text(&v).trim());
        return allowed
            .iter()
            .find(same)
            .cloned()
            .ok_or_else(|| format!("{what} must be one of: {}.", allowed.iter().take(40).map(to_text).collect::<Vec<_>>().join(", ")));
    }
    Ok(v)
}

/// A text in the form that is asked for, taken out of what else was written. Otherwise what it should be.
fn shaped(rules: &Map<String, Value>, text: &str) -> Result<String, String> {
    let rule = |key: &str| rules.get(key).and_then(Value::as_str);
    match (rule("format"), rule("pattern")) {
        (Some("date"), _) => {
            // Without its year it could be any.
            let year = text.split(|c: char| !c.is_ascii_digit()).any(|n| n.len() == 4);
            values::clear_date(text, &[], 0).filter(|_| year).map(values::iso).ok_or("a date, such as 2026-12-31".into())
        }
        (Some("email"), _) => {
            let words = text.split(|c: char| c.is_whitespace() || "<>()[],;:\"'".contains(c)).map(|w| w.trim_matches('.'));
            let address = |w: &&str| w.split_once('@').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty() && !b.contains('@'));
            words.filter(address).max_by_key(|w| w.contains('.')).map(String::from).ok_or("an email address".into())
        }
        (_, Some(CLOCK)) => {
            let found = Regex::new(r"(?i)\b(\d{1,2})[:.](\d\d)(?::\d\d(?:\.\d+)?)?\s*([ap])?").ok().and_then(|r| r.captures(text));
            let part = |i: usize| found.as_ref().and_then(|f| f.get(i)?.as_str().parse::<u32>().ok());
            let half = found.as_ref().and_then(|f| f.get(3)).map(|m| m.as_str().to_lowercase());
            let hour = part(1).map(|h| match half.as_deref() {
                Some("p") if h < 12 => h + 12,
                Some("a") if h == 12 => 0,
                _ => h,
            });
            hour.zip(part(2)).filter(|(h, m)| *h < 24 && *m < 60).map(|(h, m)| format!("{h:02}:{m:02}")).ok_or("a time, such as 14:30".into())
        }
        // What this can't read is left to whoever gets it.
        (_, Some(p)) if Regex::new(p).is_ok_and(|r| !r.is_match(text)) => Err(format!("written like {p}")),
        _ => Ok(text.into()),
    }
}

/// Models write such things instead of leaving something out.
fn nothing(rule: &Value, v: &Value) -> bool {
    const WORDS: [&str; 14] =
        ["unknown", "none", "n/a", "na", "-", "?", "tbd", "not given", "not known", "not specified", "not mentioned", "not provided", "not available", "undefined"];
    let free = rule["type"] == "string" && ["format", "pattern", "enum"].iter().all(|k| rule.get(k).is_none());
    let offered = |t: &str| rule["enum"].as_array().is_some_and(|e| e.iter().any(|x| to_text(x).eq_ignore_ascii_case(t)));
    !free && v.as_str().map(|s| s.trim().trim_end_matches('.')).is_some_and(|t| WORDS.contains(&t.to_lowercase().as_str()) && !offered(t))
}

fn object(root: &Value, rules: &Map<String, Value>, given: Map<String, Value>, at: &str, deep: usize) -> Result<Value, String> {
    let empty = Map::new();
    let known = rules.get("properties").and_then(Value::as_object).unwrap_or(&empty);
    let needed: Vec<&str> = rules.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
    let path = |name: &str| if at.is_empty() { format!("\"{name}\"") } else { format!("{} \"{name}\"", at.trim_end_matches('"').to_string() + "\",") };
    // Models leave things out by writing nothing.
    let blank = |v: &Value| v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty() || s.trim() == "null");
    let mut out = Map::new();
    for (name, v) in given {
        match known.get(&name) {
            Some(rule) if blank(&v) && !needed.contains(&name.as_str()) => {
                // An empty text can be meant, but not where it isn't one of the choices.
                if v.as_str() == Some("") && rule.get("minLength").is_none() && rule.get("enum").is_none() && rule["type"] == "string" && rule.get("format").is_none() {
                    out.insert(name, v);
                }
            }
            Some(rule) if rule.get("type").is_some() && nothing(rule, &v) => {}
            Some(rule) => {
                out.insert(name.clone(), fit(root, rule, &v, &path(&name), deep + 1)?);
            }
            None if known.is_empty() || rules.get("additionalProperties").is_some_and(|a| *a != Value::Bool(false)) => {
                out.insert(name, v);
            }
            None => return Err(format!("There is no input \"{name}\". The inputs are: {}.", known.keys().take(40).cloned().collect::<Vec<_>>().join(", "))),
        }
    }
    if let Some(name) = needed.iter().find(|n| out.get(**n).is_none_or(&blank)) {
        let about = known.get(*name).and_then(|r| r.get("description")).and_then(Value::as_str).map(|d| format!(" ({})", d.trim_end_matches('.'))).unwrap_or_default();
        return Err(format!("{} is missing{about}.", path(name)));
    }
    Ok(out.into())
}

/// Goes to where a `$ref` points, inside the same schema only.
fn follow<'a>(root: &'a Value, mut schema: &'a Value) -> &'a Value {
    for _ in 0..DEEP {
        let Some(to) = schema.get("$ref").and_then(Value::as_str) else { return schema };
        let Some(next) = to.strip_prefix('#').and_then(|p| root.pointer(p)) else { return &Value::Null };
        schema = next;
    }
    &Value::Null
}

/// A schema for a few plain inputs.
pub fn plain<'a>(inputs: impl IntoIterator<Item = &'a Param>) -> Value {
    let (mut properties, mut required) = (Map::new(), Vec::new());
    for p in inputs {
        let name = p.name.trim();
        let mut rule = match p.kind.as_str() {
            "number" => json!({ "type": "number" }),
            "yesno" => json!({ "type": "boolean" }),
            "list" if p.options.iter().any(|o| !o.trim().is_empty()) => {
                let parts: Map<String, Value> =
                    p.options.iter().map(|o| o.trim()).filter(|o| !o.is_empty()).map(|o| (o.into(), json!({ "type": ["string", "number"] }))).collect();
                json!({ "type": "array", "items": { "type": "object", "properties": parts, "additionalProperties": false } })
            }
            "list" => json!({ "type": "array" }),
            "any" | "object" | "file" => json!({}),
            "choice" if p.options.iter().any(|o| !o.trim().is_empty()) => {
                json!({ "type": "string", "enum": p.options.iter().map(|o| o.trim()).filter(|o| !o.is_empty()).collect::<Vec<_>>() })
            }
            "date" | "email" => json!({ "type": "string", "format": p.kind }),
            "time" => json!({ "type": "string", "pattern": CLOCK }),
            _ => json!({ "type": "string" }),
        };
        let form = match p.kind.as_str() {
            "date" => "YYYY-MM-DD",
            "time" => "HH:MM",
            "email" => "an email address",
            _ => "",
        };
        let about = [p.about.trim(), form].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(", ");
        if !about.is_empty() {
            rule["description"] = about.into();
        }
        properties.insert(name.into(), rule);
        if p.needed {
            required.push(Value::from(name));
        }
    }
    let mut schema = json!({ "type": "object", "properties": properties, "additionalProperties": false });
    if !required.is_empty() {
        schema["required"] = required.into();
    }
    schema
}

/// Takes inputs out of a schema, so that a model doesn't get to see them.
pub fn without(schema: &Value, names: &[&str]) -> Value {
    let mut out = schema.clone();
    if let Some(p) = out.get_mut("properties").and_then(Value::as_object_mut) {
        names.iter().for_each(|n| _ = p.remove(*n));
    }
    if let Some(r) = out.get_mut("required").and_then(Value::as_array_mut) {
        r.retain(|n| !names.iter().any(|x| n == x));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn booking() -> Value {
        json!({
            "type": "object", "required": ["people", "day"], "additionalProperties": false,
            "properties": {
                "people": { "type": "integer", "minimum": 1, "maximum": 30, "description": "How many are coming." },
                "day": { "type": "string", "format": "date" }, "guide": { "type": "boolean" }, "lang": { "enum": ["en", "kn"] },
                "tags": { "type": "array", "items": { "type": "string" } }, "who": { "$ref": "#/$defs/person" }, "size": { "anyOf": [{ "type": "number" }, { "type": "null" }] }
            },
            "$defs": { "person": { "type": "object", "properties": { "name": { "type": "string" }, "age": { "type": "number" } }, "required": ["name"] } }
        })
    }

    #[test]
    fn nearly_right_is_mended() {
        let got = settle(
            &booking(),
            &json!({ "people": "4", "day": "2026-12-25", "guide": "yes", "lang": "KN", "tags": "school", "who": "{\"name\": \"Asha\", \"age\": \"9\"}", "size": null }),
        );
        assert_eq!(got.unwrap(), json!({ "people": 4, "day": "2026-12-25", "guide": true, "lang": "kn", "tags": ["school"], "who": { "name": "Asha", "age": 9 } }));
        assert_eq!(settle(&booking(), &json!("{\"people\": 2, \"day\": \"2026-12-25\", \"lang\": \"\"}")).unwrap(), json!({ "people": 2, "day": "2026-12-25" }));
        assert_eq!(settle(&json!({ "type": "object" }), &json!({ "anything": 1 })).unwrap(), json!({ "anything": 1 }));
        let several = json!({ "type": "object", "properties": { "row": { "type": "array", "items": { "type": ["string", "number", "boolean"] } }, "id": { "anyOf": [{ "type": "string" }, { "type": "integer" }] } } });
        let as_it_is = json!({ "row": ["Ravi", 2, true], "id": 7 });
        assert_eq!(settle(&several, &as_it_is).unwrap(), as_it_is);
        assert_eq!(settle(&Value::Null, &Value::Null).unwrap(), json!({}));
    }

    #[test]
    fn mistakes_are_explained() {
        let wrong = |v: Value| settle(&booking(), &v).unwrap_err();
        assert_eq!(wrong(json!({ "day": "2026-12-25" })), "\"people\" is missing (How many are coming).");
        assert_eq!(wrong(json!({ "people": "many", "day": "2026-12-25" })), "\"people\" must be a number.");
        assert_eq!(wrong(json!({ "people": 2.5, "day": "2026-12-25" })), "\"people\" must be a whole number.");
        assert_eq!(wrong(json!({ "people": 99, "day": "2026-12-25" })), "\"people\" must be at most 30.");
        assert_eq!(wrong(json!({ "people": 1, "day": "soon" })), "\"day\" must be a date, such as 2026-12-31.");
        assert_eq!(wrong(json!({ "people": 1, "date": "x" })), "There is no input \"date\". The inputs are: people, day, guide, lang, tags, who, size.");
        assert_eq!(wrong(json!({ "people": 1, "day": "2026-12-25", "lang": "fr" })), "\"lang\" must be one of: en, kn.");
        assert_eq!(wrong(json!({ "people": 1, "day": "2026-12-25", "who": {} })), "\"who\", \"name\" is missing.");
        assert_eq!(wrong(json!([1])), "The input must be a JSON object.");
        // A schema that goes round in circles ends all the same.
        let loops = json!({ "type": "object", "properties": { "a": { "$ref": "#/properties/a" } } });
        assert_eq!(settle(&loops, &json!({ "a": 1 })).unwrap(), json!({ "a": 1 }));
    }

    #[test]
    fn dates_times_and_addresses() {
        let of = |kind: &str| plain(&[Param { name: "it".into(), kind: kind.into(), ..Default::default() }]);
        let got = |kind: &str, v: &str| settle(&of(kind), &json!({ "it": v })).map(|v| to_text(&v["it"]));
        let long = "Asha <asha@example.org> comes on 2027-01-15 at 11:30 with 4 friends.";
        for (kind, given, expected) in [
            ("date", "2027-01-15", "2027-01-15"),
            ("date", "2027-01-15T00:00:00Z", "2027-01-15"),
            ("date", "15/01/2027", "2027-01-15"),
            ("date", long, "2027-01-15"),
            ("time", "9:05", "09:05"),
            ("time", "11:30:00Z", "11:30"),
            ("time", "2:30 PM", "14:30"),
            ("time", "12.10 a.m.", "00:10"),
            ("time", long, "11:30"),
            ("email", "asha@example.org", "asha@example.org"),
            ("email", long, "asha@example.org"),
            ("email", "info@museum", "info@museum"),
            // Nothing is known about it.
            ("date", "not specified.", ""),
            ("time", "N/A", ""),
            ("number", "unknown", ""),
            ("text", "unknown", "unknown"),
        ] {
            assert_eq!(got(kind, given).as_deref(), Ok(expected), "{kind} {given}");
        }
        for (kind, given, wrong) in [
            ("date", "Friday", "a date, such as 2026-12-31"),
            ("date", "15/01", "a date, such as 2026-12-31"),
            ("time", "soon", "a time, such as 14:30"),
            ("time", "25:10", "a time, such as 14:30"),
            ("email", "An email address", "an email address"),
        ] {
            assert_eq!(got(kind, given), Err(format!("\"it\" must be {wrong}.")), "{kind} {given}");
        }
        let code = json!({ "type": "object", "properties": { "code": { "type": "string", "pattern": "^[A-Z]{3}$" }, "odd": { "type": "string", "pattern": "(?=x)" } } });
        assert_eq!(settle(&code, &json!({ "code": "Mumbai" })), Err("\"code\" must be written like ^[A-Z]{3}$.".into()));
        assert!(settle(&code, &json!({ "code": "BLR", "odd": "y" })).is_ok());
    }

    #[test]
    fn plain_inputs() {
        let inputs: Vec<Param> = serde_json::from_value(json!([{ "name": " day ", "kind": "date", "about": "When", "needed": true }, { "name": "n", "kind": "number" }, { "name": "c", "kind": "choice", "options": ["A", " "] }])).unwrap();
        let s = plain(&inputs);
        assert_eq!(
            s,
            json!({ "type": "object", "additionalProperties": false, "required": ["day"], "properties": { "day": { "type": "string", "format": "date", "description": "When, YYYY-MM-DD" }, "n": { "type": "number" }, "c": { "type": "string", "enum": ["A"] } } })
        );
        // Entries of a list can have parts.
        let lines = plain(&[Param { name: "lines".into(), kind: "list".into(), options: vec!["what".into(), "price".into()], ..Default::default() }]);
        let got = settle(&lines, &json!({ "lines": [{ "what": "Pump", "price": 1200 }, { "what": "Seal" }] })).unwrap();
        assert_eq!(got["lines"][0], json!({ "what": "Pump", "price": 1200 }));
        assert!(settle(&lines, &json!({ "lines": [{ "name": "Pump" }] })).unwrap_err().ends_with("The inputs are: what, price."));
        assert_eq!(without(&s, &["day", "c"]), json!({ "type": "object", "additionalProperties": false, "required": [], "properties": { "n": { "type": "number" } } }));
    }
}
