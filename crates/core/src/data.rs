//! Working on a list step by step: filter, sort, group, join and the like.

use crate::engine::Test_;
use crate::expr::{eval_str, is_empty, list, num, order, sorted, to_num, to_text, truthy, Scope};
use crate::funcs::with_item;
use crate::model::{Op, Sum};
use crate::table::{fits, Row};
use crate::template::value;
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::HashMap;

/// The most entries a list may grow to.
const MAX_ROWS: usize = 200_000;

/// Carries out one after the other. An error names the step that went wrong.
pub fn work(rows: Vec<Value>, ops: &[Op], scope: &Scope) -> Result<Vec<Value>, String> {
    let mut rows = rows;
    for (i, op) in ops.iter().enumerate() {
        rows = one(rows, op, scope).map_err(|e| format!("{}. {}: {e}", i + 1, op.what))?;
        if rows.len() > MAX_ROWS {
            return Err(format!("{}. {}: the list got too long", i + 1, op.what));
        }
    }
    Ok(rows)
}

fn field<'v>(row: &'v Value, name: &str) -> Cow<'v, Value> {
    // `address.city` reaches inside.
    if let Some(v) = row.get(name) {
        return Cow::Borrowed(v);
    }
    let mut at = row;
    for part in name.split('.') {
        match at.get(part.trim()) {
            Some(v) => at = v,
            None => return Cow::Owned(Value::Null),
        }
    }
    Cow::Borrowed(at)
}

/// Equal values have equal keys, whatever their case, and 3 is "3".
fn key(v: &Value) -> String {
    match to_num(v) {
        Some(n) if !is_empty(v) => format!("n{n}"),
        _ => format!("t{}", crate::text::fold(&to_text(v))),
    }
}

fn keys(row: &Value, columns: &[String]) -> String {
    if columns.is_empty() {
        return key(row);
    }
    columns.iter().map(|c| key(&field(row, c))).collect::<Vec<_>>().join("\u{1}")
}

fn one(rows: Vec<Value>, op: &Op, scope: &Scope) -> Result<Vec<Value>, String> {
    let columns: Vec<String> = op.columns.iter().map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect();
    let count = |src: &str, otherwise: usize| -> Result<usize, String> {
        if src.trim().is_empty() {
            return Ok(otherwise);
        }
        let v = value(src, scope)?;
        to_num(&v).filter(|n| *n >= 0.0).map(|n| n as usize).ok_or_else(|| format!("\"{}\" is not a number", to_text(&v)))
    };
    Ok(match op.what.as_str() {
        "filter" => {
            let mut tests = Vec::new();
            for f in op.filters.iter().filter(|f| !f.column.trim().is_empty()) {
                tests.push(Test_ { column: f.column.trim().into(), is: f.is.clone(), value: value(&f.value, scope)? });
            }
            let mut out = Vec::new();
            for (i, it) in rows.into_iter().enumerate() {
                let doc: Map<String, Value> = tests.iter().map(|t| (t.column.clone(), field(&it, &t.column).into_owned())).collect();
                if !fits(&Row { n: i as i64 + 1, doc }, &tests) {
                    continue;
                }
                if op.expr.trim().is_empty() || truthy(&eval_str(op.expr.trim().trim_start_matches('='), &with_item(scope, &it, i))?) {
                    out.push(it);
                }
            }
            out
        }
        "sort" => {
            let mut with = Vec::with_capacity(rows.len());
            for (i, it) in rows.into_iter().enumerate() {
                let by = if op.expr.trim().is_empty() { vec![] } else { vec![eval_str(op.expr.trim().trim_start_matches('='), &with_item(scope, &it, i))?] };
                with.push((it, by));
            }
            let own =
                |(it, by): &(Value, Vec<Value>), n: usize| by.get(n).cloned().unwrap_or_else(|| columns.get(n).map_or_else(|| it.clone(), |c| field(it, c).into_owned()));
            // The last column first, because sorting keeps what was equal in its place.
            for n in (0..columns.len().max(1)).rev() {
                with = stable(with, op.descending, |x| own(x, n));
            }
            with.into_iter().map(|x| x.0).collect()
        }
        "limit" => rows.into_iter().skip(count(&op.skip, 0)?).take(count(&op.count, usize::MAX)?).collect(),
        "chunk" => rows.chunks(count(&op.count, 10)?.max(1)).map(Value::from).collect(),
        "unique" => {
            let mut seen = std::collections::HashSet::new();
            rows.into_iter().filter(|r| seen.insert(keys(r, &columns))).collect()
        }
        "pick" => {
            let mut out = Vec::with_capacity(rows.len());
            for (i, it) in rows.into_iter().enumerate() {
                let mut row = match &it {
                    Value::Object(m) if op.keep => m.clone(),
                    v if op.keep && !v.is_object() && !v.is_null() => Map::from_iter([("value".to_string(), v.clone())]),
                    _ => Map::new(),
                };
                if op.keep {
                    // With "keep", the columns named are the ones to leave out.
                    columns.iter().for_each(|c| {
                        row.remove(c);
                    });
                } else {
                    columns.iter().for_each(|c| {
                        row.insert(c.clone(), field(&it, c).into_owned());
                    });
                }
                let inner = with_item(scope, &it, i);
                for v in op.values.iter().filter(|v| !v.var.trim().is_empty()) {
                    row.insert(v.var.trim().into(), value(&v.value, &inner)?);
                }
                out.push(row.into());
            }
            out
        }
        "split" => {
            let Some(column) = columns.first() else { return Ok(rows.iter().flat_map(list).collect()) };
            let mut out = Vec::new();
            for it in rows {
                for part in list(&field(&it, column)) {
                    let mut row = it.as_object().cloned().unwrap_or_default();
                    row.insert(column.clone(), part);
                    out.push(row.into());
                }
            }
            out
        }
        "group" => {
            let mut order: Vec<(Value, Vec<Value>)> = Vec::new();
            let mut at: HashMap<String, usize> = HashMap::new();
            for it in rows {
                let k = if columns.is_empty() { String::new() } else { keys(&it, &columns) };
                let i = *at.entry(k).or_insert_with(|| {
                    order.push((it.clone(), vec![]));
                    order.len() - 1
                });
                order[i].1.push(it);
            }
            let counted = [Sum { name: "count".into(), ..Default::default() }];
            let sums = if op.sums.is_empty() { &counted[..] } else { &op.sums };
            let group = |(first, all): (Value, Vec<Value>)| {
                let mut row: Map<String, Value> = columns.iter().map(|c| (c.clone(), field(&first, c).into_owned())).collect();
                for s in sums {
                    let name = if s.name.trim().is_empty() { format!("{} {}", s.how, s.column).trim().to_string() } else { s.name.trim().into() };
                    row.insert(name, sum_up(&all, s));
                }
                Value::Object(row)
            };
            order.into_iter().map(group).collect()
        }
        "join" => {
            let other = list(&eval_str(op.list.trim().trim_start_matches('='), scope)?);
            let (own, theirs) = (op.key.trim(), if op.other.trim().is_empty() { op.key.trim() } else { op.other.trim() });
            if own.is_empty() {
                // Without a key, one list goes below the other.
                return Ok(rows.into_iter().chain(other).collect());
            }
            let mut index: HashMap<String, Vec<&Value>> = HashMap::new();
            for r in &other {
                let v = field(r, theirs);
                if !is_empty(&v) {
                    index.entry(key(&v)).or_default().push(r);
                }
            }
            let mut out = Vec::new();
            for it in rows {
                let v = field(&it, own).into_owned();
                let found = if is_empty(&v) { None } else { index.get(&key(&v)) };
                match (op.how.as_str(), found) {
                    ("missing", None) | ("left", None) => out.push(it),
                    ("missing", Some(_)) | (_, None) => {}
                    (_, Some(all)) => {
                        for more in all {
                            let mut row = it.as_object().cloned().unwrap_or_default();
                            for (k, v) in more.as_object().into_iter().flatten() {
                                // What the first list says stays.
                                row.entry(k.clone()).or_insert_with(|| v.clone());
                            }
                            out.push(row.into());
                        }
                    }
                }
                if out.len() > MAX_ROWS {
                    return Err("the list got too long".into());
                }
            }
            out
        }
        other => return Err(format!("there is nothing called \"{other}\"")),
    })
}

/// Like [`sorted`], which reverses equal entries when it goes downwards.
fn stable<T>(rows: Vec<T>, descending: bool, by: impl Fn(&T) -> Value) -> Vec<T> {
    if descending {
        let turned: Vec<T> = rows.into_iter().rev().collect();
        return sorted(turned, true, by);
    }
    sorted(rows, false, by)
}

fn sum_up(all: &[Value], s: &Sum) -> Value {
    let column = s.column.trim();
    let values = || all.iter().map(|r| if column.is_empty() { r.clone() } else { field(r, column).into_owned() }).filter(|v| !is_empty(v));
    let numbers = || values().filter_map(|v| to_num(&v));
    match s.how.as_str() {
        "sum" => num(numbers().sum()),
        "average" => {
            let n = numbers().count();
            if n == 0 {
                Value::Null
            } else {
                num(numbers().sum::<f64>() / n as f64)
            }
        }
        "smallest" => values().reduce(|a, b| if order(&b, &a).is_lt() { b } else { a }).unwrap_or(Value::Null),
        "largest" => values().reduce(|a, b| if order(&b, &a).is_gt() { b } else { a }).unwrap_or(Value::Null),
        "first" => values().next().unwrap_or(Value::Null),
        "last" => values().next_back().unwrap_or(Value::Null),
        "list" => values().collect(),
        _ => values().count().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expr::Clock;
    use serde_json::json;

    fn run(rows: Value, ops: Value) -> Value {
        let vars = json!({ "halls": [{ "hall": "Dome", "floor": 2 }, { "hall": "Lab", "floor": 1 }, { "hall": "dome", "floor": 3 }], "least": 10 });
        let scope = Scope { vars: vars.as_object().unwrap(), extra: vec![], clock: Clock { unix: 1_797_930_000, offset_min: 330 } };
        let ops: Vec<Op> = serde_json::from_value(ops).unwrap();
        work(list(&rows), &ops, &scope).map_or_else(Value::from, Value::from)
    }

    fn shows() -> Value {
        json!([
            { "show": "Stars", "hall": "dome", "seats": 30, "by": { "name": "Asha" }, "tags": ["night", "3D"] },
            { "show": "Rockets", "hall": "Dome", "seats": 5, "by": { "name": "Ravi" }, "tags": [] },
            { "show": "Magnets", "hall": "Lab", "seats": "12", "by": { "name": "asha" } },
        ])
    }

    #[test]
    fn filters_and_sorts() {
        assert_eq!(
            run(
                shows(),
                json!([{ "what": "filter", "filters": [{ "column": "seats", "is": "atleast", "value": "=least" }], "expr": "it.by.name == 'ASHA'" }, { "what": "pick", "keep": false, "columns": ["show"] }])
            ),
            json!([{ "show": "Stars" }, { "show": "Magnets" }])
        );
        let names = |ops: Value| run(shows(), ops).as_array().unwrap().iter().map(|r| r["show"].as_str().unwrap().chars().next().unwrap()).collect::<String>();
        assert_eq!(names(json!([{ "what": "sort", "columns": ["seats"] }])), "RMS");
        assert_eq!(names(json!([{ "what": "sort", "columns": ["hall", "seats"], "descending": true }])), "MSR");
        assert_eq!(names(json!([{ "what": "sort", "expr": "len(it.show)" }])), "SRM");
        assert_eq!(names(json!([{ "what": "sort", "columns": ["hall"], "descending": true }])), "MSR", "what is equal stays in its order");
        assert_eq!(names(json!([{ "what": "limit", "count": "1", "skip": "=1" }])), "R");
        assert_eq!(names(json!([{ "what": "unique", "columns": ["hall"] }])), "SM");
    }

    #[test]
    fn groups_and_joins() {
        let got = run(
            shows(),
            json!([{ "what": "group", "columns": ["hall"], "sums": [{ "name": "n" }, { "name": "seats", "how": "sum", "column": "seats" }, { "name": "best", "how": "largest", "column": "seats" }, { "how": "list", "column": "show" }] }]),
        );
        assert_eq!(
            got,
            json!([{ "hall": "dome", "n": 2, "seats": 35, "best": 30, "list show": ["Stars", "Rockets"] }, { "hall": "Lab", "n": 1, "seats": 12, "best": "12", "list show": ["Magnets"] }])
        );
        assert_eq!(run(shows(), json!([{ "what": "group", "sums": [{ "name": "mean", "how": "average", "column": "seats" }] }]))[0]["mean"], json!(47.0 / 3.0));
        let join = |how: &str| {
            run(
                shows(),
                json!([{ "what": "join", "list": "halls", "key": "hall", "how": how }, { "what": "pick", "keep": false, "values": [{ "var": "x", "value": "{{it.show}} {{it.floor}}" }] }]),
            )
        };
        assert_eq!(join("both"), json!([{ "x": "Stars 2" }, { "x": "Stars 3" }, { "x": "Rockets 2" }, { "x": "Rockets 3" }, { "x": "Magnets 1" }]));
        assert_eq!(join("missing"), json!([]));
        assert_eq!(run(json!([1, 2]), json!([{ "what": "join", "list": "[3]" }])), json!([1, 2, 3]));
        assert_eq!(run(json!([{ "h": "Pool" }]), json!([{ "what": "join", "list": "halls", "key": "h", "other": "hall", "how": "left" }])), json!([{ "h": "Pool" }]));
    }

    #[test]
    fn splits_and_adds_columns() {
        let got = run(
            shows(),
            json!([{ "what": "split", "columns": ["tags"] }, { "what": "pick", "keep": true, "columns": ["by", "hall", "seats"], "values": [{ "var": "n", "value": "=i" }, { "var": "left", "value": "=it.seats - 1" }] }]),
        );
        assert_eq!(got, json!([{ "show": "Stars", "tags": "night", "n": 1, "left": 29 }, { "show": "Stars", "tags": "3D", "n": 2, "left": 29 }]));
        assert_eq!(run(json!([[1, 2], [3]]), json!([{ "what": "split" }, { "what": "chunk", "count": "2" }])), json!([[1, 2], [3]]));
        assert_eq!(run(json!(["a"]), json!([{ "what": "pick", "values": [{ "var": "up", "value": "=upper(it)" }] }])), json!([{ "value": "a", "up": "A" }]));
    }

    #[test]
    fn mistakes_name_their_step() {
        assert_eq!(run(json!([1]), json!([{ "what": "limit" }, { "what": "filter", "expr": "it >" }])), json!("2. filter: expected a value (at character 5)"));
        assert_eq!(run(json!([1]), json!([{ "what": "limit", "count": "x" }])), json!("1. limit: \"x\" is not a number"));
        assert_eq!(run(json!([]), json!([{ "what": "nap" }])), json!("1. nap: there is nothing called \"nap\""));
    }
}
