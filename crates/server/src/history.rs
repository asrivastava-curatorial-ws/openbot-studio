//! Every version of a bot while it is being edited, and comments on its steps.

use crate::app::App;
use crate::auth::{random_id, Editor, Operator, Role};
use crate::bots;
use crate::db::now;
use crate::error::{Error, Result};
use axum::extract::{Path, State};
use axum::Json;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use openbot_core::Bot;
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{Read, Write};

/// Changes by one person within this many seconds of each other make one entry.
const TOGETHER: i64 = 300;
/// But an entry never spans more than this.
const LONGEST: i64 = 1800;

fn pack(doc: &Value) -> Result<Vec<u8>> {
    let mut z = ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    z.write_all(doc.to_string().as_bytes())?;
    Ok(z.finish()?)
}

fn unpack(bytes: &[u8]) -> Result<Value> {
    let mut json = Vec::new();
    ZlibDecoder::new(bytes).read_to_end(&mut json)?;
    Ok(serde_json::from_slice(&json)?)
}

/// Keeps the state after a change.
pub fn keep(app: &App, bot: &str, rev: i64, who: &str, doc: &Value) -> Result<()> {
    let blob = pack(doc)?;
    let db = app.db();
    let db = db.get();
    let last: Option<(i64, i64, i64, String, String)> = db
        .prepare_cached("SELECT n, began, at, who, note FROM history WHERE bot = ?1 ORDER BY n DESC LIMIT 1")?
        .query_row([bot], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        .optional()?;
    match last {
        Some((n, began, at, by, note)) if by == who && note.is_empty() && now() - at < TOGETHER && now() - began < LONGEST => {
            db.prepare_cached("UPDATE history SET rev = ?1, at = ?2, doc = ?3 WHERE n = ?4")?.execute(params![rev, now(), blob, n])?;
        }
        _ => {
            db.prepare_cached("INSERT INTO history (bot, rev, began, at, who, doc) VALUES (?1, ?2, ?3, ?3, ?4, ?5)")?.execute(params![bot, rev, now(), who, blob])?;
        }
    }
    Ok(())
}

/// Names the newest entry, so that it stands out and is kept.
pub fn name_last(app: &App, bot: &str, note: &str) {
    let sql = "UPDATE history SET note = ?1 WHERE n = (SELECT max(n) FROM history WHERE bot = ?2) AND note = ''";
    if let Err(e) = app.db().get().execute(sql, params![note, bot]) {
        tracing::warn!("naming a version: {e}");
    }
}

pub async fn list(State(app): State<App>, Editor(_): Editor, Path(bot): Path<String>) -> Result<Json<Value>> {
    let db = app.db();
    let db = db.get();
    let mut q = db.prepare("SELECT n, began, at, who, note, length(doc) FROM history WHERE bot = ?1 ORDER BY n DESC LIMIT 400")?;
    let rows = q.query_map([bot], |r| {
        Ok(json!({ "n": r.get::<_, i64>(0)?, "began": r.get::<_, i64>(1)?, "at": r.get::<_, i64>(2)?, "who": r.get::<_, String>(3)?, "note": r.get::<_, String>(4)? }))
    })?;
    Ok(Json(rows.collect::<rusqlite::Result<Vec<_>>>()?.into()))
}

fn read(app: &App, bot: &str, n: i64) -> Result<Value> {
    let blob: Option<Vec<u8>> = app.db().get().query_row("SELECT doc FROM history WHERE bot = ?1 AND n = ?2", params![bot, n], |r| r.get(0)).optional()?;
    unpack(&blob.ok_or_else(|| Error::missing("That version"))?)
}

pub async fn get(State(app): State<App>, Editor(_): Editor, Path((bot, n)): Path<(String, i64)>) -> Result<Json<Value>> {
    Ok(Json(read(&app, &bot, n)?))
}

#[derive(Deserialize)]
pub struct Change {
    #[serde(default)]
    note: Option<String>,
    /// Bring this version back into the editor.
    #[serde(default)]
    restore: bool,
}

pub async fn change(State(app): State<App>, Editor(me): Editor, Path((bot, n)): Path<(String, i64)>, Json(body): Json<Change>) -> Result<Json<Value>> {
    if let Some(note) = body.note {
        let note: String = note.trim().chars().take(120).collect();
        app.db().get().execute("UPDATE history SET note = ?1 WHERE bot = ?2 AND n = ?3", params![note, bot, n])?;
    }
    if body.restore {
        let old: Bot = serde_json::from_value(read(&app, &bot, n)?)?;
        bots::replace(&app, &me.name, &bot, &old)?;
        app.db().log(&me.name, "restored to editor", &format!("{bot}, an earlier state"));
    }
    Ok(Json(json!({ "ok": true })))
}

// ---- Comments ----------------------------------------------------------------------------------

pub async fn comments(State(app): State<App>, Operator(_): Operator, Path(bot): Path<String>) -> Result<Json<Value>> {
    let db = app.db();
    let db = db.get();
    let mut q = db.prepare("SELECT id, node, parent, at, who, text, done FROM comments WHERE bot = ?1 ORDER BY at, rowid LIMIT 2000")?;
    let rows = q.query_map([bot], |r| {
        Ok(json!({
            "id": r.get::<_, String>(0)?, "node": r.get::<_, String>(1)?, "parent": r.get::<_, String>(2)?, "at": r.get::<_, i64>(3)?,
            "who": r.get::<_, String>(4)?, "text": r.get::<_, String>(5)?, "done": r.get::<_, bool>(6)?,
        }))
    })?;
    Ok(Json(rows.collect::<rusqlite::Result<Vec<_>>>()?.into()))
}

#[derive(Deserialize)]
pub struct NewComment {
    /// The step it is about, or empty for the bot as a whole.
    #[serde(default)]
    node: String,
    #[serde(default)]
    parent: String,
    text: String,
}

pub async fn comment(State(app): State<App>, Operator(me): Operator, Path(bot): Path<String>, Json(body): Json<NewComment>) -> Result<Json<Value>> {
    bots::must_exist(&app, &bot)?;
    let text: String = body.text.trim().chars().take(4000).collect();
    if text.is_empty() {
        return Err(Error::bad("Write something first."));
    }
    let id = random_id()[..16].to_string();
    app.db().get().execute(
        "INSERT INTO comments (id, bot, node, parent, at, who, text) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![id, bot, body.node, body.parent, now(), me.name, text],
    )?;
    app.tell(json!({ "t": "comments", "bot": bot }));
    Ok(Json(json!({ "id": id })))
}

#[derive(Deserialize)]
pub struct EditComment {
    #[serde(default)]
    done: Option<bool>,
    #[serde(default)]
    delete: bool,
}

pub async fn edit_comment(State(app): State<App>, Operator(me): Operator, Path((bot, id)): Path<(String, String)>, Json(body): Json<EditComment>) -> Result<Json<Value>> {
    {
        let db = app.db();
        let db = db.get();
        let who: Option<String> = db.query_row("SELECT who FROM comments WHERE bot = ?1 AND id = ?2", [&bot, &id], |r| r.get(0)).optional()?;
        let who = who.ok_or_else(|| Error::missing("That comment"))?;
        if body.delete {
            if who != me.name && me.role < Role::Owner {
                return Err(Error::denied());
            }
            db.execute("DELETE FROM comments WHERE bot = ?1 AND (id = ?2 OR parent = ?2)", [&bot, &id])?;
        } else if let Some(done) = body.done {
            db.execute("UPDATE comments SET done = ?1 WHERE bot = ?2 AND id = ?3", params![done, bot, id])?;
        }
    }
    app.tell(json!({ "t": "comments", "bot": bot }));
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documents_survive_packing() {
        let doc = json!({ "name": "ಮಾರ್ಗದರ್ಶಿ", "nodes": {} });
        assert_eq!(unpack(&pack(&doc).unwrap()).unwrap(), doc);
    }
}
