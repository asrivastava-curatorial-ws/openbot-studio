//! `Hello {{name}}` templates. Anything between the braces is an expression.

use crate::expr::{eval_str, to_text, Scope};
use serde_json::Value;

/// Splits a template into plain text (`Err`) and expressions (`Ok`).
pub fn parts(tpl: &str) -> Vec<Result<&str, &str>> {
    let mut out = Vec::new();
    let mut rest = tpl;
    while let Some(open) = rest.find("{{") {
        let Some(close) = end_of(&rest[open..]) else { break };
        if open > 0 {
            out.push(Err(&rest[..open]));
        }
        out.push(Ok(rest[open + 2..open + close].trim()));
        rest = &rest[open + close + 2..];
    }
    if !rest.is_empty() {
        out.push(Err(rest));
    }
    out
}

/// Where the braces of an expression close again, which may itself have braces and quotes in it.
fn end_of(rest: &str) -> Option<usize> {
    let plain = rest.find("}}")?;
    let inner = &rest[2..plain];
    if !inner.contains(['{', '"', '\'']) {
        return Some(plain);
    }
    let (mut deep, mut quote, mut skip) = (0, None, false);
    for (i, c) in rest.char_indices().skip(2) {
        match (quote, c) {
            _ if skip => skip = false,
            (Some(_), '\\') => skip = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '{') => deep += 1,
            (None, '}') if deep > 0 => deep -= 1,
            (None, '}') if rest[i..].starts_with("}}") => return Some(i),
            _ => {}
        }
    }
    // Something doesn't close. The first end will do, and the author is told what is wrong.
    Some(plain)
}

/// Fills a template in. An expression that fails becomes empty; the linter reports it to the author.
pub fn render(tpl: &str, scope: &Scope) -> String {
    render_with(tpl, scope, |s| s)
}

/// Like [`render`], passing every filled-in value through `escape` (for URLs and JSON bodies).
pub fn render_with(tpl: &str, scope: &Scope, escape: impl Fn(String) -> String) -> String {
    parts(tpl)
        .into_iter()
        .map(|p| match p {
            Err(text) => text.to_string(),
            Ok(expr) => escape(eval_str(expr, scope).map(|v| to_text(&v)).unwrap_or_default()),
        })
        .collect()
}

/// A value field: `=expression` keeps its type, anything else is a template.
pub fn value(src: &str, scope: &Scope) -> Result<Value, String> {
    match src.trim().strip_prefix('=') {
        // `={{x}}` is how other tools write it.
        Some(expr) if expr.trim_start().starts_with("{{") => match &parts(expr.trim())[..] {
            [Ok(one)] => eval_str(one, scope),
            _ => Ok(render(expr, scope).into()),
        },
        Some(expr) => eval_str(expr, scope),
        None => Ok(render(src, scope).into()),
    }
}

/// Fills a JSON template: every string is a template or an `=expression`, `{"$each": list, "$do": x}`
/// repeats `x` with `it` and `i` set, `{"$if": cond, "$then": a, "$else": b}` picks one, and
/// `{"$flat": [a, [b, c]]}` puts what is in lists into one. Object keys whose value comes out as null are
/// left out.
pub fn fill(tpl: &Value, scope: &mut Scope) -> Result<Value, String> {
    Ok(match tpl {
        Value::String(s) => value(s, scope)?,
        Value::Array(a) => a.iter().map(|v| fill(v, scope)).collect::<Result<_, _>>()?,
        Value::Object(m) if m.contains_key("$each") => {
            let list = fill(&loose(&m["$each"]), scope)?;
            let body = m.get("$do").unwrap_or(&Value::Null);
            let mut out = Vec::new();
            for (i, item) in list.as_array().cloned().unwrap_or_default().into_iter().enumerate() {
                scope.extra.insert(0, ("i", i.into()));
                scope.extra.insert(0, ("it", item));
                let filled = fill(body, scope);
                scope.extra.drain(..2);
                out.push(filled?);
            }
            Value::Array(out)
        }
        Value::Object(m) if m.contains_key("$flat") => {
            let mut out = Vec::new();
            for v in crate::expr::list(&fill(&m["$flat"], scope)?) {
                match v {
                    Value::Null => {}
                    Value::Array(inner) => out.extend(inner.into_iter().filter(|v| !v.is_null())),
                    v => out.push(v),
                }
            }
            Value::Array(out)
        }
        Value::Object(m) if m.contains_key("$if") => {
            let yes = crate::expr::truthy(&fill(&loose(&m["$if"]), scope)?);
            fill(m.get(if yes { "$then" } else { "$else" }).unwrap_or(&Value::Null), scope)?
        }
        Value::Object(m) => {
            let mut out = serde_json::Map::new();
            for (k, v) in m {
                let v = fill(v, scope)?;
                if !v.is_null() {
                    out.insert(render(k, scope), v);
                }
            }
            Value::Object(out)
        }
        other => other.clone(),
    })
}

/// `$each` and `$if` take a bare expression; the leading `=` is optional.
fn loose(v: &Value) -> Value {
    match v {
        Value::String(s) if !s.trim_start().starts_with('=') => format!("={s}").into(),
        other => other.clone(),
    }
}

pub fn url_escape(s: String) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Escapes text for use inside a JSON string, without adding the quotes.
pub fn json_escape(s: String) -> String {
    let quoted = Value::String(s).to_string();
    quoted[1..quoted.len() - 1].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expr::Clock;
    use serde_json::json;

    #[test]
    fn renders() {
        let vars = json!({"name": "Asha", "n": 2, "q": "a \"b\" & c"});
        let scope = Scope { vars: vars.as_object().unwrap(), extra: vec![], clock: Clock::default() };
        assert_eq!(render("Hi {{ name }}, {{n * 2}} seats{{oops}}!", &scope), "Hi Asha, 4 seats!");
        assert_eq!(render("no {{closing", &scope), "no {{closing");
        assert_eq!(render_with("?q={{q}}", &scope, url_escape), "?q=a%20%22b%22%20%26%20c");
        assert_eq!(render_with("{\"q\":\"{{q}}\"}", &scope, json_escape), r#"{"q":"a \"b\" & c"}"#);
        assert_eq!(value("=n + 1", &scope), Ok(json!(3)));
        assert_eq!(value("{{n}} x", &scope), Ok(json!("2 x")));
    }

    #[test]
    fn fills_json() {
        let vars = json!({"choices": [{"id": "a", "label": "Yes"}, {"id": "b", "label": "No"}], "n": 2});
        let mut scope = Scope { vars: vars.as_object().unwrap(), extra: vec![], clock: Clock::default() };
        let tpl = json!({
            "n": "=n", "skip": "=missing", "keep": false, "text": "{{n}} options",
            "kb": {"$each": "choices", "$do": [{"text": "{{i + 1}}. {{it.label}}", "data": "=it.id"}]},
            "kind": {"$if": "len(choices) > 3", "$then": "list", "$else": "button"}
        });
        assert_eq!(
            fill(&tpl, &mut scope).unwrap(),
            json!({"n": 2, "keep": false, "text": "2 options", "kind": "button",
                "kb": [[{"text": "1. Yes", "data": "a"}], [{"text": "2. No", "data": "b"}]]})
        );
        assert!(scope.extra.is_empty());
        assert!(fill(&json!("=1 +"), &mut scope).is_err());
    }
}
