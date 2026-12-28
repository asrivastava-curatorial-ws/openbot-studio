//! Tables: lists of rows that bots read and change, and that people edit like a spreadsheet.

use crate::app::App;
use crate::auth::{random_id, Editor, Operator};
use crate::bots::must_exist;
use crate::db::now;
use crate::error::{Error, Result};
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::Json;
pub use openbot_core::convert::{read_csv, write_csv};
use openbot_core::engine::Test_;
use openbot_core::expr::{sorted, to_num, to_text};
pub use openbot_core::table::{fits, numbered, tidy, work, Changes, Column, Row, Table, Work};
use openbot_core::text::fold;
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, Visitor};
use serde::Deserialize;
use serde_json::{json, Map, Value};

pub const MAX_ROWS: usize = 100_000;
const KINDS: [&str; 7] = ["text", "number", "date", "time", "yesno", "image", "link"];

fn columns(db: &Connection, bot: &str, table: &str) -> Result<Vec<Column>> {
    // Steps name a table by its id, imported bots and people by its name.
    let row: Option<String> = db.query_row("SELECT columns FROM tables WHERE bot = ?1 AND id = ?2", [bot, table], |r| r.get(0)).optional()?;
    Ok(serde_json::from_str(&row.ok_or_else(|| Error::missing("That table"))?)?)
}

fn rows(db: &Connection, bot: &str, table: &str) -> Result<Vec<Row>> {
    let mut q = db.prepare_cached("SELECT n, doc FROM rows WHERE bot = ?1 AND tbl = ?2 ORDER BY n")?;
    let found = q.query([bot, table])?;
    collect(found)
}

fn collect(mut found: rusqlite::Rows) -> Result<Vec<Row>> {
    let mut out = Vec::new();
    while let Some(r) = found.next()? {
        out.push(Row { n: r.get(0)?, doc: serde_json::from_str(r.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?)? });
    }
    Ok(out)
}

/// The rows that a step is about, in the order of their numbers. Of the others only what the conditions
/// ask for is read, because tables grow over the years, and visitors wait.
fn rows_for(db: &Connection, bot: &str, table: &str, w: &Work) -> Result<Vec<Row>> {
    let filters: Vec<&Test_> = w.filters.iter().filter(|t| !t.column.trim().is_empty()).collect();
    let latest = w.op == "find" && w.descending && w.sort.trim().is_empty();
    let enough = if w.op == "find" && w.sort.trim().is_empty() { w.top.clamp(1, 1000) } else { usize::MAX };
    let mut found = Vec::new();
    let mut take = |n: i64, doc: &str| -> Result<bool> {
        if !filters.is_empty() {
            let mut part = serde_json::Deserializer::from_str(doc);
            let doc = Only(&filters).deserialize(&mut part)?;
            if !fits(&Row { n, doc }, &w.filters) {
                return Ok(false);
            }
        }
        found.push(Row { n, doc: serde_json::from_str(doc)? });
        Ok(found.len() >= enough)
    };
    // A row's number leads straight to it.
    if let Some(t) = filters.iter().find(|t| t.column.trim() == "id" && t.is == "is") {
        let mut ids: Vec<i64> = openbot_core::expr::list(&t.value).iter().filter_map(to_num).filter(|n| n.fract() == 0.0).map(|n| n as i64).collect();
        ids.sort_unstable();
        ids.dedup();
        let mut q = db.prepare_cached("SELECT doc FROM rows WHERE bot = ?1 AND tbl = ?2 AND n = ?3")?;
        for n in ids {
            if let Some(doc) = q.query_row(params![bot, table, n], |r| r.get::<_, String>(0)).optional()? {
                take(n, &doc)?;
            }
        }
    } else {
        let mut q = db.prepare_cached(if latest {
            "SELECT n, doc FROM rows WHERE bot = ?1 AND tbl = ?2 ORDER BY n DESC"
        } else {
            "SELECT n, doc FROM rows WHERE bot = ?1 AND tbl = ?2 ORDER BY n"
        })?;
        let mut rows = q.query([bot, table])?;
        while let Some(r) = rows.next()? {
            if take(r.get(0)?, r.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?)? {
                break;
            }
        }
    }
    if latest {
        found.sort_by_key(|r| r.n);
    }
    Ok(found)
}

/// Reads a row, but keeps only the columns that some conditions are about.
struct Only<'a>(&'a [&'a Test_]);

impl<'de> DeserializeSeed<'de> for Only<'_> {
    type Value = Map<String, Value>;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<Self::Value, D::Error> {
        d.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Only<'_> {
    type Value = Map<String, Value>;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a row")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut row: A) -> std::result::Result<Self::Value, A::Error> {
        let mut kept = Map::new();
        while let Some(wanted) = row.next_key_seed(Wanted(self.0))? {
            match wanted {
                Some(column) => _ = kept.insert(column.into(), row.next_value()?),
                None => _ = row.next_value::<IgnoredAny>()?,
            }
        }
        Ok(kept)
    }
}

/// A column's name, if some condition is about it.
struct Wanted<'a>(&'a [&'a Test_]);

impl<'de, 'a> DeserializeSeed<'de> for Wanted<'a> {
    type Value = Option<&'a str>;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<Self::Value, D::Error> {
        d.deserialize_str(self)
    }
}

impl<'a> Visitor<'_> for Wanted<'a> {
    type Value = Option<&'a str>;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a column's name")
    }
    fn visit_str<E>(self, name: &str) -> std::result::Result<Self::Value, E> {
        Ok(self.0.iter().map(|t| t.column.trim()).find(|c| *c == name))
    }
}

/// New rows without a number get the next one. A number is never given twice, because people write
/// down booking numbers.
fn save(tx: &Transaction, bot: &str, table: &str, changes: &Changes) -> Result<Vec<i64>> {
    let mut ids = Vec::new();
    if !changes.added.is_empty() {
        let mut next: i64 = tx.query_row("SELECT next FROM tables WHERE bot = ?1 AND id = ?2", [bot, table], |r| r.get(0))?;
        for r in &changes.added {
            let n = if r.n > 0 { r.n } else { next };
            next = next.max(n + 1);
            tx.prepare_cached("INSERT INTO rows (bot, tbl, n, at, doc) VALUES (?1, ?2, ?3, ?4, ?5)")?.execute(params![bot, table, n, now(), json!(r.doc).to_string()])?;
            ids.push(n);
        }
        tx.execute("UPDATE tables SET next = ?1 WHERE bot = ?2 AND id = ?3", params![next, bot, table])?;
    }
    for r in &changes.changed {
        let sql = "UPDATE rows SET doc = ?1, at = ?2 WHERE bot = ?3 AND tbl = ?4 AND n = ?5";
        tx.prepare_cached(sql)?.execute(params![json!(r.doc).to_string(), now(), bot, table, r.n])?;
    }
    for n in &changes.removed {
        tx.prepare_cached("DELETE FROM rows WHERE bot = ?1 AND tbl = ?2 AND n = ?3")?.execute(params![bot, table, n])?;
    }
    Ok(ids)
}

/// A step's request, done in one go so that two visitors can't take the same seat.
pub fn run(app: &App, bot: &str, table: &str, w: &Work) -> Result<Value> {
    run_for(app, bot, table, w, 0)
}

/// Like [`run`], for work that other work started. `deep` keeps the two from starting each other for ever.
pub fn run_for(app: &App, bot: &str, table: &str, w: &Work, deep: u64) -> Result<Value> {
    let db = app.db();
    let mut db = db.get();
    let tx = db.transaction()?;
    let columns = columns(&tx, bot, table)?;
    let rows = if w.op == "add" {
        room(&tx, bot, table, 1)?;
        vec![]
    } else {
        rows_for(&tx, bot, table, w)?
    };
    let (mut result, changes) = work(&rows, &columns, w, 0);
    let ids = save(&tx, bot, table, &changes)?;
    if let Some(id) = ids.first() {
        result["id"] = (*id).into();
    }
    tx.commit()?;
    drop(db);
    if changes != Changes::default() {
        app.tell(json!({ "t": "rows", "bot": bot, "table": table }));
        let gone = rows.iter().filter(|r| changes.removed.contains(&r.n));
        let (how, touched): (&str, Vec<Value>) = match w.op.as_str() {
            "add" => ("add", vec![result.clone()]),
            "change" => ("change", changes.changed.iter().map(Row::show).collect()),
            _ => ("remove", gone.map(Row::show).collect()),
        };
        crate::runs::rows_changed(app, bot, table, how, &touched, deep);
    }
    Ok(result)
}

fn room(db: &Connection, bot: &str, table: &str, more: usize) -> Result<()> {
    let have: i64 = db.query_row("SELECT count(*) FROM rows WHERE bot = ?1 AND tbl = ?2", [bot, table], |r| r.get(0))?;
    if have as usize + more > MAX_ROWS {
        return Err(Error::bad(format!("A table can have up to {MAX_ROWS} rows.")));
    }
    Ok(())
}

/// Tables with their rows, for files, copies and tests.
pub fn all(app: &App, bot: &str, with_rows: bool) -> Result<Vec<Table>> {
    let db = app.db();
    let db = db.get();
    let mut q = db.prepare("SELECT id, name, columns FROM tables WHERE bot = ?1 ORDER BY created, id")?;
    let heads = q.query_map([bot], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    heads
        .into_iter()
        .map(|(id, name, columns)| {
            let shown = |r: Row| r.show().as_object().cloned().unwrap_or_default();
            let rows = if with_rows { rows(&db, bot, &id)?.into_iter().map(shown).collect() } else { vec![] };
            Ok(Table { columns: serde_json::from_str(&columns)?, id, name, rows })
        })
        .collect()
}

/// Adds tables from a file. Ones that are already there keep the rows people have entered since.
pub fn install(app: &App, bot: &str, tables: &[Table]) -> Result<()> {
    let db = app.db();
    let mut db = db.get();
    let tx = db.transaction()?;
    for t in tables {
        let new = tx.execute(
            "INSERT OR IGNORE INTO tables (bot, id, name, columns, created) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![bot, t.id, t.name, serde_json::to_string(&t.columns)?, now()],
        )?;
        if new == 0 {
            // Columns the new version of the bot needs.
            let mut have = columns(&tx, bot, &t.id)?;
            have.extend(t.columns.iter().filter(|c| !have.iter().any(|h| h.name == c.name)).cloned().collect::<Vec<_>>());
            tx.execute("UPDATE tables SET columns = ?1 WHERE bot = ?2 AND id = ?3", params![serde_json::to_string(&have)?, bot, t.id])?;
            continue;
        }
        let added = numbered(t.rows.clone());
        save(&tx, bot, &t.id, &Changes { added, ..Default::default() })?;
    }
    tx.commit()?;
    Ok(())
}

// ---- Handlers ----------------------------------------------------------------------------------

fn tidy_columns(columns: Vec<Column>) -> Result<Vec<Column>> {
    let mut out: Vec<Column> = Vec::new();
    for c in columns {
        let name = c.name.trim().to_string();
        let ok = name.starts_with(|c: char| c.is_alphabetic() || c == '_') && name.chars().all(openbot_core::expr::is_name_char);
        if !ok || name == "id" {
            return Err(Error::bad(format!("\"{name}\" can't be a column name. Use letters, digits and _, and start with a letter.")));
        }
        if out.iter().any(|o| o.name == name) {
            return Err(Error::bad(format!("There are two columns called \"{name}\".")));
        }
        let kind = if KINDS.contains(&c.kind.as_str()) { c.kind } else { "text".into() };
        out.push(Column { name, kind });
    }
    if out.is_empty() || out.len() > 60 {
        return Err(Error::bad("A table needs 1 to 60 columns."));
    }
    Ok(out)
}

pub async fn list(State(app): State<App>, Operator(_): Operator, Path(bot): Path<String>) -> Result<Json<Value>> {
    let tables = all(&app, &bot, false)?;
    let db = app.db();
    let db = db.get();
    let count = |t: &Table| db.query_row("SELECT count(*) FROM rows WHERE bot = ?1 AND tbl = ?2", [&bot, &t.id], |r| r.get::<_, i64>(0)).unwrap_or(0);
    Ok(Json(tables.iter().map(|t| json!({ "id": t.id, "name": t.name, "columns": t.columns, "rows": count(t) })).collect()))
}

#[derive(Deserialize)]
pub struct NewTable {
    name: String,
    columns: Vec<Column>,
}

pub async fn create(State(app): State<App>, Editor(me): Editor, Path(bot): Path<String>, Json(body): Json<NewTable>) -> Result<Json<Value>> {
    must_exist(&app, &bot)?;
    let name: String = body.name.trim().chars().take(60).collect();
    if name.is_empty() {
        return Err(Error::bad("Give the table a name."));
    }
    // Without any columns, the file that fills it brings them.
    let columns = if body.columns.is_empty() { vec![] } else { tidy_columns(body.columns)? };
    let table = Table { id: random_id()[..10].into(), name, columns, rows: vec![] };
    install(&app, &bot, std::slice::from_ref(&table))?;
    app.db().log(&me.name, "added table", &format!("{bot}: {}", table.name));
    app.tell(json!({ "t": "rows", "bot": bot, "table": table.id }));
    Ok(Json(json!({ "id": table.id })))
}

#[derive(Deserialize)]
pub struct EditTable {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    columns: Option<Vec<NewColumn>>,
}

#[derive(Deserialize)]
struct NewColumn {
    name: String,
    /// Text, unless it is one of the known kinds.
    #[serde(default)]
    kind: String,
    /// What it was called before, so its values move along.
    #[serde(default)]
    was: String,
}

pub async fn edit(State(app): State<App>, Editor(me): Editor, Path((bot, id)): Path<(String, String)>, Json(body): Json<EditTable>) -> Result<Json<Value>> {
    {
        let db = app.db();
        let mut db = db.get();
        let tx = db.transaction()?;
        let old = columns(&tx, &bot, &id)?;
        if let Some(name) = body.name.map(|n| n.trim().chars().take(60).collect::<String>()).filter(|n| !n.is_empty()) {
            tx.execute("UPDATE tables SET name = ?1 WHERE bot = ?2 AND id = ?3", params![name, bot, id])?;
        }
        if let Some(list) = body.columns {
            let was: Vec<String> = list.iter().map(|c| if c.was.is_empty() { c.name.trim().to_string() } else { c.was.clone() }).collect();
            let new = tidy_columns(list.into_iter().map(|c| Column { name: c.name, kind: c.kind }).collect())?;
            tx.execute("UPDATE tables SET columns = ?1 WHERE bot = ?2 AND id = ?3", params![serde_json::to_string(&new)?, bot, id])?;
            let same = old.len() == new.len() && new.iter().zip(&was).all(|(c, w)| c.name == *w && old.contains(c));
            if !same {
                let changed = rows(&tx, &bot, &id)?
                    .into_iter()
                    .map(|r| {
                        let doc = new.iter().zip(&was).filter_map(|(c, w)| Some((c.name.clone(), tidy(&new, &c.name, r.doc.get(w)?.clone())))).collect();
                        Row { n: r.n, doc }
                    })
                    .collect();
                save(&tx, &bot, &id, &Changes { changed, ..Default::default() })?;
            }
        }
        tx.commit()?;
    }
    app.db().log(&me.name, "changed table", &format!("{bot}: {id}"));
    app.tell(json!({ "t": "rows", "bot": bot, "table": id }));
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete(State(app): State<App>, Editor(me): Editor, Path((bot, id)): Path<(String, String)>) -> Result<Json<Value>> {
    let db = app.db();
    let name: Option<String> = db.get().query_row("DELETE FROM tables WHERE bot = ?1 AND id = ?2 RETURNING name", [&bot, &id], |r| r.get(0)).optional()?;
    db.log(&me.name, "deleted table", &format!("{bot}: {}", name.ok_or_else(|| Error::missing("That table"))?));
    app.tell(json!({ "t": "rows", "bot": bot, "table": id }));
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Look {
    q: String,
    sort: String,
    descending: bool,
    from: usize,
    count: usize,
}

pub async fn read(State(app): State<App>, Operator(_): Operator, Path((bot, id)): Path<(String, String)>, Query(look): Query<Look>) -> Result<Json<Value>> {
    let db = app.db();
    let db = db.get();
    let columns = columns(&db, &bot, &id)?;
    let count = if look.count == 0 { 100 } else { look.count.min(1000) };
    let q = fold(look.q.trim());
    if q.is_empty() && look.sort.is_empty() {
        let total: i64 = db.query_row("SELECT count(*) FROM rows WHERE bot = ?1 AND tbl = ?2", [&bot, &id], |r| r.get(0))?;
        let way = if look.descending { "DESC" } else { "ASC" };
        let mut page = db.prepare(&format!("SELECT n, doc FROM rows WHERE bot = ?1 AND tbl = ?2 ORDER BY n {way} LIMIT {count} OFFSET {}", look.from))?;
        let list = collect(page.query([&bot, &id])?)?;
        return Ok(Json(json!({ "columns": columns, "rows": list.iter().map(Row::show).collect::<Value>(), "total": total })));
    }
    let mut found = rows(&db, &bot, &id)?;
    if !q.is_empty() {
        found.retain(|r| r.doc.values().any(|v| fold(&to_text(v)).contains(&q)));
    }
    if !look.sort.is_empty() {
        found = sorted(found, look.descending, |r| r.get(&look.sort).into_owned());
    } else if look.descending {
        found.reverse();
    }
    let total = found.len();
    let list: Vec<Value> = found.iter().skip(look.from).take(count).map(Row::show).collect();
    Ok(Json(json!({ "columns": columns, "rows": list, "total": total })))
}

/// Adds a row, or changes one when `id` is given.
#[derive(Deserialize)]
#[serde(untagged)]
pub enum Given {
    One(Map<String, Value>),
    Many(Vec<Map<String, Value>>),
}

/// Adds a row, or changes the one with this `id`. Takes a list of rows as well.
pub async fn put(State(app): State<App>, Operator(_): Operator, Path((bot, id)): Path<(String, String)>, Json(body): Json<Given>) -> Result<Json<Value>> {
    let known = columns(&app.db().get(), &bot, &id)?;
    Ok(Json(match body {
        Given::One(row) => put_one(&app, &bot, &id, &known, row)?,
        Given::Many(rows) => rows.into_iter().map(|row| put_one(&app, &bot, &id, &known, row)).collect::<Result<Vec<_>>>()?.into(),
    }))
}

fn put_one(app: &App, bot: &str, id: &str, known: &[Column], mut body: Map<String, Value>) -> Result<Value> {
    let n = body.remove("id").as_ref().and_then(to_num).unwrap_or(0.0) as i64;
    if let Some(k) = body.keys().find(|k| !known.iter().any(|c| c.name == **k)) {
        return Err(Error::bad(format!("The table has no column \"{k}\".")));
    }
    let filters = if n > 0 { vec![Test_ { column: "id".into(), is: "is".into(), value: n.into() }] } else { vec![] };
    let op = if n > 0 { "change" } else { "add" };
    let result = run(app, bot, id, &Work { op: op.into(), filters, values: body, ..Default::default() })?;
    if n > 0 && result == json!(0) {
        return Err(Error::missing("That row"));
    }
    Ok(if n > 0 { json!({ "id": n }) } else { result })
}

#[derive(Deserialize)]
pub struct Rows {
    ids: Vec<i64>,
}

pub async fn remove(State(app): State<App>, Operator(me): Operator, Path((bot, id)): Path<(String, String)>, Json(body): Json<Rows>) -> Result<Json<Value>> {
    let filters = vec![Test_ { column: "id".into(), is: "is".into(), value: body.ids.into() }];
    let n = run(&app, &bot, &id, &Work { op: "remove".into(), filters, ..Default::default() })?;
    app.db().log(&me.name, "deleted rows", &format!("{bot}: {n}"));
    Ok(Json(json!({ "removed": n })))
}

pub async fn export(State(app): State<App>, Operator(_): Operator, Path((bot, id)): Path<(String, String)>) -> Result<Response> {
    let headers = [(header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{bot}-table.csv\""))];
    let file = tokio::task::spawn_blocking(move || -> Result<String> {
        let db = app.db().aside()?;
        let columns = columns(&db, &bot, &id)?;
        let mut out = vec![columns.iter().map(|c| c.name.clone()).collect::<Vec<_>>()];
        out.extend(rows(&db, &bot, &id)?.iter().map(|r| columns.iter().map(|c| to_text(&r.get(&c.name))).collect()));
        Ok(write_csv(&out))
    });
    Ok((headers, file.await??).into_response())
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Import {
    /// Replace the rows that are there.
    replace: bool,
}

/// Reads rows from a CSV file whose first line names the columns. New columns are added.
pub async fn import(State(app): State<App>, Editor(me): Editor, Path((bot, id)): Path<(String, String)>, Query(q): Query<Import>, body: Bytes) -> Result<Json<Value>> {
    let mut lines = read_csv(&crate::knowledge::decode(&body)?).into_iter();
    let head: Vec<String> = lines.next().unwrap_or_default().iter().map(|h| column_name(h)).collect();
    let docs: Vec<Vec<String>> = lines.filter(|l| l.iter().any(|c| !c.trim().is_empty())).collect();
    if head.iter().all(String::is_empty) || docs.is_empty() {
        return Err(Error::bad("The first line of the file must name the columns, with a row on each line below it."));
    }
    let n = docs.len();
    {
        let db = app.db();
        let mut db = db.get();
        let tx = db.transaction()?;
        let mut known = columns(&tx, &bot, &id)?;
        for (i, name) in head.iter().enumerate().filter(|(_, h)| !h.is_empty() && *h != "id") {
            if !known.iter().any(|c| c.name == *name) {
                let kind = guess_kind(docs.iter().filter_map(|d| d.get(i)).map(String::as_str));
                known.push(Column { name: name.clone(), kind });
            }
        }
        let known = tidy_columns(known)?;
        tx.execute("UPDATE tables SET columns = ?1 WHERE bot = ?2 AND id = ?3", params![serde_json::to_string(&known)?, bot, id])?;
        if q.replace {
            tx.execute("DELETE FROM rows WHERE bot = ?1 AND tbl = ?2", [&bot, &id])?;
        }
        room(&tx, &bot, &id, n)?;
        let row = |d: &Vec<String>| {
            let doc = head.iter().zip(d).filter(|(h, v)| !h.is_empty() && *h != "id" && !v.trim().is_empty());
            Row { n: 0, doc: doc.map(|(h, v)| (h.clone(), tidy(&known, h, v.trim().into()))).collect() }
        };
        save(&tx, &bot, &id, &Changes { added: docs.iter().map(row).collect(), ..Default::default() })?;
        tx.commit()?;
    }
    app.db().log(&me.name, "imported rows", &format!("{bot}: {n}"));
    app.tell(json!({ "t": "rows", "bot": bot, "table": id }));
    Ok(Json(json!({ "rows": n })))
}

/// "Seats left" becomes `seats_left`.
pub fn column_name(s: &str) -> String {
    let clean: String = s.trim().chars().map(|c| if openbot_core::expr::is_name_char(c) { c } else { '_' }).collect();
    let clean = clean.trim_matches('_').to_lowercase();
    if clean.starts_with(|c: char| c.is_numeric()) {
        format!("_{clean}")
    } else {
        clean
    }
}

pub fn guess_kind<'a>(values: impl Iterator<Item = &'a str>) -> String {
    let filled: Vec<&str> = values.map(str::trim).filter(|v| !v.is_empty()).take(200).collect();
    let all = |f: &dyn Fn(&str) -> bool| !filled.is_empty() && filled.iter().all(|v| f(v));
    let kind = if all(&|v| ["yes", "no", "true", "false"].contains(&v.to_lowercase().as_str())) {
        "yesno"
    } else if all(&|v| v.replace(',', "").parse::<f64>().is_ok() && !(v.len() > 1 && v.starts_with('0') && !v.starts_with("0."))) {
        "number"
    } else if all(&|v| openbot_core::values::parse_iso(v).is_some()) {
        "date"
    } else if all(&|v| v.starts_with("https://") || v.starts_with("http://")) {
        "link"
    } else {
        "text"
    };
    kind.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reading only what the conditions need gives the same as reading everything.
    #[test]
    fn short_cuts_find_the_same_rows() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE tables (bot TEXT, id TEXT, next INTEGER); INSERT INTO tables VALUES ('b', 't', 1);
             CREATE TABLE rows (bot TEXT, tbl TEXT, n INTEGER, at INTEGER, doc TEXT);",
        )
        .unwrap();
        let docs = (0..60i64).map(|i| {
            let day = format!("2026-12-{:02}", i % 28 + 1);
            let doc =
                json!({ "day": day, "people": i % 7, "name": (["Asha", "ರವಿ", "asha", "O\"Neil\n"][i as usize % 4]), "note": { "deep": [i, "x"] }, "ದಿನ": i % 3 == 0 });
            doc.as_object().unwrap().clone()
        });
        let added = numbered(docs.collect());
        let tx = db.transaction().unwrap();
        save(&tx, "b", "t", &Changes { added, ..Default::default() }).unwrap();
        tx.commit().unwrap();
        let all = rows(&db, "b", "t").unwrap();
        assert_eq!(all.len(), 60);
        let test = |column: &str, is: &str, value: Value| Test_ { column: column.into(), is: is.into(), value };
        let conditions = [
            vec![],
            vec![test("", "is", "x".into())],
            vec![test("name", "is", "ASHA".into())],
            vec![test(" name ", "contains", "neil".into()), test("people", "atleast", "3".into())],
            vec![test("day", "less", "2026-12-05".into())],
            vec![test("ದಿನ", "is", true.into()), test("day", "not", "2026-12-01".into())],
            vec![test("nothing", "empty", Value::Null)],
            vec![test("nothing", "filled", Value::Null)],
            vec![test("id", "is", "12".into())],
            vec![test("id", "is", json!([3, "5", 5, 700, "K1", 2.5])), test("people", "is", 2.into())],
            vec![test("id", "is", "K12".into())],
            vec![test("id", "more", 55.into())],
            vec![test("name", "is", json!(["asha", "ರವಿ"]))],
        ];
        for filters in conditions {
            for (op, sort, descending, top) in [
                ("find", "", false, 5),
                ("find", "", true, 5),
                ("find", "", false, 1000),
                ("find", "day", true, 3),
                ("count", "", false, 0),
                ("change", "", false, 0),
                ("remove", "", true, 1),
            ] {
                let w = Work { op: op.into(), filters: filters.clone(), values: Map::from_iter([("people".into(), 9.into())]), sort: sort.into(), descending, top };
                let short = work(&rows_for(&db, "b", "t", &w).unwrap(), &[], &w, 0);
                assert_eq!(short, work(&all, &[], &w, 0), "{w:?}");
            }
        }
    }

    #[test]
    fn csv_files() {
        let lines = read_csv("Name;Seats left\n\"A \"\"B\"\"; C\";12\r\nಉಗಿ;3");
        assert_eq!(lines, [["Name", "Seats left"], ["A \"B\"; C", "12"], ["ಉಗಿ", "3"]]);
        assert_eq!(column_name(" Seats left (max.) "), "seats_left__max");
        assert_eq!(column_name("2nd"), "_2nd");
        let text = write_csv(&[vec!["=1+1".into(), "-5".into(), "a,b".into()]]);
        assert_eq!(text, "\u{FEFF}'=1+1,-5,\"a,b\"\r\n");
        assert_eq!(guess_kind(["1", "2,000"].into_iter()), "number");
        assert_eq!(guess_kind(["0801234567"].into_iter()), "text", "a phone number keeps its first zero");
        assert_eq!(guess_kind(["2026-01-05", ""].into_iter()), "date");
    }
}
