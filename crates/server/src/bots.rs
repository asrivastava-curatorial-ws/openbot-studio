//! Bots, and editing them together.
//!
//! A bot is one JSON document. Editors send small changes ("set this path to that value"), the
//! server applies them in order, checks the result and passes them on. Two people working on
//! different parts never get in each other's way; on the same field, the last change wins.

use crate::app::App;
use crate::auth::{random_id, same_origin, Editor, Operator, Role, User};
use crate::db::now;
use crate::error::{Error, Result};
use crate::history;
use crate::publish::{self, Bundle};
use crate::visitor::serve_bytes;
use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::Json;
use futures_util::{SinkExt, StreamExt};
use openbot_core::{engine, lint, Bot};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

/// Bots to begin with, in the order they are shown. Each file says under `example` what it is.
const TEMPLATES: [(&str, &str); 19] = [
    ("guide", include_str!("../../../examples/museum-guide.json")),
    ("booking", include_str!("../../../examples/show-booking.json")),
    ("quiz", include_str!("../../../examples/science-quiz.json")),
    ("desk", include_str!("../../../examples/front-desk.json")),
    ("faq", include_str!("../../../examples/document-helper.json")),
    ("feedback", include_str!("../../../examples/visitor-feedback.json")),
    ("helpdesk-agent", include_str!("../../../examples/helpdesk-agent.json")),
    ("school-visits-agent", include_str!("../../../examples/school-visits-agent.json")),
    ("label-team", include_str!("../../../examples/label-team.json")),
    ("exhibit-tools", include_str!("../../../examples/exhibit-tools.json")),
    ("visit-requests", include_str!("../../../examples/visit-requests.json")),
    ("daily-report", include_str!("../../../examples/daily-report.json")),
    ("message-sorter", include_str!("../../../examples/message-sorter.json")),
    ("invoice-reader", include_str!("../../../examples/invoice-reader.json")),
    ("list-cleaner", include_str!("../../../examples/list-cleaner.json")),
    ("announcements", include_str!("../../../examples/announcements.json")),
    ("space-news", include_str!("../../../examples/space-news.json")),
    ("website-monitor", include_str!("../../../examples/website-monitor.json")),
    ("weather-notice", include_str!("../../../examples/weather-notice.json")),
];

/// What an example says about itself: its name, what it does, whether it is a `chat`, an `agent` or an
/// `automation`, what it needs (`model`, `mail`, `internet`; with `?` when it also works without), and which
/// page shows it best.
fn about_template(id: &str) -> Value {
    static ALL: LazyLock<Vec<Value>> = LazyLock::new(|| {
        let about = |(id, src): &(&str, &str)| {
            let v: Value = serde_json::from_str(src).unwrap_or_default();
            let bot = if v["bot"].is_object() { &v["bot"] } else { &v };
            let mut e = v["example"].clone();
            e["id"] = (*id).into();
            e["languages"] = bot["languages"].clone();
            e["avatar"] = bot["look"]["avatar"].clone();
            e
        };
        TEMPLATES.iter().map(about).collect()
    });
    if id.is_empty() {
        ALL.clone().into()
    } else {
        ALL.iter().find(|e| e["id"] == id).cloned().unwrap_or_default()
    }
}

pub async fn templates(Editor(_): Editor) -> Json<Value> {
    Json(about_template(""))
}

#[derive(Default)]
pub struct Rooms {
    people: Mutex<HashMap<String, Person>>,
    /// Serialises changes, so revisions never skip or repeat.
    writing: Mutex<()>,
}

#[derive(Clone, Serialize)]
struct Person {
    id: String,
    name: String,
    bot: String,
    node: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Op {
    pub path: Vec<String>,
    /// Absent to delete.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
}

/// Parts of the document that are lists of things with ids.
const LISTS: [&str; 7] = ["nodes", "edges", "flows", "notes", "tests", "entities", "variables"];

fn apply(doc: &mut Value, op: &Op) -> Result<()> {
    let lost = || Error::bad("That part no longer exists.");
    let (last, parents) = op.path.split_last().ok_or_else(|| Error::bad("An empty change."))?;
    if op.path.len() > 12 {
        return Err(lost());
    }
    let mut at = doc;
    for (depth, key) in parents.iter().enumerate() {
        at = match at {
            Value::Object(m) => {
                // A deleted step must not come back as an empty shell.
                if !m.contains_key(key) && depth == 1 && LISTS.contains(&op.path[0].as_str()) {
                    return Err(lost());
                }
                m.entry(key.clone()).or_insert_with(|| json!({}))
            }
            Value::Array(a) => key.parse::<usize>().ok().and_then(|i| a.get_mut(i)).ok_or_else(lost)?,
            _ => return Err(lost()),
        };
    }
    match (at, &op.value) {
        (Value::Object(m), Some(v)) => {
            m.insert(last.clone(), v.clone());
        }
        (Value::Object(m), None) => {
            m.shift_remove(last);
        }
        (Value::Array(a), Some(v)) => {
            *last.parse::<usize>().ok().and_then(|i| a.get_mut(i)).ok_or_else(lost)? = v.clone();
        }
        _ => return Err(lost()),
    }
    Ok(())
}

pub fn must_exist(app: &App, bot: &str) -> Result<()> {
    let found: Option<i64> = app.db().get().query_row("SELECT 1 FROM bots WHERE id = ?1", [bot], |r| r.get(0)).optional()?;
    found.map(|_| ()).ok_or_else(|| Error::missing("That bot"))
}

pub fn load(app: &App, id: &str) -> Result<(i64, Value)> {
    let row: Option<(i64, String)> = app.db().get().query_row("SELECT rev, doc FROM bots WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let (rev, doc) = row.ok_or_else(|| Error::missing("That bot"))?;
    Ok((rev, serde_json::from_str(&doc)?))
}

/// Brings bots from earlier versions into today's form, once.
pub fn upgrade_all(db: &crate::db::Db) -> Result<()> {
    let db = db.get();
    let old: Vec<(String, String)> = {
        let mut q = db.prepare("SELECT id, doc FROM bots WHERE doc NOT LIKE '%' || ?1 || '%'")?;
        let rows = q.query_map([format!("\"format\":\"{}\"", openbot_core::model::FORMAT)], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for (id, doc) in old {
        let mut bot: Bot = serde_json::from_str(&doc)?;
        if bot.check().is_ok() {
            bot.upgrade();
            db.execute("UPDATE bots SET doc = ?1 WHERE id = ?2", params![serde_json::to_string(&bot)?, id])?;
        }
    }
    Ok(())
}

/// Applies changes to a bot's draft and tells everyone who has it open.
pub fn change(app: &App, who: &str, bot: &str, ops: &[Op], token: &str) -> Result<i64> {
    let _turn = app.rooms.writing.lock().unwrap();
    let (rev, mut doc) = load(app, bot)?;
    if ops.iter().any(|op| op.path.first().is_some_and(|p| p == "id" || p == "format")) {
        return Err(Error::bad("That can't be changed."));
    }
    ops.iter().try_for_each(|op| apply(&mut doc, op))?;
    doc["format"] = openbot_core::model::FORMAT.into();
    let parsed: Bot = serde_json::from_value(doc.clone())?;
    parsed.check()?;
    save(app, who, bot, rev + 1, &parsed.name, &doc)?;
    app.tell(json!({ "t": "ops", "bot": bot, "rev": rev + 1, "ops": ops, "by": who, "token": token }));
    Ok(rev + 1)
}

fn save(app: &App, who: &str, id: &str, rev: i64, name: &str, doc: &Value) -> Result<()> {
    app.db()
        .get()
        .execute("UPDATE bots SET rev = ?1, name = ?2, doc = ?3, updated = ?4, editor = ?5 WHERE id = ?6", params![rev, name, doc.to_string(), now(), who, id])?;
    history::keep(app, id, rev, who, doc)
}

/// Replaces a whole draft, for imports and restored versions.
pub fn replace(app: &App, who: &str, id: &str, doc: &Bot) -> Result<()> {
    let _turn = app.rooms.writing.lock().unwrap();
    let (rev, _) = load(app, id)?;
    let mut doc = doc.clone();
    doc.id = id.into();
    doc.check()?;
    doc.upgrade();
    let value = serde_json::to_value(&doc)?;
    save(app, who, id, rev + 1, &doc.name, &value)?;
    app.hub.forget_draft(id);
    app.tell(json!({ "t": "doc", "bot": id, "rev": rev + 1, "doc": value, "by": who }));
    Ok(())
}

/// A short, readable id for addresses: "VITM Guide" becomes `vitm-guide`.
fn slug(app: &App, name: &str) -> Result<String> {
    let mut base = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            base.push(c);
        } else if !base.ends_with('-') && !base.is_empty() {
            base.push('-');
        }
    }
    let base = base.trim_matches('-').chars().take(40).collect::<String>();
    let base = if base.len() < 2 { format!("bot-{}", &random_id()[..6]) } else { base };
    let mut id = base.clone();
    let mut n = 2;
    while must_exist(app, &id).is_ok() {
        id = format!("{base}-{n}");
        n += 1;
    }
    Ok(id)
}

pub fn insert(app: &App, who: &str, mut bot: Bot) -> Result<String> {
    if bot.name.trim().is_empty() {
        bot.name = "New bot".into();
    }
    bot.id = if bot.id.is_empty() || must_exist(app, &bot.id).is_ok() { slug(app, &bot.name)? } else { bot.id };
    bot.check()?;
    bot.upgrade();
    app.db().get().execute(
        "INSERT INTO bots (id, name, rev, doc, updated, editor) VALUES (?1, ?2, 1, ?3, ?4, ?5)",
        params![bot.id, bot.name, serde_json::to_string(&bot)?, now(), who],
    )?;
    history::keep(app, &bot.id, 1, who, &serde_json::to_value(&bot)?)?;
    app.tell(json!({ "t": "bots" }));
    Ok(bot.id)
}

// ---- Handlers ----------------------------------------------------------------------------------

pub async fn list(State(app): State<App>, Operator(_): Operator) -> Result<Json<Value>> {
    let db = app.db();
    let db = db.get();
    let mut q = db.prepare("SELECT id, name, rev, live, live_rev, updated, editor, doc FROM bots ORDER BY updated DESC")?;
    let rows = q.query_map([], |r| {
        let doc: Value = serde_json::from_str(&r.get::<_, String>(7)?).unwrap_or_default();
        Ok(json!({
            "id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "live": r.get::<_, i64>(3)?,
            "changed": r.get::<_, i64>(2)? != r.get::<_, i64>(4)?, "updated": r.get::<_, i64>(5)?, "editor": r.get::<_, String>(6)?,
            "languages": doc["languages"], "avatar": doc["look"]["avatar"], "accent": doc["look"]["accent"],
            "description": doc["description"], "steps": doc["nodes"].as_object().map_or(0, Map::len),
        }))
    })?;
    Ok(Json(rows.collect::<rusqlite::Result<Vec<_>>>()?.into()))
}

#[derive(Deserialize)]
#[serde(default)]
#[derive(Default)]
pub struct NewBot {
    name: String,
    template: String,
    language: String,
    /// Copy an existing bot instead.
    copy: String,
}

/// A template is a bot, or a bot with its tables.
fn template(src: &str) -> Result<Bundle> {
    let v: Value = serde_json::from_str(src)?;
    let whole = v["bot"].is_object();
    Bundle::parse(if whole { v } else { json!({ "format": publish::FORMAT, "bot": v }) }.to_string().as_bytes())
}

pub async fn create(State(app): State<App>, Editor(me): Editor, Json(body): Json<NewBot>) -> Result<Json<Value>> {
    let name = body.name.trim().chars().take(80).collect::<String>();
    let id = if !body.copy.is_empty() {
        let mut bundle = Bundle::of(&app, &body.copy)?;
        bundle.bot.name = if name.is_empty() { format!("{} copy", bundle.bot.name) } else { name.clone() };
        bundle.bot.id = String::new();
        bundle.install(&app, &me.name)?
    } else if let Some((_, src)) = TEMPLATES.iter().find(|t| t.0 == body.template) {
        let mut bundle = template(src)?;
        if !name.is_empty() {
            bundle.bot.name.clone_from(&name);
        }
        bundle.install(&app, &me.name)?
    } else if !["", "blank"].contains(&body.template.as_str()) {
        return Err(Error::bad(format!("There is no example \"{}\". GET /api/templates lists them.", engine::clip(&body.template, 60))));
    } else {
        let lang = if body.language.is_empty() { "en" } else { &body.language };
        insert(&app, &me.name, engine::blank("", &name, lang))?
    };
    app.db().log(&me.name, "created bot", &id);
    let open = if body.copy.is_empty() { about_template(&body.template)["open"].clone() } else { Value::Null };
    Ok(Json(json!({ "id": id, "open": open })))
}

pub async fn get(State(app): State<App>, Editor(_): Editor, Path(id): Path<String>) -> Result<Json<Value>> {
    let (rev, doc) = load(&app, &id)?;
    Ok(Json(json!({ "rev": rev, "doc": doc })))
}

pub async fn delete(State(app): State<App>, Editor(me): Editor, Path(id): Path<String>) -> Result<Json<Value>> {
    must_exist(&app, &id)?;
    app.db().get().execute("DELETE FROM bots WHERE id = ?1", [&id])?;
    app.hub.forget(&id);
    app.db().log(&me.name, "deleted bot", &id);
    app.tell(json!({ "t": "bots" }));
    app.channels.sync(&app).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn problems(State(app): State<App>, Editor(_): Editor, Path(id): Path<String>) -> Result<Json<Value>> {
    let bot: Bot = serde_json::from_value(load(&app, &id)?.1)?;
    Ok(Json(json!(publish::problems(&app, &bot))))
}

/// Checks an expression, or a piece of code, while someone types it.
pub async fn check_expression(Editor(_): Editor, Json(body): Json<Value>) -> Json<Value> {
    let expr = body["expr"].as_str().unwrap_or("");
    // API definitions may use JavaScript where an expression isn't enough.
    let code = body["code"].as_str().map(String::from).or_else(|| expr.trim().strip_prefix("js:").map(|js| format!("return (\n{js}\n)")));
    if let Some(code) = code {
        let checked = tokio::task::spawn_blocking(move || crate::code::check(&code)).await;
        return Json(json!({ "error": checked.ok().and_then(std::result::Result::err) }));
    }
    let parsed = match openbot_core::expr::parse(expr) {
        Ok(p) => p,
        Err(e) => return Json(json!({ "error": e.to_string() })),
    };
    // With values from a test, it also says what comes out.
    let Some(vars) = body["values"].as_object() else { return Json(json!({ "error": null })) };
    let mut names = Vec::new();
    openbot_core::expr::names(&parsed, &mut names);
    if let Some(unknown) = names.iter().find(|n| !vars.contains_key(*n)) {
        return Json(json!({ "error": null, "unknown": unknown }));
    }
    let scope = openbot_core::expr::Scope { vars, extra: vec![], clock: crate::api::clock() };
    Json(match openbot_core::expr::eval(&parsed, &scope) {
        Ok(v) => json!({ "error": null, "value": v }),
        Err(e) => json!({ "error": null, "problem": e }),
    })
}

/// Every function that expressions can use.
pub async fn functions(_: Editor) -> impl axum::response::IntoResponse {
    ([(axum::http::header::CONTENT_TYPE, "application/json")], openbot_core::funcs::ABOUT)
}

// ---- Pictures, sound and other files ------------------------------------------------------------

const MAX_ASSET: usize = 60 << 20;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Named {
    name: String,
}

pub async fn add_asset(State(app): State<App>, Editor(_): Editor, Path(bot): Path<String>, Query(q): Query<Named>, body: Bytes) -> Result<Json<Value>> {
    must_exist(&app, &bot)?;
    if body.len() > MAX_ASSET {
        return Err(Error::bad("Use a file under 60 MB."));
    }
    // Trust the contents, not the name. SVG counts as an unknown file: it can carry scripts.
    let mime = crate::visitor::kind_of(&body, &q.name);
    use sha2::Digest;
    let id = crate::auth::hex(&sha2::Sha256::digest(&body)[..12]);
    app.db().get().execute("INSERT OR REPLACE INTO assets VALUES (?1, ?2, ?3, ?4)", params![bot, id, mime, body.to_vec()])?;
    Ok(Json(json!({ "id": id, "mime": mime })))
}

pub async fn asset(State(app): State<App>, headers: HeaderMap, Path((bot, id)): Path<(String, String)>) -> Result<Response> {
    let row: Option<(String, Vec<u8>)> =
        app.db().get().query_row("SELECT mime, data FROM assets WHERE bot = ?1 AND id = ?2", [&bot, &id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let (mime, data) = row.ok_or_else(|| Error::missing("That file"))?;
    let end = mime_guess::get_mime_extensions_str(&mime).and_then(|e| e.first()).unwrap_or(&"bin");
    // The id is a hash of the contents, so it can be cached for good.
    Ok(serve_bytes(&headers, &mime, &format!("{id}.{end}"), data, "public, max-age=31536000, immutable"))
}

// ---- Editing together --------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "camelCase")]
enum FromEditor {
    Open { bot: String },
    Close,
    Ops { bot: String, ops: Vec<Op>, token: String },
    At { node: String },
}

pub async fn socket(State(app): State<App>, headers: HeaderMap, Operator(me): Operator, ws: WebSocketUpgrade) -> Result<Response> {
    if !same_origin(&headers) {
        return Err(Error::denied());
    }
    Ok(ws.max_message_size(16 << 20).on_upgrade(move |socket| serve_editor(app, me, socket)))
}

fn announce(app: &App, bot: &str) {
    if !bot.is_empty() {
        let people: Vec<Person> = app.rooms.people.lock().unwrap().values().filter(|p| p.bot == bot).cloned().collect();
        app.tell(json!({ "t": "people", "bot": bot, "people": people }));
    }
}

async fn serve_editor(app: App, me: User, socket: WebSocket) {
    let (mut tx, mut rx) = socket.split();
    let mut news = app.news.subscribe();
    let id = random_id();
    let mut open = String::new();
    let hello = json!({ "t": "hello", "id": id, "jobs": app.jobs() }).to_string();
    if tx.send(Message::Text(hello.into())).await.is_err() {
        return;
    }
    let mut ping = tokio::time::interval(Duration::from_secs(25));
    loop {
        let reply = tokio::select! {
            _ = ping.tick() => Some(Message::Ping(Bytes::new())),
            item = news.recv() => match item {
                Ok(text) => {
                    // Edits only go to people who have that bot open.
                    let skip = text.starts_with("{\"t\":\"ops\"") || text.starts_with("{\"t\":\"doc\"") || text.starts_with("{\"t\":\"people\"");
                    if skip && !text.contains(&format!("\"bot\":\"{open}\"")) { None } else { Some(Message::Text(text.to_string().into())) }
                }
                // Too far behind to catch up: have the page load everything again.
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => Some(Message::Text("{\"t\":\"reload\"}".into())),
                Err(_) => break,
            },
            item = rx.next() => match item {
                Some(Ok(Message::Text(text))) => handle(&app, &me, &id, &mut open, &text).map(|v| Message::Text(v.to_string().into())),
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                _ => None,
            },
        };
        if let Some(m) = reply {
            if tx.send(m).await.is_err() {
                break;
            }
        }
    }
    app.rooms.people.lock().unwrap().remove(&id);
    announce(&app, &open);
}

fn handle(app: &App, me: &User, id: &str, open: &mut String, text: &str) -> Option<Value> {
    let message: FromEditor = serde_json::from_str(text).ok()?;
    if me.role < Role::Editor {
        return None;
    }
    match message {
        FromEditor::Open { bot } => {
            let old = std::mem::replace(open, bot.clone());
            let person = Person { id: id.into(), name: me.name.clone(), bot: bot.clone(), node: String::new() };
            app.rooms.people.lock().unwrap().insert(id.into(), person);
            announce(app, &old);
            announce(app, &bot);
            Some(match load(app, &bot) {
                Ok((rev, doc)) => json!({ "t": "doc", "bot": bot, "rev": rev, "doc": doc }),
                Err(e) => json!({ "t": "gone", "bot": bot, "error": e.text }),
            })
        }
        FromEditor::Close => {
            app.rooms.people.lock().unwrap().remove(id);
            announce(app, &std::mem::take(open));
            None
        }
        FromEditor::Ops { bot, ops, token } => match change(app, &me.name, &bot, &ops, &token) {
            Ok(_) => None,
            Err(e) => {
                let (rev, doc) = load(app, &bot).unwrap_or_default();
                Some(json!({ "t": "reject", "bot": bot, "token": token, "error": e.text, "rev": rev, "doc": doc }))
            }
        },
        FromEditor::At { node } => {
            if let Some(p) = app.rooms.people.lock().unwrap().get_mut(id) {
                p.node = node;
            }
            announce(app, open);
            None
        }
    }
}

pub fn check(bot: &Bot) -> Vec<lint::Issue> {
    lint::check(bot)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(path: &[&str], value: Option<Value>) -> Op {
        Op { path: path.iter().map(|s| s.to_string()).collect(), value }
    }

    #[test]
    fn changes_apply_to_the_right_place() {
        let mut doc = json!({ "name": "A", "nodes": { "n1": { "x": 1, "data": { "texts": [{ "en": "Hi" }] } } } });
        apply(&mut doc, &op(&["nodes", "n1", "x"], Some(json!(5)))).unwrap();
        apply(&mut doc, &op(&["nodes", "n1", "data", "texts", "0", "kn"], Some(json!("ನಮಸ್ಕಾರ")))).unwrap();
        apply(&mut doc, &op(&["nodes", "n2"], Some(json!({ "x": 9 })))).unwrap();
        assert_eq!(doc["nodes"]["n1"]["data"]["texts"][0], json!({ "en": "Hi", "kn": "ನಮಸ್ಕಾರ" }));
        apply(&mut doc, &op(&["nodes", "n2"], None)).unwrap();
        // Someone still typing in a step another person deleted must not bring it back.
        assert!(apply(&mut doc, &op(&["nodes", "n2", "x"], Some(json!(1)))).is_err());
        assert!(apply(&mut doc, &op(&["name", "x"], Some(json!(1)))).is_err());
        assert!(apply(&mut doc, &op(&[], None)).is_err());
        assert_eq!(doc["nodes"].as_object().unwrap().len(), 1);
    }

    #[test]
    fn templates_have_no_problems() {
        for (name, src) in TEMPLATES {
            let found = check(&template(src).unwrap().bot);
            // The museum's own facts are for the author to fill in, and the editor says so.
            assert!(found.iter().all(|i| !i.error && i.text.contains("something to fill in")), "{name}: {found:#?}");
            let about = about_template(name);
            assert!(["chat", "agent", "automation"].contains(&about["kind"].as_str().unwrap_or("")) && about["needs"].is_array(), "{name}: {about}");
            assert!(["name", "about", "open"].iter().all(|k| about[k].as_str().is_some_and(|t| !t.is_empty())), "{name}: {about}");
        }
    }
}
