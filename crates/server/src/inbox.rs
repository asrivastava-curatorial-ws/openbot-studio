//! For staff: reading and answering conversations, the people behind them, and writing to many at once.

use crate::app::App;
use crate::auth::{Editor, Operator, Role};
use crate::bots::must_exist;
use crate::error::{Error, Result};
use crate::runtime::{self, find, record, turn_and_push};
use crate::tables::write_csv;
use crate::visitor::transcript;
use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::Json;
use openbot_core::engine::variables;
use openbot_core::expr::to_text;
use openbot_core::{Input, Mode};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::time::Duration;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Filter {
    bot: String,
    /// bot, human, ended, or waiting: for a person, and nobody has answered yet.
    mode: String,
    q: String,
    tag: String,
    /// Only those given to this colleague.
    staff: String,
    team: String,
    contact: String,
    /// Only conversations that were last active before this moment, for reading on.
    before: i64,
    /// How many at most.
    count: usize,
}

pub async fn conversations(State(app): State<App>, Operator(_): Operator, Query(f): Query<Filter>) -> Result<Json<Value>> {
    let db = app.db();
    let db = db.get();
    let mut sql = String::from("SELECT * FROM sessions s WHERE draft = 0 AND preview != '' AND channel != 'files' AND (channel != 'run' OR mode = 'human')");
    let mut given: Vec<String> = Vec::new();
    let mut only = |clause: &str, value: &str| {
        given.push(value.into());
        sql.push_str(" AND ");
        sql.push_str(&clause.replace('?', &format!("?{}", given.len())));
    };
    for (clause, value) in [("bot = ?", &f.bot), ("staff = ?", &f.staff), ("team = ?", &f.team), ("contact = ?", &f.contact)] {
        if !value.is_empty() {
            only(clause, value);
        }
    }
    if !f.tag.is_empty() {
        only("',' || tags || ',' LIKE '%,' || ? || ',%'", &f.tag);
    }
    let words = f.q.trim().replace(['%', '_'], "");
    if !words.is_empty() {
        only("(name LIKE ? OR peer LIKE ? OR EXISTS (SELECT 1 FROM messages m WHERE m.session = s.id AND m.text LIKE ?))", &format!("%{words}%"));
    }
    if f.before > 0 {
        only("seen < CAST(? AS INTEGER)", &f.before.to_string());
    }
    if !matches!(f.mode.as_str(), "" | "waiting" | "human") {
        only("mode = ?", &f.mode);
    }
    // Those who wait for a person come first, except when reading on. These are separate searches because
    // each of them can follow an index and stop when it has enough.
    let parts: &[&str] = match f.mode.as_str() {
        "waiting" => &["mode = 'human' AND staff = ''"],
        "human" => &["mode = 'human' AND staff = ''", "mode = 'human' AND staff != ''"],
        "" if f.before == 0 => &["mode = 'human' AND staff = ''", "NOT (mode = 'human' AND staff = '')"],
        _ => &["1"],
    };
    let most = if f.count == 0 { 200 } else { f.count.min(5000) };
    let mut rows = Vec::new();
    for part in parts {
        let mut q = db.prepare(&format!("{sql} AND {part} ORDER BY seen DESC LIMIT {}", most - rows.len()))?;
        let found = q.query_map(rusqlite::params_from_iter(&given), crate::db::Db::session_row)?;
        for row in found {
            rows.push(row?);
        }
    }
    // Staff know a channel by the name it was given, not by its id.
    let settings = app.settings();
    for r in &mut rows {
        if let Some(c) = settings.connection(&r.channel) {
            r.channel.clone_from(&c.name);
        }
    }
    Ok(Json(json!(rows)))
}

pub async fn conversation(State(app): State<App>, Operator(_): Operator, Path(id): Path<String>) -> Result<Json<Value>> {
    let live = find(&app, &id)?;
    let state = live.state.lock().await;
    let row = app.db().get().query_row("SELECT * FROM sessions WHERE id = ?1", [&id], crate::db::Db::session_row)?;
    let person: Option<Value> = if live.contact.is_empty() { None } else { person(&app, &live.bot, &live.contact)? };
    let asks = runtime::asks(&app, &live, &state).await;
    Ok(Json(json!({ "id": id, "bot": live.bot, "row": row, "state": variables(&state), "messages": transcript(&app, &id, true)?, "person": person, "asks": asks })))
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
pub enum Act {
    Take,
    Reply {
        text: String,
    },
    Return,
    /// Something for colleagues, which the visitor never sees.
    Note {
        text: String,
    },
    /// To a colleague, or to a whole team, whoever of them takes it.
    Give {
        #[serde(default)]
        staff: String,
        #[serde(default)]
        team: String,
    },
    Tag {
        tags: Vec<String>,
    },
    /// Allows what an agent wants to do, or decides what a step asked.
    Decide {
        way: String,
        #[serde(default)]
        note: String,
        #[serde(default)]
        values: Value,
    },
}

pub async fn act(State(app): State<App>, Operator(me): Operator, Path(id): Path<String>, Json(body): Json<Act>) -> Result<Json<Value>> {
    let live = find(&app, &id)?;
    let needs_text = |t: &str| (!t.trim().is_empty()).then(|| t.trim().to_string()).ok_or_else(|| Error::bad("Write a message first."));
    let set = |column: &str, v: &str| app.db().get().execute(&format!("UPDATE sessions SET {column} = ?1 WHERE id = ?2"), [v, &id]);
    let input = match body {
        Act::Take => {
            app.db().log(&me.name, "joined conversation", &id);
            set("staff", &me.name)?;
            Some(Input::TakeOver)
        }
        Act::Reply { text } => {
            let text = needs_text(&text)?;
            // Whoever answers first has taken it.
            app.db().get().execute("UPDATE sessions SET staff = ?1 WHERE id = ?2 AND staff = ''", [&me.name, &id])?;
            Some(Input::Operator { text })
        }
        Act::Return => {
            set("staff", "")?;
            Some(Input::Resume { replied: true })
        }
        Act::Note { text } => {
            record(&app, &live, "note", "", &needs_text(&text)?, json!({ "who": me.name }));
            None
        }
        Act::Give { staff, team } => {
            let (staff, team) = (staff.trim(), team.trim());
            set("staff", staff)?;
            if staff.is_empty() {
                set("team", team)?;
            }
            app.db().log(&me.name, "gave a conversation to", if staff.is_empty() { team } else { staff });
            None
        }
        Act::Tag { tags } => {
            set("tags", &tidy_tags(tags))?;
            None
        }
        Act::Decide { way, note, values } => {
            runtime::decide(&app, &live, &way, &me.name, &note, values).await?;
            app.db().log(&me.name, "decided", &format!("{id}: {way}"));
            return Ok(Json(json!({ "ok": true })));
        }
    };
    if let Some(input) = input {
        let wrote = matches!(input, Input::Operator { .. });
        turn_and_push(&app, &live, input).await?;
        live.stop_waiting();
        if wrote {
            // Colleagues see who it was. Visitors see only that it was a person.
            app.db().get().execute(
                "UPDATE messages SET event = json_set(CASE event WHEN '' THEN '{}' ELSE event END, '$.who', ?1)
                 WHERE n = (SELECT max(n) FROM messages WHERE session = ?2 AND role = 'operator')",
                [&me.name, &id],
            )?;
        }
    } else {
        app.tell(json!({ "t": "conversation", "id": id, "bot": live.bot }));
    }
    Ok(Json(json!({ "ok": true })))
}

fn tidy_tags(tags: Vec<String>) -> String {
    let mut out: Vec<String> = tags.iter().map(|t| t.replace(',', " ").trim().chars().take(30).collect::<String>()).filter(|t| !t.is_empty()).collect();
    out.sort();
    out.dedup();
    out.truncate(12);
    out.join(",")
}

pub async fn forget(State(app): State<App>, Operator(me): Operator, Path(id): Path<String>) -> Result<Json<Value>> {
    if me.role < Role::Editor {
        return Err(Error::denied());
    }
    app.hub.forget_session(&id);
    app.db().get().execute("DELETE FROM sessions WHERE id = ?1", [&id])?;
    app.db().log(&me.name, "deleted conversation", &id);
    Ok(Json(json!({ "ok": true })))
}

fn sheet(name: &str, lines: &[Vec<String>]) -> Response {
    let headers = [(header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}.csv\""))];
    (headers, write_csv(lines)).into_response()
}

/// All messages of a bot's conversations as a spreadsheet.
pub async fn export(State(app): State<App>, Editor(me): Editor, Path(bot): Path<String>) -> Result<Response> {
    must_exist(&app, &bot)?;
    app.db().log(&me.name, "exported conversations", &bot);
    tokio::task::spawn_blocking(move || Ok(sheet(&format!("{bot}-conversations"), &transcripts(&app, &bot)?))).await?
}

fn transcripts(app: &App, bot: &str) -> Result<Vec<Vec<String>>> {
    let mut lines = vec![["conversation", "channel", "person", "language", "time", "from", "text", "helpful"].map(String::from).to_vec()];
    let settings = app.settings();
    let db = app.db().aside()?;
    let mut q = db.prepare(
        "SELECT s.id, s.channel, s.name, s.lang, datetime(m.at, 'unixepoch', 'localtime'), m.role, m.text, m.rating FROM messages m JOIN sessions s ON s.id = m.session
         WHERE s.bot = ?1 AND s.draft = 0 AND s.channel NOT IN ('run', 'files') AND m.role NOT IN ('note', 'work') ORDER BY s.started, s.id, m.n",
    )?;
    let mut rows = q.query([bot])?;
    while let Some(r) = rows.next()? {
        let mut line = (0..7).map(|i| r.get::<_, String>(i)).collect::<rusqlite::Result<Vec<_>>>()?;
        if let Some(c) = settings.connection(&line[1]) {
            line[1].clone_from(&c.name);
        }
        line.push(match r.get::<_, i64>(7)? {
            1 => "yes".into(),
            -1 => "no".into(),
            _ => String::new(),
        });
        lines.push(line);
    }
    Ok(lines)
}

// ---- People ------------------------------------------------------------------------------------

const PERSON: &str = "SELECT id, channel, peer, name, lang, data, tags, muted, created, seen, (SELECT count(*) FROM sessions s WHERE s.contact = c.id) FROM";

fn show(app: &App, r: &rusqlite::Row) -> rusqlite::Result<Value> {
    let channel: String = r.get(1)?;
    let name = app.settings().connection(&channel).map_or(channel.clone(), |c| c.name.clone());
    let peer: String = r.get(2)?;
    Ok(json!({
        "id": r.get::<_, String>(0)?, "channel": channel, "channelName": name, "peer": if peer.starts_with("web ") { String::new() } else { peer },
        "name": r.get::<_, String>(3)?, "lang": r.get::<_, String>(4)?, "data": serde_json::from_str::<Value>(&r.get::<_, String>(5)?).unwrap_or_default(),
        "tags": r.get::<_, String>(6)?, "muted": r.get::<_, bool>(7)?, "created": r.get::<_, i64>(8)?, "seen": r.get::<_, i64>(9)?, "conversations": r.get::<_, i64>(10)?,
    }))
}

fn person(app: &App, bot: &str, id: &str) -> Result<Option<Value>> {
    Ok(app.db().get().query_row(&format!("{PERSON} contacts c WHERE bot = ?1 AND id = ?2"), [bot, id], |r| show(app, r)).optional()?)
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Who {
    q: String,
    tag: String,
    channel: String,
    from: i64,
}

fn people_of(app: &App, bot: &str, w: &Who, most: i64) -> Result<Vec<Value>> {
    let db = app.db();
    let db = db.get();
    let like = format!("%{}%", w.q.trim().replace(['%', '_'], ""));
    let sql = format!(
        "{PERSON} (SELECT * FROM contacts WHERE bot = ?1 AND (?2 = '%%' OR name LIKE ?2 OR peer LIKE ?2 OR data LIKE ?2)
         AND (?3 = '' OR ',' || tags || ',' LIKE '%,' || ?3 || ',%') AND (?4 = '' OR channel = ?4)
         ORDER BY seen DESC, id LIMIT ?5 OFFSET ?6) c ORDER BY seen DESC, id"
    );
    let mut q = db.prepare(&sql)?;
    let rows = q.query_map(params![bot, like, w.tag, w.channel, most, w.from], |r| show(app, r))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub async fn people(State(app): State<App>, Operator(_): Operator, Path(bot): Path<String>, Query(w): Query<Who>) -> Result<Json<Value>> {
    let total: i64 = app.db().get().query_row("SELECT count(*) FROM contacts WHERE bot = ?1", [&bot], |r| r.get(0))?;
    Ok(Json(json!({ "people": people_of(&app, &bot, &w, 200)?, "total": total })))
}

#[derive(Deserialize)]
pub struct EditPerson {
    name: Option<String>,
    tags: Option<Vec<String>>,
    /// Leave this person out when writing to many.
    muted: Option<bool>,
    data: Option<Map<String, Value>>,
}

pub async fn edit_person(State(app): State<App>, Operator(_): Operator, Path((bot, id)): Path<(String, String)>, Json(body): Json<EditPerson>) -> Result<Json<Value>> {
    person(&app, &bot, &id)?.ok_or_else(|| Error::missing("That person"))?;
    let db = app.db();
    let db = db.get();
    if let Some(name) = body.name {
        db.execute("UPDATE contacts SET name = ?1 WHERE id = ?2", params![name.trim().chars().take(80).collect::<String>(), id])?;
    }
    if let Some(tags) = body.tags {
        db.execute("UPDATE contacts SET tags = ?1 WHERE id = ?2", params![tidy_tags(tags), id])?;
    }
    if let Some(muted) = body.muted {
        db.execute("UPDATE contacts SET muted = ?1 WHERE id = ?2", params![muted, id])?;
    }
    if let Some(data) = body.data {
        db.execute("UPDATE contacts SET data = ?1 WHERE id = ?2", params![Value::Object(data).to_string(), id])?;
    }
    Ok(Json(json!({ "ok": true })))
}

/// Everything kept about one person, to hand over when they ask for it.
pub async fn export_person(State(app): State<App>, Editor(me): Editor, Path((bot, id)): Path<(String, String)>) -> Result<Response> {
    let person = person(&app, &bot, &id)?.ok_or_else(|| Error::missing("That person"))?;
    let sessions: Vec<String> = {
        let db = app.db();
        let db = db.get();
        let mut q = db.prepare("SELECT id FROM sessions WHERE contact = ?1 ORDER BY started")?;
        let rows = q.query_map([&id], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let talks: Vec<Value> = sessions.iter().map(|s| Ok(json!({ "id": s, "messages": transcript(&app, s, false)? }))).collect::<Result<_>>()?;
    app.db().log(&me.name, "exported a person's data", &id);
    let headers = [(header::CONTENT_TYPE, "application/json"), (header::CONTENT_DISPOSITION, "attachment; filename=\"person.json\"")];
    Ok((headers, serde_json::to_vec_pretty(&json!({ "person": person, "conversations": talks }))?).into_response())
}

/// Forgets a person together with everything they said.
pub async fn delete_person(State(app): State<App>, Editor(me): Editor, Path((bot, id)): Path<(String, String)>) -> Result<Json<Value>> {
    person(&app, &bot, &id)?.ok_or_else(|| Error::missing("That person"))?;
    let gone: Vec<String> = {
        let db = app.db();
        let mut db = db.get();
        let tx = db.transaction()?;
        tx.execute("DELETE FROM misses WHERE session IN (SELECT id FROM sessions WHERE contact = ?1)", [&id])?;
        let gone = {
            let mut q = tx.prepare("DELETE FROM sessions WHERE contact = ?1 RETURNING id")?;
            let rows = q.query_map([&id], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        tx.execute("DELETE FROM contacts WHERE id = ?1", [&id])?;
        tx.commit()?;
        gone
    };
    gone.iter().for_each(|s| app.hub.forget_session(s));
    app.db().log(&me.name, "deleted a person's data", &id);
    Ok(Json(json!({ "ok": true })))
}

pub async fn export_people(State(app): State<App>, Editor(me): Editor, Path(bot): Path<String>) -> Result<Response> {
    let all = people_of(&app, &bot, &Who::default(), 1_000_000)?;
    let mut columns: Vec<String> = Vec::new();
    for p in &all {
        for k in p["data"].as_object().into_iter().flat_map(Map::keys).filter(|k| *k != "name") {
            if !columns.contains(k) && columns.len() < 40 {
                columns.push(k.clone());
            }
        }
    }
    let mut lines = vec![["name", "channel", "address", "language", "tags"].iter().map(|s| s.to_string()).chain(columns.iter().cloned()).collect::<Vec<_>>()];
    lines.extend(
        all.iter()
            .map(|p| ["name", "channelName", "peer", "lang", "tags"].iter().map(|k| to_text(&p[*k])).chain(columns.iter().map(|k| to_text(&p["data"][k]))).collect()),
    );
    app.db().log(&me.name, "exported people", &bot);
    Ok(sheet(&format!("{bot}-people"), &lines))
}

// ---- Writing to many ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct Broadcast {
    /// The flow each person gets.
    flow: String,
    /// The connection to send through.
    channel: String,
    #[serde(default)]
    tag: String,
    /// Messages a minute.
    #[serde(default)]
    pace: u32,
    /// Only say how many people it would reach.
    #[serde(default)]
    count: bool,
}

/// Starts a flow for everyone who has written on a channel, except those who are left out.
pub async fn broadcast(State(app): State<App>, Editor(me): Editor, Path(bot): Path<String>, Json(body): Json<Broadcast>) -> Result<Json<Value>> {
    let loaded = runtime::load_live(&app, &bot).map_err(|_| Error::bad("Publish the bot first."))?;
    if !loaded.bot.flows.contains_key(&body.flow) {
        return Err(Error::bad("Choose a flow that is in the published version."));
    }
    let settings = app.settings();
    let conn = settings.connection(&body.channel).filter(|c| c.enabled && c.bot == bot).ok_or_else(|| Error::bad("Choose a channel this bot answers on."))?;
    let who = Who { tag: body.tag, channel: body.channel.clone(), ..Default::default() };
    let people: Vec<Value> = people_of(&app, &bot, &who, 1_000_000)?.into_iter().filter(|p| p["muted"] != true).collect();
    if body.count {
        return Ok(Json(json!({ "people": people.len() })));
    }
    if people.is_empty() {
        return Err(Error::bad("Nobody has written on this channel yet."));
    }
    let mut job = app.start_job(&format!("broadcast-{bot}"), "broadcast", &format!("Writing to {} people on {}", people.len(), conn.name))?;
    app.db().log(&me.name, "wrote to many", &format!("{bot}: {} people on {}", people.len(), conn.name));
    let pause = Duration::from_secs_f64(60.0 / f64::from(body.pace.clamp(1, 1200).max(if body.pace == 0 { 60 } else { 1 })));
    let (channel, flow) = (body.channel, body.flow);
    tokio::spawn(async move {
        let mut result = Ok(());
        let mut failed = 0;
        for (i, p) in people.iter().enumerate() {
            if !job.progress(i as u64, people.len() as u64) {
                result = Err(Error::bad("Cancelled."));
                break;
            }
            let text = |k: &str| p[k].as_str().unwrap_or("").to_string();
            let sent = async {
                let live = runtime::for_peer(&app, &channel, &bot, &text("peer"), &text("name"), &text("lang"))?;
                // Someone who is talking to a colleague right now isn't interrupted.
                if live.state.lock().await.mode != Mode::Human {
                    let events = runtime::turn(&app, &live, Input::Event { name: flow.clone(), data: Value::Null }).await?;
                    crate::channels::push(&app, &live, &events).await?;
                }
                Ok::<_, Error>(())
            };
            if let Err(e) = sent.await {
                failed += 1;
                tracing::warn!("broadcast: {e}");
            }
            tokio::time::sleep(pause).await;
        }
        if result.is_ok() && failed > 0 {
            result = Err(Error::bad(format!("{failed} of {} messages could not be sent.", people.len())));
        }
        job.finish(&result);
    });
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_tidy() {
        assert_eq!(tidy_tags(vec![" school ".into(), "a,b".into(), "school".into(), "".into()]), "a b,school");
    }
}
