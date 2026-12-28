//! Tables: rows a flow finds, adds, changes and removes. The host keeps them.

use crate::engine::Test_;
use crate::expr::{is_empty, num, order, same, sorted, to_num, to_text, truthy};
use crate::text::fold;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::borrow::Cow;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    #[serde(default = "text")]
    pub kind: String,
}

fn text() -> String {
    "text".into()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Table {
    pub id: String,
    pub name: String,
    pub columns: Vec<Column>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<Map<String, Value>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub n: i64,
    pub doc: Map<String, Value>,
}

impl Row {
    pub fn show(&self) -> Value {
        let mut v = Map::new();
        v.insert("id".into(), self.n.into());
        v.extend(self.doc.clone());
        v.into()
    }
    pub fn get(&self, column: &str) -> Cow<'_, Value> {
        match column.trim() {
            "id" => Cow::Owned(self.n.into()),
            name => self.doc.get(name).map_or(Cow::Owned(Value::Null), Cow::Borrowed),
        }
    }
}

/// Rows from a file, with the numbers they had there. The others get new ones.
pub fn numbered(docs: Vec<Map<String, Value>>) -> Vec<Row> {
    let mut last = docs.iter().filter_map(|d| d.get("id")?.as_i64()).fold(0, i64::max);
    let mut seen = std::collections::HashSet::new();
    docs.into_iter()
        .map(|mut doc| {
            let own = doc.remove("id").and_then(|v| v.as_i64()).filter(|n| *n > 0 && seen.insert(*n));
            let n = own.unwrap_or_else(|| {
                last += 1;
                last
            });
            Row { n, doc }
        })
        .collect()
}

/// What a flow asks of a table.
#[derive(Debug, Default)]
pub struct Work {
    pub op: String,
    pub filters: Vec<Test_>,
    pub values: Map<String, Value>,
    pub sort: String,
    pub descending: bool,
    pub top: usize,
}

/// What it did to the rows, to be written down.
#[derive(Debug, Default, PartialEq)]
pub struct Changes {
    pub added: Vec<Row>,
    pub changed: Vec<Row>,
    pub removed: Vec<i64>,
}

impl Changes {
    /// For hosts that hold the rows in memory.
    pub fn apply(self, rows: &mut Vec<Row>) {
        for new in self.changed {
            if let Some(old) = rows.iter_mut().find(|r| r.n == new.n) {
                *old = new;
            }
        }
        rows.retain(|r| !self.removed.contains(&r.n));
        rows.extend(self.added);
    }
}

fn passes(row: &Row, t: &Test_) -> bool {
    let have = row.get(&t.column);
    let near = |v: &Value| fold(&to_text(v));
    match t.is.as_str() {
        "not" => !same(&have, &t.value),
        "contains" => near(&have).contains(&near(&t.value)),
        "less" => !is_empty(&have) && order(&have, &t.value).is_lt(),
        "more" => !is_empty(&have) && order(&have, &t.value).is_gt(),
        "atmost" => !is_empty(&have) && order(&have, &t.value).is_le(),
        "atleast" => !is_empty(&have) && order(&have, &t.value).is_ge(),
        "empty" => is_empty(&have),
        "filled" => !is_empty(&have),
        // "is" a list means "is one of".
        _ => match &t.value {
            Value::Array(any) => any.iter().any(|v| same(&have, v)),
            v => same(&have, v),
        },
    }
}

/// Whether a row meets all conditions. Ones without a column don't count.
pub fn fits(row: &Row, filters: &[Test_]) -> bool {
    filters.iter().all(|t| t.column.trim().is_empty() || passes(row, t))
}

/// Puts a value into the form its column keeps: a real number, or yes and no as true and false.
pub fn tidy(columns: &[Column], name: &str, v: Value) -> Value {
    let kind = columns.iter().find(|c| c.name == name).map_or("text", |c| c.kind.as_str());
    match (kind, &v) {
        ("number", Value::String(s)) if !s.trim().is_empty() => to_num(&s.trim().replace(',', "").into()).map_or(v, num),
        ("yesno", Value::String(s)) => match fold(s).trim() {
            "" => Value::Null,
            "yes" | "true" | "1" | "y" | "✓" | "x" => true.into(),
            "no" | "false" | "0" | "n" => false.into(),
            _ => truthy(&v).into(),
        },
        ("text", Value::Number(_)) => to_text(&v).into(),
        _ => v,
    }
}

/// Carries out one request on a table's rows. `next` is the number for a new row.
pub fn work(rows: &[Row], columns: &[Column], w: &Work, next: i64) -> (Value, Changes) {
    // Forgetting the condition must not change or remove every row there is.
    let blind = matches!(w.op.as_str(), "change" | "remove") && w.filters.iter().all(|t| t.column.trim().is_empty());
    let hits = || rows.iter().filter(|r| !blind && fits(r, &w.filters));
    let mut changes = Changes::default();
    let fill = |doc: &mut Map<String, Value>| {
        for (k, v) in w.values.iter().filter(|(k, _)| k.as_str() != "id") {
            doc.insert(k.clone(), tidy(columns, k, v.clone()));
        }
    };
    let result = match w.op.as_str() {
        "count" => hits().count().into(),
        "add" => {
            let mut doc = Map::new();
            fill(&mut doc);
            let row = Row { n: next, doc };
            let shown = row.show();
            changes.added.push(row);
            shown
        }
        "change" => {
            for r in hits() {
                let mut new = r.clone();
                fill(&mut new.doc);
                changes.changed.push(new);
            }
            changes.changed.len().into()
        }
        "remove" => {
            changes.removed = hits().map(|r| r.n).collect();
            changes.removed.len().into()
        }
        _ => {
            let mut found: Vec<&Row> = hits().collect();
            if !w.sort.trim().is_empty() {
                found = sorted(found, w.descending, |r| r.get(&w.sort).into_owned());
            } else if w.descending {
                found.reverse();
            }
            found.into_iter().take(w.top.clamp(1, 1000)).map(Row::show).collect()
        }
    };
    (result, changes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mixed_columns_have_one_order() {
        let find = |values: &[Value], descending| {
            let rows: Vec<Row> = values.iter().enumerate().map(|(i, v)| Row { n: i as i64 + 1, doc: Map::from_iter([("v".to_string(), v.clone())]) }).collect();
            let (found, _) = work(&rows, &[], &Work { op: "find".into(), sort: "v".into(), descending, top: 1000, ..Default::default() }, 0);
            found.as_array().unwrap().iter().map(|r| r["v"].clone()).collect::<Vec<_>>()
        };
        let mixed = [json!("1a"), json!(100), json!(""), json!("20"), json!("Room 9"), Value::Null, json!(9), json!("room 10")];
        assert_eq!(find(&mixed, false), [json!(9), json!("20"), json!(100), json!("1a"), json!("room 10"), json!("Room 9"), json!(""), Value::Null]);
        assert_eq!(find(&mixed, true), [json!("Room 9"), json!("room 10"), json!("1a"), json!(100), json!("20"), json!(9), json!(""), Value::Null]);
        // Many of them, in every order.
        let many: Vec<Value> =
            (0..900u64).map(|i| (i * 7919) % 200).map(|r| if r % 3 == 0 { r.into() } else { json!(format!("{r}{}", ["", "a", " b"][r as usize % 3])) }).collect();
        assert_eq!(find(&many, false).len(), 900);
    }

    fn shows() -> (Vec<Column>, Vec<Row>) {
        let columns = [("name", "text"), ("day", "date"), ("left", "number")].map(|(n, k)| Column { name: n.into(), kind: k.into() }).to_vec();
        let row = |n: i64, v: Value| Row { n, doc: v.as_object().unwrap().clone() };
        let rows = vec![
            row(1, json!({ "name": "Taramandal", "day": "2026-12-25", "left": 4 })),
            row(2, json!({ "name": "3D film", "day": "2026-12-24", "left": 0 })),
            row(3, json!({ "name": "Fun science", "day": "2026-12-26" })),
        ];
        (columns, rows)
    }

    fn ask(op: &str, filters: &[(&str, &str, Value)], extra: Work) -> (Value, Changes) {
        let (columns, rows) = shows();
        let filters = filters.iter().map(|(c, i, v)| Test_ { column: c.to_string(), is: i.to_string(), value: v.clone() }).collect();
        work(&rows, &columns, &Work { op: op.into(), filters, top: 10, ..extra }, 4)
    }

    #[test]
    fn rows_keep_their_numbers() {
        let docs = [json!({ "id": 7, "a": 1 }), json!({ "a": 2 }), json!({ "id": 7 }), json!({ "id": "x" })].map(|v| v.as_object().unwrap().clone());
        assert_eq!(numbered(docs.to_vec()).iter().map(|r| r.n).collect::<Vec<_>>(), [7, 8, 9, 10]);
        assert_eq!(numbered(vec![Map::new(), Map::new()]).iter().map(|r| r.n).collect::<Vec<_>>(), [1, 2]);
    }

    #[test]
    fn finds_rows() {
        let names = |v: Value| v.as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(names(ask("find", &[("left", "more", json!(0))], Work::default()).0), ["Taramandal"]);
        assert_eq!(names(ask("find", &[("name", "is", json!("taramandal"))], Work::default()).0), ["Taramandal"]);
        assert_eq!(names(ask("find", &[("name", "contains", json!("FILM"))], Work::default()).0), ["3D film"]);
        assert_eq!(names(ask("find", &[("left", "empty", Value::Null)], Work::default()).0), ["Fun science"]);
        assert_eq!(
            names(ask("find", &[("id", "is", json!([1, 3]))], Work { sort: "day".into(), descending: true, ..Default::default() }).0),
            ["Fun science", "Taramandal"]
        );
        assert_eq!(names(ask("find", &[], Work { sort: "day".into(), ..Default::default() }).0)[0], "3D film");
        assert_eq!(ask("count", &[("day", "atleast", json!("2026-12-25"))], Work::default()).0, 2);
    }

    #[test]
    fn changes_rows() {
        let set = |v: Value| Work { values: v.as_object().unwrap().clone(), ..Default::default() };
        let (n, c) = ask("change", &[("id", "is", json!(1)), ("left", "atleast", json!(3))], set(json!({ "left": "1" })));
        assert_eq!((n, c.changed[0].doc["left"].clone()), (json!(1), json!(1)));
        assert_eq!(ask("change", &[("id", "is", json!(2)), ("left", "atleast", json!(1))], set(json!({ "left": 0 }))).0, 0, "nobody gets a seat that isn't there");
        let (row, c) = ask("add", &[], set(json!({ "name": 12, "left": "1,200" })));
        assert_eq!(row, json!({ "id": 4, "name": "12", "left": 1200 }));
        assert_eq!(c.added.len(), 1);
        assert_eq!(ask("remove", &[("left", "is", json!(0))], Work::default()).1.removed, [2]);
    }
}
