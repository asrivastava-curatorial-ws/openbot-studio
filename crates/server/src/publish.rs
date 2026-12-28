//! Putting bots live: versions, files, websites and other servers.

use crate::app::App;
use crate::auth::{same, Editor, Owner};
use crate::bots;
use crate::db::now;
use crate::error::{Error, Result};
use crate::knowledge;
use crate::settings::Target;
use crate::signin;
use crate::tables::{self, Table};
use crate::web;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::prelude::{Engine as _, BASE64_STANDARD};
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use openbot_core::lang::Pack;
use openbot_core::model::{Agent, Kind, MAIN};
use openbot_core::search::Chunk;
use openbot_core::{lint, Bot, Packs};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{Read, Write};

pub const FORMAT: &str = "openbot-bundle/2";
/// Files from version 0.1 have no tables, but are the same otherwise.
const READS: [&str; 2] = ["openbot-bundle/1", FORMAT];
pub const MAX_BUNDLE: usize = 512 << 20;
const KEEP: i64 = 20;

/// Everything a bot needs, in one file.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bundle {
    pub format: String,
    pub bot: Bot,
    #[serde(default)]
    pub docs: Vec<Doc>,
    #[serde(default)]
    pub chunks: Vec<Chunk>,
    #[serde(default)]
    pub assets: BTreeMap<String, Asset>,
    /// Tables with their rows, to begin with.
    #[serde(default)]
    pub tables: Vec<Table>,
    /// Languages the bot uses that don't ship with the app.
    #[serde(default)]
    pub languages: Vec<Pack>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Doc {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub pages: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub labels: String,
    /// The web page it was read from.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// What worked out the meanings of its passages.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub embedder: String,
}

#[derive(Serialize, Deserialize)]
pub struct Asset {
    pub mime: String,
    pub data: String,
}

impl Bundle {
    /// The current draft of a bot.
    pub fn of(app: &App, id: &str) -> Result<Self> {
        let bot: Bot = serde_json::from_value(bots::load(app, id)?.1)?;
        let db = app.db();
        let docs = {
            let db = db.get();
            let mut q = db.prepare("SELECT id, name, size, pages, labels, source, embedder FROM docs WHERE bot = ?1 ORDER BY added, id")?;
            let rows = q.query_map([id], |r| {
                Ok(Doc { id: r.get(0)?, name: r.get(1)?, size: r.get(2)?, pages: r.get(3)?, labels: r.get(4)?, source: r.get(5)?, embedder: r.get(6)? })
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        // Leave out pictures that no longer appear anywhere.
        let text = serde_json::to_string(&bot)?;
        let assets = {
            let db = db.get();
            let mut q = db.prepare("SELECT id, mime, data FROM assets WHERE bot = ?1")?;
            let rows = q.query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get::<_, Vec<u8>>(2)?)))?;
            let all = rows.collect::<rusqlite::Result<Vec<(String, String, Vec<u8>)>>>()?;
            all.into_iter().filter(|a| text.contains(&format!(":{}", a.0))).map(|(id, mime, data)| (id, Asset { mime, data: BASE64_STANDARD.encode(data) })).collect()
        };
        let packs = app.packs();
        let languages = bot.languages.iter().filter(|l| !Packs::is_builtin(l)).map(|l| packs.get(l).clone()).collect();
        Ok(Self { format: FORMAT.into(), docs, chunks: knowledge::chunks(app, id)?, assets, tables: tables::all(app, id, true)?, languages, bot })
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let b: Self = serde_json::from_slice(bytes).map_err(|e| Error::bad(format!("This isn't an OpenBot file: {e}")))?;
        if !READS.contains(&b.format.as_str()) {
            return Err(Error::bad("This file was made by a newer version of OpenBot Studio. Please update the app."));
        }
        b.bot.check()?;
        Ok(b)
    }

    /// Adds the bundle as a new bot.
    pub fn install(self, app: &App, who: &str) -> Result<String> {
        let id = bots::insert(app, who, self.bot.clone())?;
        self.fill(app, &id)?;
        Ok(id)
    }

    /// Replaces a bot's documents and pictures with the bundle's.
    fn fill(&self, app: &App, id: &str) -> Result<()> {
        app.db().get().execute("DELETE FROM docs WHERE bot = ?1", [id])?;
        for doc in &self.docs {
            let list: Vec<Chunk> = self.chunks.iter().filter(|c| c.doc == doc.id).cloned().collect();
            knowledge::store(app, id, &crate::auth::random_id(), doc, &list)?;
        }
        for (asset, a) in &self.assets {
            let data = BASE64_STANDARD.decode(&a.data).map_err(|_| Error::bad("A picture in this file is damaged."))?;
            app.db().get().execute("INSERT OR REPLACE INTO assets VALUES (?1, ?2, ?3, ?4)", params![id, asset, a.mime, data])?;
        }
        tables::install(app, id, &self.tables)
    }

    fn pack(&self) -> Result<Vec<u8>> {
        let mut z = ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        serde_json::to_writer(&mut z, self)?;
        Ok(z.finish()?)
    }

    fn unpack(bytes: &[u8]) -> Result<Self> {
        let mut json = Vec::new();
        ZlibDecoder::new(bytes).read_to_end(&mut json)?;
        Ok(serde_json::from_slice(&json)?)
    }
}

/// Flow mistakes, plus things that only the app's settings can tell.
pub fn problems(app: &App, bot: &Bot) -> Vec<lint::Issue> {
    lint::check(bot).into_iter().chain(lacks(app, bot)).collect()
}

/// What a bot needs and this installation doesn't have, or doesn't allow.
fn lacks(app: &App, bot: &Bot) -> Vec<lint::Issue> {
    let mut out = Vec::new();
    let s = app.settings();
    let post = crate::mail::connection(app).is_none().then(|| "Sending email isn't set up. An owner can add a mail server in Settings, Email.".to_string());
    let mut warn = |node: Option<&str>, about: Option<String>, text: String| out.push(lint::Issue { node: node.map(String::from), about, error: false, text });
    let blocked = |url: &str| -> Option<String> {
        let host = host_of(url).filter(|h| !host_allowed(&s.api_hosts, h))?;
        Some(format!("Calls to {host} are blocked. An owner can allow it in Settings, Safety."))
    };
    // A bot from another computer doesn't bring its connections and keys along.
    let gone = |id: &str, what: &str| match s.connection(id) {
        _ if id.is_empty() => None,
        None => Some(format!("Its {what} isn't among the connections here. Choose one.")),
        Some(c) if !c.enabled => Some(format!("Its {what}, \"{}\", is switched off in Settings.", c.name)),
        Some(_) => None,
    };
    let closed = |path: &str| {
        let inside = |f: &String| !f.trim().is_empty() && std::path::Path::new(path.trim()).starts_with(f.trim());
        (!path.trim().is_empty() && !path.contains("{{") && !path.trim().starts_with('=') && !s.folders.iter().any(inside))
            .then(|| format!("The folder {} isn't allowed. An owner can allow it in Settings, Safety.", path.trim()))
    };
    let keys = |v: &Value| -> Vec<String> {
        let text = v.to_string();
        let mut names: Vec<String> = text
            .split("secret.")
            .skip(1)
            .map(|t| t.chars().take_while(|c| openbot_core::expr::is_name_char(*c)).collect())
            .filter(|n: &String| !n.is_empty() && signin::trouble(app, n).is_some())
            .collect();
        names.sort();
        names.dedup();
        names
    };
    let missing = |name: &str| match signin::trouble(app, name) {
        Some("doesn't exist") => format!("There is no key and no sign-in named \"{name}\". An owner can add it in Settings, Passwords and keys."),
        why => format!("The sign-in \"{name}\" {}. An owner can do that in Settings, Passwords and keys.", why.unwrap_or("isn't ready")),
    };
    for n in bot.nodes.values().filter(|n| !n.off) {
        let found = match &n.kind {
            Kind::Api(a) => blocked(&a.url),
            Kind::Ai(a) => gone(&a.server, "model server"),
            Kind::Sql(q) => gone(&q.server, "database"),
            Kind::File(f) => closed(&f.folder),
            Kind::Email(_) => post.clone(),
            Kind::Approve(a) if !a.mail.trim().is_empty() => post.clone(),
            _ => None,
        };
        let id = Some(n.id.as_str());
        found.into_iter().chain(keys(&json!(n)).iter().map(|k| missing(k))).for_each(|text| warn(id, None, text));
    }
    for (id, t) in &bot.tools {
        let found = match t.kind.as_str() {
            "http" => blocked(&t.url),
            "mcp" => gone(&t.server, "MCP server"),
            "email" => post.clone(),
            _ => None,
        };
        let wants = keys(&json!([t.url, t.query, t.headers, t.body, t.fixed, t.code]));
        found.into_iter().chain(wants.iter().map(|k| missing(k))).for_each(|text| warn(None, Some(format!("tool:{id}")), text));
    }
    for (id, a) in &bot.agents {
        gone(&a.server, "model server").into_iter().for_each(|text| warn(None, Some(format!("agent:{id}")), text));
    }
    for (id, r) in bot.routines.iter().filter(|(_, r)| r.on) {
        let found = match r.when.as_str() {
            "mail" => gone(&r.source, "mailbox"),
            "feed" => blocked(&r.source),
            "folder" => closed(&r.source),
            _ => None,
        };
        let post = post.clone().filter(|_| !r.mail.trim().is_empty());
        found.into_iter().chain(post).for_each(|text| warn(None, Some(format!("routine:{id}")), text));
    }
    out
}

/// The host of an address, as far as it is known before a flow runs.
pub fn host_of(url: &str) -> Option<String> {
    let start = url.trim().split("{{").next().unwrap_or("");
    let (_, rest) = start.split_once("://")?;
    // `https://api.example.org{{path}}` could still become another host; `https://api.example.org/{{path}}` can't.
    if start.len() < url.trim().len() && !rest.contains('/') {
        return None;
    }
    reqwest::Url::parse(start).ok()?.host_str().map(String::from)
}

pub fn host_allowed(hosts: &[String], host: &str) -> bool {
    hosts
        .iter()
        .any(|h| h == "*" || h.eq_ignore_ascii_case(host) || h.strip_prefix("*.").is_some_and(|d| host.to_lowercase().ends_with(&format!(".{}", d.to_lowercase()))))
}

fn publish_now(app: &App, who: &str, id: &str, note: &str) -> Result<i64> {
    let bundle = Bundle::of(app, id)?;
    if let Some(p) = problems(app, &bundle.bot).into_iter().find(|p| p.error) {
        return Err(Error::bad(format!("Fix the problems first. {}", p.text)));
    }
    let blob = bundle.pack()?;
    let db = app.db();
    let version = {
        let mut db = db.get();
        let tx = db.transaction()?;
        let version: i64 = tx.query_row("SELECT coalesce(max(version), 0) + 1 FROM releases WHERE bot = ?1", [id], |r| r.get(0))?;
        tx.execute("INSERT INTO releases VALUES (?1, ?2, ?3, ?4, ?5, ?6)", params![id, version, now(), who, note, blob])?;
        tx.execute("UPDATE bots SET live = ?1, live_rev = rev WHERE id = ?2", params![version, id])?;
        tx.execute("DELETE FROM releases WHERE bot = ?1 AND version <= ?2", params![id, version - KEEP])?;
        tx.commit()?;
        version
    };
    db.log(who, "published", &format!("{id} version {version}"));
    crate::history::name_last(app, id, &format!("Published as version {version}{}{note}", if note.is_empty() { "" } else { ": " }));
    app.hub.forget_live(id);
    app.tell(json!({ "t": "bots" }));
    Ok(version)
}

/// The published bundle, or None when the bot isn't live.
pub fn live(app: &App, id: &str) -> Result<Option<(i64, Bundle)>> {
    let row: Option<(i64, Vec<u8>)> = app
        .db()
        .get()
        .query_row("SELECT r.version, r.bundle FROM bots b JOIN releases r ON r.bot = b.id AND r.version = b.live WHERE b.id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    row.map(|(v, b)| Ok((v, Bundle::unpack(&b)?))).transpose()
}

fn must_be_live(app: &App, id: &str) -> Result<Bundle> {
    Ok(live(app, id)?.ok_or_else(|| Error::bad("Publish the bot first."))?.1)
}

// ---- Handlers ----------------------------------------------------------------------------------

pub async fn publish(State(app): State<App>, Editor(me): Editor, Path(id): Path<String>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let note: String = body["note"].as_str().unwrap_or("").chars().take(200).collect();
    let version = publish_now(&app, &me.name, &id, &note)?;
    // Read its example questions now, so that the first visitor needn't wait for it.
    if let Ok(live) = crate::runtime::load_live(&app, &id) {
        tokio::task::spawn_blocking(move || app.meaning.view(&app, &live.bot).is_some());
    }
    Ok(Json(json!({ "version": version })))
}

pub async fn unpublish(State(app): State<App>, Editor(me): Editor, Path(id): Path<String>) -> Result<Json<Value>> {
    app.db().get().execute("UPDATE bots SET live = 0, live_rev = 0 WHERE id = ?1", [&id])?;
    app.hub.forget_live(&id);
    app.db().log(&me.name, "took offline", &id);
    app.tell(json!({ "t": "bots" }));
    Ok(Json(json!({ "ok": true })))
}

pub async fn versions(State(app): State<App>, Editor(_): Editor, Path(id): Path<String>) -> Result<Json<Value>> {
    let db = app.db();
    let db = db.get();
    let (live, changed): (i64, bool) = db
        .query_row("SELECT live, rev != live_rev FROM bots WHERE id = ?1", [&id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?
        .ok_or_else(|| Error::missing("That bot"))?;
    let mut q = db.prepare("SELECT version, at, who, note FROM releases WHERE bot = ?1 ORDER BY version DESC")?;
    let rows =
        q.query_map([&id], |r| Ok(json!({ "version": r.get::<_, i64>(0)?, "at": r.get::<_, i64>(1)?, "who": r.get::<_, String>(2)?, "note": r.get::<_, String>(3)? })))?;
    Ok(Json(json!({ "live": live, "changed": changed, "versions": rows.collect::<rusqlite::Result<Vec<_>>>()? })))
}

#[derive(Deserialize)]
pub struct Revert {
    version: i64,
    /// Also bring the old version back into the editor.
    #[serde(default)]
    draft: bool,
}

/// Makes an earlier version live again, or brings it back into the editor.
pub async fn revert(State(app): State<App>, Editor(me): Editor, Path(id): Path<String>, Json(body): Json<Revert>) -> Result<Json<Value>> {
    let blob: Option<Vec<u8>> =
        app.db().get().query_row("SELECT bundle FROM releases WHERE bot = ?1 AND version = ?2", params![id, body.version], |r| r.get(0)).optional()?;
    let bundle = Bundle::unpack(&blob.ok_or_else(|| Error::missing("That version"))?)?;
    if body.draft {
        bundle.fill(&app, &id)?;
        bots::replace(&app, &me.name, &id, &bundle.bot)?;
        app.db().log(&me.name, "restored to editor", &format!("{id} version {}", body.version));
    } else {
        // The draft now differs from what is live.
        app.db().get().execute("UPDATE bots SET live = ?1, live_rev = -1 WHERE id = ?2", params![body.version, id])?;
        app.hub.forget_live(&id);
        app.db().log(&me.name, "went back to", &format!("{id} version {}", body.version));
        app.tell(json!({ "t": "bots" }));
    }
    Ok(Json(json!({ "ok": true })))
}

fn download(name: &str, mime: &str, bytes: Vec<u8>) -> Response {
    let headers = [(header::CONTENT_TYPE, mime.to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))];
    (headers, bytes).into_response()
}

pub async fn export(State(app): State<App>, Editor(_): Editor, Path(id): Path<String>) -> Result<Response> {
    let bundle = Bundle::of(&app, &id)?;
    Ok(download(&format!("{id}.openbot"), "application/json", serde_json::to_vec_pretty(&bundle)?))
}

pub async fn add_languages(app: &App, bundle: &Bundle) -> Result<()> {
    let settings = app.settings();
    let new: Vec<Pack> = bundle.languages.iter().filter(|p| !Packs::is_builtin(&p.code) && !settings.languages.iter().any(|l| l.code == p.code)).cloned().collect();
    if !new.is_empty() {
        app.change(|s| {
            s.languages.extend(new);
            Ok(())
        })
        .await?;
    }
    Ok(())
}

// ---- A website without a server ----------------------------------------------------------------

const SITE_README: &str = include_str!("../../../deploy/site-README.txt");

/// Whether a passage with these labels is wanted.
fn labelled(wanted: &[String], has: &[String]) -> bool {
    wanted.iter().any(|w| has.iter().any(|h| h.trim().eq_ignore_ascii_case(w.trim())))
}

/// Leaves only what conversations on a website need, because anyone can read the files of a website:
/// no work that runs by itself, no instructions for models, no addresses for email, and only the tables
/// and documents that the flows look into.
fn for_everyone(b: &mut Bundle) {
    let bot = &mut b.bot;
    bot.tests.clear();
    bot.notes.clear();
    bot.routines.clear();
    bot.access = Default::default();
    bot.ai = Default::default();
    // The main flow, those that start on a topic, an event or silence, and what these run.
    let on = |f: &String| bot.start_of(f).is_some_and(|(_, s)| !s.on.is_empty());
    let mut flows: Vec<String> = bot.flows.keys().filter(|f| on(f)).cloned().collect();
    flows.push(MAIN.into());
    let mut i = 0;
    while i < flows.len() {
        let text = json!(bot.nodes.values().filter(|n| n.flow == flows[i]).collect::<Vec<_>>()).to_string();
        let more: Vec<String> = bot.flows.keys().filter(|f| !flows.contains(f) && text.contains(&format!("\"{f}\""))).cloned().collect();
        flows.extend(more);
        i += 1;
    }
    bot.flows.retain(|f, _| flows.contains(f));
    bot.nodes.retain(|_, n| flows.contains(&n.flow));
    let nodes = &bot.nodes;
    bot.edges.retain(|_, e| nodes.contains_key(&e.from) && nodes.contains_key(&e.to));
    let (mut tools, mut agents, mut read, mut kept) = (vec![], vec![], vec![], vec![]);
    let mut labels: Option<Vec<String>> = Some(vec![]);
    let mut look = |only: &[String]| match &mut labels {
        Some(all) if !only.is_empty() => all.extend(only.iter().cloned()),
        _ => labels = None,
    };
    for n in bot.nodes.values_mut() {
        n.note.clear();
        n.pin = Value::Null;
        match &mut n.kind {
            Kind::Ai(a) => {
                a.instructions.clear();
                if a.use_knowledge {
                    look(&a.labels);
                }
            }
            Kind::Knowledge(k) => look(&k.labels),
            Kind::Agent(e) => {
                agents.push(e.agent.clone());
                if let Some(a) = bot.agents.get(&e.agent).filter(|a| !a.documents.is_empty()) {
                    look(&a.labels);
                }
            }
            Kind::Tool(t) => tools.push(t.tool.clone()),
            Kind::Table(t) => (if matches!(t.op.as_str(), "find" | "count") { &mut read } else { &mut kept }).push(t.table.clone()),
            Kind::Email(m) => *m = Default::default(),
            Kind::Approve(a) => (a.mail, a.text) = Default::default(),
            Kind::Sql(q) => *q = Default::default(),
            _ => {}
        }
    }
    bot.tools.retain(|id, _| tools.contains(id));
    bot.agents.retain(|id, _| agents.contains(id));
    for a in bot.agents.values_mut() {
        // Without a model it can greet, look into documents and say that it doesn't know.
        *a = Agent {
            name: a.name.clone(),
            greeting: a.greeting.clone(),
            suggest: a.suggest.clone(),
            fallback: a.fallback.clone(),
            documents: a.documents.clone(),
            labels: a.labels.clone(),
            top: a.top,
            ..Default::default()
        };
    }
    b.tables.retain(|t| read.contains(&t.id) || kept.contains(&t.id));
    b.tables.iter_mut().filter(|t| !read.contains(&t.id)).for_each(|t| t.rows.clear());
    if let Some(wanted) = labels {
        b.chunks.retain(|c| labelled(&wanted, &c.labels));
    }
    let chunks = &b.chunks;
    b.docs.retain(|d| chunks.iter().any(|c| c.doc == d.id));
    // Meanings need the model that made them, which a plain website doesn't have.
    b.chunks.iter_mut().for_each(|c| c.vec.clear());
}

/// What a plain website shows to everyone and what it can't do, for the author to see before exporting.
pub async fn site_limits(State(app): State<App>, Editor(_): Editor, Path(id): Path<String>) -> Result<Json<Value>> {
    let mut all = Bundle::of(&app, &id)?;
    for_everyone(&mut all);
    let bot = &all.bot;
    let list = |names: Vec<&str>| names.iter().map(|n| format!("“{n}”")).collect::<Vec<_>>().join(", ");
    let mut public = Vec::new();
    let tables: Vec<&str> = all.tables.iter().filter(|t| !t.rows.is_empty()).map(|t| t.name.as_str()).collect();
    if !tables.is_empty() {
        public.push(format!("Anyone can read every row of {}, because the website brings along the tables that the bot looks into.", list(tables)));
    }
    if !all.docs.is_empty() {
        let names: Vec<&str> = all.docs.iter().take(5).map(|d| d.name.as_str()).collect();
        let more = if all.docs.len() > 5 { format!(" and {} more", all.docs.len() - 5) } else { String::new() };
        public.push(format!("Anyone can read all of {}{more}, because the website brings along the documents that the bot answers from.", list(names)));
    }
    let mut out = Vec::new();
    for n in bot.nodes.values().filter(|n| !n.off) {
        match &n.kind {
            Kind::Ai(a) if a.use_knowledge => out.push("AI steps quote the best matching sentence from your documents."),
            Kind::Ai(_) => out.push("AI steps without documents show their fallback reply."),
            Kind::Route(r) if r.use_ai => out.push("Topics are matched by their example phrases only."),
            Kind::Handoff(_) => out.push("Handoffs take the \"no reply\" exit, because no staff can be reached."),
            Kind::Api(_) => out.push("API calls run in the visitor's browser, so the other site must allow them."),
            Kind::Table(t) if t.op == "find" || t.op == "count" => out.push("Tables can be read, as they were when you exported them."),
            Kind::Table(_) => out.push("Steps that write to a table only change it for that visitor, until the page is closed."),
            Kind::Email(_) => out.push("Email isn't sent; the step takes its \"error\" exit."),
            Kind::Later(_) => out.push("Planned messages only come while the page is open."),
            Kind::Agent(e) if bot.agents.get(&e.agent).is_some_and(|a| !a.documents.is_empty()) => {
                out.push("Agents quote the best matching sentence from your documents, because no model runs there.")
            }
            Kind::Agent(_) => out.push("Agents show their fallback reply, because no model runs there."),
            Kind::Tool(t) => match bot.tools.get(&t.tool).map(|t| t.kind.as_str()) {
                Some("http") => out.push("API calls run in the visitor's browser, so the other site must allow them."),
                Some("mcp") => out.push("Tools of MCP servers aren't there; their steps take the \"error\" exit."),
                _ => {}
            },
            Kind::Approve(_) => out.push("Nobody can be asked for approval, so those steps take the \"nobody decided\" exit."),
            Kind::Pause(p) if p.call || p.unit != "seconds" || !p.at.trim().is_empty() => {
                out.push("Longer waits only go on while the page is open, and no other program can end them.")
            }
            Kind::Batch(_) => out.push("Several flows at once need the server; the step takes its \"error\" exit."),
            Kind::File(_) | Kind::Sql(_) => out.push("Files and databases need the server; the steps take their \"error\" exit."),
            Kind::Question(q) if q.expect == "file" => out.push("Files that visitors choose stay in their browser. An API step can't send them on."),
            _ => {}
        }
    }
    if !bot.translate.is_empty() {
        out.push("Only the languages the bot is written in are offered, because nothing translates live.");
    }
    if json!([bot.nodes, bot.tools]).to_string().contains("secret.") {
        out.push("Stored passwords and keys aren't put into the website, because anyone could read them there. Steps that need one fail.");
    }
    out.push("Visitors type or tap; replies can be read aloud, but there is no microphone.");
    for text in out {
        if !public.iter().any(|t| t == text) {
            public.push(text.into());
        }
    }
    Ok(Json(json!(public)))
}

fn media_name(id: &str, mime: &str) -> String {
    let end = match mime {
        "image/jpeg" => "jpg",
        "model/gltf-binary" => "vrm",
        "audio/mpeg" => "mp3",
        "video/mp4" => "mp4",
        m => mime_guess::get_mime_extensions_str(m).and_then(|e| e.first()).copied().unwrap_or("bin"),
    };
    format!("media/{id}.{end}")
}

/// Whether a file is needed for this text. Only fonts can be left out: those of scripts it doesn't use.
fn writes_with(path: &str, text: &str) -> bool {
    const FONTS: [(&str, u32, u32); 23] = [
        ("noto-sans-armenian", 0x530, 0x58F),
        ("noto-sans-hebrew", 0x590, 0x5FF),
        ("noto-sans-arabic", 0x600, 0x6FF),
        ("noto-nastaliq-urdu", 0x600, 0x6FF),
        ("noto-sans-devanagari", 0x900, 0x97F),
        ("noto-sans-bengali", 0x980, 0x9FF),
        ("noto-sans-gurmukhi", 0xA00, 0xA7F),
        ("noto-sans-gujarati", 0xA80, 0xAFF),
        ("noto-sans-oriya", 0xB00, 0xB7F),
        ("noto-sans-tamil", 0xB80, 0xBFF),
        ("noto-sans-telugu", 0xC00, 0xC7F),
        ("noto-sans-kannada", 0xC80, 0xCFF),
        ("noto-sans-malayalam", 0xD00, 0xD7F),
        ("noto-sans-sinhala", 0xD80, 0xDFF),
        ("noto-sans-thai", 0xE00, 0xE7F),
        ("noto-sans-lao", 0xE80, 0xEFF),
        ("noto-serif-tibetan", 0xF00, 0xFFF),
        ("noto-sans-myanmar", 0x1000, 0x109F),
        ("noto-sans-georgian", 0x10A0, 0x10FF),
        ("noto-sans-ethiopic", 0x1200, 0x139F),
        ("noto-sans-khmer", 0x1780, 0x17FF),
        ("noto-sans-ol-chiki", 0x1C50, 0x1C7F),
        ("noto-sans-meetei-mayek", 0xABC0, 0xABFF),
    ];
    let file = path.rsplit('/').next().unwrap_or("");
    FONTS.iter().find(|f| file.starts_with(f.0)).is_none_or(|(_, from, to)| {
        // The danda of Devanagari ends sentences in other scripts too.
        text.chars().any(|c| (*from..=*to).contains(&(c as u32)) && !matches!(c, '।' | '॥'))
    })
}

pub async fn site(State(app): State<App>, Editor(me): Editor, Path(id): Path<String>) -> Result<Response> {
    let mut bundle = must_be_live(&app, &id)?;
    for_everyone(&mut bundle);
    // Pictures that only stood in what was left out.
    let used = serde_json::to_string(&bundle.bot)?;
    bundle.assets.retain(|id, _| used.contains(&format!(":{id}")));
    let packs = app.packs();
    bundle.languages = bundle.bot.languages.iter().map(|l| packs.get(l).clone()).collect();
    let mut zip = Zip::new();
    let assets = std::mem::take(&mut bundle.assets);
    for (id, a) in &assets {
        zip.add(&media_name(id, &a.mime), &BASE64_STANDARD.decode(&a.data).unwrap_or_default())?;
    }
    let names: BTreeMap<&String, String> = assets.iter().map(|(id, a)| (id, media_name(id, &a.mime))).collect();
    let mut value = serde_json::to_value(&bundle)?;
    value["media"] = json!(names);
    value["english"] = json!(packs.get("en").strings);
    let text = value.to_string();
    zip.add("bot.json", text.as_bytes())?;
    for (path, bytes) in web::site_files()? {
        if path == "embed.js" {
            // Other sites may use the button, and couldn't read a file of its own beside it.
            let look = crate::visitor::button(&bundle.bot);
            zip.add(&path, String::from_utf8_lossy(&bytes).replacen("var look = {};", &format!("var look = {look};"), 1).as_bytes())?;
            continue;
        }
        let idle = path.contains("/vrm-") && !bundle.bot.look.avatar.starts_with("vrm:");
        if !idle && writes_with(&path, &text) {
            zip.add(&path, &bytes)?;
        }
    }
    zip.add("README.txt", SITE_README.replace("{id}", &id).replace("{name}", &bundle.bot.name).as_bytes())?;
    app.db().log(&me.name, "exported website", &id);
    Ok(download(&format!("{id}-website.zip"), "application/zip", zip.finish()?))
}

struct Zip(zip::ZipWriter<std::io::Cursor<Vec<u8>>>);

impl Zip {
    fn new() -> Self {
        Self(zip::ZipWriter::new(std::io::Cursor::new(Vec::new())))
    }
    fn add(&mut self, path: &str, bytes: &[u8]) -> Result<()> {
        self.add_mode(path, bytes, 0o644)
    }
    fn add_mode(&mut self, path: &str, bytes: &[u8], mode: u32) -> Result<()> {
        self.0.start_file(path, zip::write::SimpleFileOptions::default().unix_permissions(mode).large_file(bytes.len() > 1 << 31))?;
        self.0.write_all(bytes)?;
        Ok(())
    }
    fn finish(self) -> Result<Vec<u8>> {
        Ok(self.0.finish()?.into_inner())
    }
}

// ---- Your own server ---------------------------------------------------------------------------

const KIT: [(&str, &str); 4] = [
    ("docker-compose.yml", include_str!("../../../deploy/docker-compose.yml")),
    ("Caddyfile", include_str!("../../../deploy/Caddyfile")),
    ("openbot.service", include_str!("../../../deploy/openbot.service")),
    ("README.md", include_str!("../../../deploy/README.md")),
];

/// Everything needed to run a bot on a server of one's own.
pub async fn kit(State(app): State<App>, Owner(me): Owner, Path(id): Path<String>) -> Result<Response> {
    let bundle = must_be_live(&app, &id)?;
    let token = crate::auth::random_id() + &crate::auth::random_id();
    let binary = server_binary();
    let mut zip = Zip::new();
    for (name, text) in KIT {
        let mut text = text.replace("{id}", &id).replace("{version}", crate::VERSION);
        if name == "docker-compose.yml" && binary.is_some() {
            // The program itself is in the kit, so nothing has to be downloaded from a registry.
            text = text.replace(&format!("image: ghcr.io/asrivastava-curatorial-ws/openbot-server:{}", crate::VERSION), "build: .");
        }
        zip.add(name, text.as_bytes())?;
    }
    if let Some(bytes) = &binary {
        zip.add_mode("openbot-server", bytes, 0o755)?;
        zip.add("Dockerfile", include_bytes!("../../../deploy/Dockerfile.kit"))?;
    }
    zip.add_mode(".env", format!("# Your domain name, already pointing at this server.\nDOMAIN=bots.example.org\n\n# Lets OpenBot Studio publish here. Keep it secret.\nOPENBOT_DEPLOY_TOKEN={token}\n").as_bytes(), 0o600)?;
    zip.add(&format!("bots/{id}.openbot"), &serde_json::to_vec(&bundle)?)?;
    app.db().log(&me.name, "made server kit", &id);
    Ok(download(&format!("{id}-server.zip"), "application/zip", zip.finish()?))
}

/// The stand-alone server that ships next to the desktop app, when it can run on a Linux server.
fn server_binary() -> Option<Vec<u8>> {
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    if exe.file_name()? == "openbot-server" {
        return std::fs::read(exe).ok();
    }
    std::fs::read(exe.with_file_name("openbot-server")).ok()
}

pub async fn targets(State(app): State<App>, Editor(_): Editor) -> Json<Value> {
    // Tokens stay on the server.
    let list: Vec<Value> = app.settings().targets.iter().map(|t| json!({ "id": t.id, "name": t.name, "url": t.url })).collect();
    Json(json!(list))
}

pub async fn add_target(State(app): State<App>, Owner(me): Owner, Json(mut t): Json<Target>) -> Result<Json<Value>> {
    let url = reqwest::Url::parse(t.url.trim()).map_err(|_| Error::bad("Enter the server's address, such as https://bots.example.org."))?;
    if url.scheme() != "https" && !crate::api::is_local(&url) {
        return Err(Error::bad("Use an https:// address, so the token stays private."));
    }
    t.url = t.url.trim().trim_end_matches('/').into();
    t.id = crate::auth::random_id();
    if t.name.trim().is_empty() {
        t.name = url.host_str().unwrap_or("Server").into();
    }
    // Check the address and token before saving them.
    talk(&app, &t, None).await?;
    let id = t.id.clone();
    app.db().log(&me.name, "added server", &t.url);
    app.change(|s| {
        s.targets.push(t);
        Ok(())
    })
    .await?;
    Ok(Json(json!({ "id": id })))
}

pub async fn remove_target(State(app): State<App>, Owner(me): Owner, Path(id): Path<String>) -> Result<Json<Value>> {
    app.change(|s| {
        s.targets.retain(|t| t.id != id);
        Ok(())
    })
    .await?;
    app.db().log(&me.name, "removed server", &id);
    Ok(Json(json!({ "ok": true })))
}

async fn talk(app: &App, t: &Target, body: Option<Vec<u8>>) -> Result<Value> {
    let url = reqwest::Url::parse(&format!("{}/api/deploy", t.url)).map_err(|_| Error::bad("The server's address isn't valid."))?;
    let client = app.http.pick(&url);
    let req = match body {
        Some(bytes) => client.put(url).body(bytes).header(header::CONTENT_TYPE, "application/json").timeout(std::time::Duration::from_secs(600)),
        None => client.get(url).timeout(std::time::Duration::from_secs(20)),
    };
    let res = req.bearer_auth(&t.token).send().await.map_err(|_| Error::new(StatusCode::BAD_GATEWAY, "The server isn't reachable."))?;
    if res.status() == 401 {
        return Err(Error::bad("The server doesn't accept this token."));
    }
    if res.status() == 404 {
        return Err(Error::bad("There is no OpenBot server at this address, or it doesn't accept deployments."));
    }
    let res = crate::api::ok(res).await?;
    serde_json::from_slice(&crate::api::limited(res, 1 << 20).await?).map_err(|_| Error::bad("That isn't an OpenBot server."))
}

/// Sends the live version of a bot to another OpenBot server.
pub async fn deploy(State(app): State<App>, Editor(me): Editor, Path(id): Path<String>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let settings = app.settings();
    let target = settings.targets.iter().find(|t| t.id == body["target"]).ok_or_else(|| Error::missing("That server"))?;
    let mut bundle = must_be_live(&app, &id)?;
    bundle.bot.id.clone_from(&id);
    let reply = talk(&app, target, Some(serde_json::to_vec(&bundle)?)).await?;
    app.db().log(&me.name, "deployed", &format!("{id} to {}", target.url));
    Ok(Json(json!({ "url": format!("{}{}", target.url, reply["path"].as_str().unwrap_or("")), "missing": reply["missing"] })))
}

fn check_token(app: &App, headers: &HeaderMap) -> Result<()> {
    let want = app.options.deploy_token.as_deref().ok_or_else(|| Error::missing("That page"))?;
    let given = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()?.strip_prefix("Bearer ")).unwrap_or("");
    if !same(given, want) {
        return Err(Error::new(StatusCode::UNAUTHORIZED, "The token isn't right."));
    }
    Ok(())
}

pub async fn deploy_check(State(app): State<App>, headers: HeaderMap) -> Result<Json<Value>> {
    check_token(&app, &headers)?;
    Ok(Json(json!({ "openbot": crate::VERSION })))
}

/// The receiving end: installs a bot under its own id and publishes it at once.
pub async fn receive(State(app): State<App>, headers: HeaderMap, body: Bytes) -> Result<Json<Value>> {
    check_token(&app, &headers)?;
    let bundle = Bundle::parse(&body)?;
    add_languages(&app, &bundle).await?;
    let id = put(&app, "Deployment", bundle)?;
    // Keys, connections and models aren't part of a bot, so whoever sent it hears what is missing here.
    let loaded = crate::runtime::load_live(&app, &id)?;
    let bot = &loaded.bot;
    let mut missing: Vec<String> = lacks(&app, bot).into_iter().map(|i| i.text).collect();
    let thinks = !bot.agents.is_empty() || bot.nodes.values().any(|n| !n.off && matches!(n.kind, Kind::Ai(_)));
    if thinks && app.chat_connection().await.is_none() {
        missing.push("There is no AI model. Agents can't work without one, and AI steps quote the documents.".into());
    }
    missing.sort();
    missing.dedup();
    Ok(Json(json!({ "path": format!("/b/{id}"), "missing": missing })))
}

fn put(app: &App, who: &str, bundle: Bundle) -> Result<String> {
    let id = bundle.bot.id.clone();
    let clean = id.len() >= 2 && id.len() <= 60 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !clean {
        return Err(Error::bad("The bot's id isn't valid."));
    }
    if bots::must_exist(app, &id).is_ok() {
        bundle.fill(app, &id)?;
        bots::replace(app, who, &id, &bundle.bot)?;
    } else {
        bundle.install(app, who)?;
    }
    publish_now(app, who, &id, "Deployed")?;
    Ok(id)
}

/// Publishes the bot files in a folder that changed since last time. Used by servers at start.
pub async fn import_folder(app: &App, dir: &std::path::Path) -> Result<()> {
    let mut files: Vec<_> = std::fs::read_dir(dir)?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "openbot")).collect();
    files.sort();
    for path in files {
        let bytes = std::fs::read(&path)?;
        let hash = crate::auth::digest(&String::from_utf8_lossy(&bytes));
        let key = format!("import {}", path.file_name().unwrap_or_default().to_string_lossy());
        if app.db().kv(&key)?.as_deref() == Some(&hash) {
            continue;
        }
        let bundle = Bundle::parse(&bytes).map_err(|e| Error::bad(format!("{}: {e}", path.display())))?;
        add_languages(app, &bundle).await?;
        let id = put(app, "Import", bundle)?;
        app.db().set_kv(&key, &hash)?;
        tracing::info!("published {id} from {}", path.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_hosts() {
        let hosts = ["localhost".to_string(), "*.vitm.example".to_string()];
        assert!(host_allowed(&hosts, "LOCALHOST") && host_allowed(&hosts, "api.vitm.example"));
        assert!(!host_allowed(&hosts, "vitm.example.evil.com") && !host_allowed(&hosts, "evilvitm.example"));
        assert!(host_allowed(&["*".to_string()], "anything"));
    }
}
