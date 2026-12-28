//! Messaging channels: Telegram, WhatsApp and any other service described by an API definition.
//!
//! Messages come in by asking for them, through a connection that stays open, or as web requests from
//! the service. Everything about a service is in its definition; nothing here knows its name.

use crate::api::{self, ApiDef, Blob, Files, Vars};
use crate::app::App;
use crate::auth::same;
use crate::error::{Error, Result};
use crate::jwt;
use crate::markup;
use crate::runtime::{self, Live};
use crate::settings::Connection;
use crate::{phone, visitor, voice};
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_util::{SinkExt, StreamExt};
use openbot_core::engine::{Pick, Said};
use openbot_core::expr::{to_num, to_text, truthy};
use openbot_core::template::render;
use openbot_core::{Engine, Event, Input};
use rusqlite::OptionalExtension;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, VecDeque};
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::task::JoinHandle;

#[derive(Clone, Debug, Default, Serialize)]
pub struct Status {
    /// starting, ok or error
    pub state: String,
    pub text: String,
}

struct Task {
    /// What it was started with; a difference means it must be restarted.
    made_from: String,
    handle: JoinHandle<()>,
}

#[derive(Default)]
pub struct Manager {
    tasks: Mutex<HashMap<String, Task>>,
    status: Mutex<HashMap<String, Status>>,
    /// Messages already handled; services repeat themselves when they are unsure.
    seen: Mutex<VecDeque<String>>,
    /// The last message of each person that is still being answered.
    busy: Mutex<HashMap<String, JoinHandle<()>>>,
    /// Access tokens that services hand out for a while, by connection.
    tokens: tokio::sync::Mutex<HashMap<String, (Value, Instant)>>,
}

impl Manager {
    pub fn status(&self) -> HashMap<String, Status> {
        self.status.lock().unwrap().clone()
    }

    fn set(&self, app: &App, id: &str, state: &str, text: impl Into<String>) {
        let new = Status { state: state.into(), text: text.into() };
        let old = self.status.lock().unwrap().insert(id.into(), new.clone());
        if old.is_none_or(|o| o.state != new.state || o.text != new.text) {
            app.tell(json!({ "t": "status", "id": id, "status": new }));
        }
    }

    fn first_time(&self, key: String) -> bool {
        let mut seen = self.seen.lock().unwrap();
        if seen.contains(&key) {
            return false;
        }
        seen.push_back(key);
        if seen.len() > 4000 {
            seen.pop_front();
        }
        true
    }

    /// Starts, stops and restarts background work so that it matches the settings.
    pub async fn sync(&self, app: &App) {
        let settings = app.settings();
        let mut want: HashMap<String, (String, Work)> = HashMap::new();
        let mut phone = false;
        for c in settings.connections.iter().filter(|c| c.enabled) {
            let Ok(def) = app.api(&c.api) else { continue };
            if !c.start.trim().is_empty() {
                let made_from = format!("{}|{}", c.start, app.models_dir().display());
                want.insert(format!("start {}", c.id), (made_from, Work::Program(c.clone())));
            }
            if def.kind == "channel" {
                if def.id == "phone" {
                    phone = true;
                } else if def.calls.contains_key("poll") || def.socket.is_some() || def.webhook.is_some() {
                    // The address the service has to call is part of it, for those that are told.
                    let made_from = json!([c, def, if def.calls.contains_key("setup") { settings.public_url.as_str() } else { "" }]).to_string();
                    want.insert(c.id.clone(), (made_from, Work::Channel(c.clone(), Box::new(def))));
                }
            }
        }
        if phone {
            let port = if settings.phone_port == 0 { phone::PORT } else { settings.phone_port };
            want.insert("phone".into(), (port.to_string(), Work::Phone(port)));
        }
        let stopped: Vec<Task> = {
            let mut tasks = self.tasks.lock().unwrap();
            let stale: Vec<String> = tasks.iter().filter(|(k, t)| want.get(*k).is_none_or(|w| w.0 != t.made_from)).map(|(k, _)| k.clone()).collect();
            stale.iter().filter_map(|k| tasks.remove(k)).collect()
        };
        for t in stopped {
            t.handle.abort();
            let _ = t.handle.await;
        }
        let mut tasks = self.tasks.lock().unwrap();
        for (key, (made_from, work)) in want {
            if tasks.contains_key(&key) {
                continue;
            }
            let app = app.clone();
            let handle = tokio::spawn(async move {
                match work {
                    Work::Channel(c, def) => receive_all(app, c, *def).await,
                    Work::Program(c) => keep_running(app, c).await,
                    Work::Phone(port) => phone::serve(app, port).await,
                }
            });
            tasks.insert(key, Task { made_from, handle });
        }
        let ids: Vec<&String> = settings.connections.iter().filter(|c| c.enabled).map(|c| &c.id).collect();
        self.status.lock().unwrap().retain(|k, _| ids.contains(&k) || ["phone", "lan", "public"].contains(&k.as_str()));
    }

    /// Something that was switched off has no state to show.
    pub fn forget(&self, id: &str) {
        self.status.lock().unwrap().remove(id);
    }

    pub fn note(&self, app: &App, id: &str, state: &str, text: impl Into<String>) {
        self.set(app, id, state, text);
    }

    pub fn stop(&self) {
        for (_, t) in self.tasks.lock().unwrap().drain() {
            t.handle.abort();
        }
    }
}

enum Work {
    Channel(Connection, Box<ApiDef>),
    Program(Connection),
    Phone(u16),
}

/// Runs a helper program, such as a speech server, for as long as OpenBot runs.
async fn keep_running(app: App, conn: Connection) {
    let vars = Vars::from_iter([("models".to_string(), app.models_dir().display().to_string().into())]);
    let scope = openbot_core::expr::Scope { vars: &vars, extra: vec![], clock: api::clock() };
    let args = split_command(&render(&conn.start, &scope));
    let mut wait = 2;
    loop {
        let Some(path) = args.first().and_then(|a| voice::program(a)) else {
            let name = args.first().cloned().unwrap_or_default();
            return app.channels.set(&app, &conn.id, "error", format!("The program \"{name}\" isn't installed."));
        };
        let mut cmd = Command::new(path);
        cmd.args(&args[1..]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000);
        let started = Instant::now();
        let mut last = String::new();
        match cmd.spawn() {
            Ok(mut child) => {
                app.channels.set(&app, &conn.id, "ok", "Running");
                if let Some(err) = child.stderr.take() {
                    let mut lines = BufReader::new(err).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        tracing::debug!("{}: {line}", conn.name);
                        last = line;
                    }
                }
                let _ = child.wait().await;
            }
            Err(e) => last = e.to_string(),
        }
        if started.elapsed() > Duration::from_secs(60) {
            wait = 2;
        }
        let why = openbot_core::engine::clip(last.trim(), 200);
        app.channels.set(&app, &conn.id, "error", format!("It stopped; trying again. {why}"));
        tokio::time::sleep(Duration::from_secs(wait)).await;
        wait = (wait * 2).min(60);
    }
}

/// Splits a command line, honouring quotes, the same way on every system.
pub fn split_command(line: &str) -> Vec<String> {
    let (mut out, mut word, mut quote, mut open) = (vec![], String::new(), None, false);
    for c in line.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => (quote, open) = (Some(c), true),
            (None, c) if c.is_whitespace() => {
                if open || !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
                open = false;
            }
            (_, c) => word.push(c),
        }
    }
    if open || !word.is_empty() {
        out.push(word);
    }
    out
}

// ---- Receiving ---------------------------------------------------------------------------------

/// What a conversation came through, for statistics: the kind of service, or the part of our own site.
pub fn kind_of(app: &App, channel: &str) -> String {
    app.settings().connection(channel).map_or_else(|| channel.to_string(), |c| c.api.clone())
}

fn hook_url(app: &App, conn: &Connection) -> String {
    let base = app.settings().public_url.clone();
    if base.is_empty() {
        String::new()
    } else {
        format!("{base}/hooks/{}", conn.id)
    }
}

fn own_vars(app: &App, def: &ApiDef, conn: &Connection) -> Vars {
    let mut v = api::vars(def, conn);
    v.insert("hookUrl".into(), hook_url(app, conn).into());
    v
}

/// Adds the access token a service hands out, asking for a new one before the old one runs out.
pub async fn with_token(app: &App, conn: &Connection, def: &ApiDef, mut vars: Vars) -> Result<Vars> {
    let Some(call) = def.calls.get("token") else { return Ok(vars) };
    // One that was asked for with other keys, or for another language, must not be used.
    let asked = api::prepare(call, &vars)?;
    let id = format!("{}|{}", conn.id, crate::auth::digest(&format!("{} {:?} {}", asked.url, asked.headers, asked.body)));
    let mut map = app.channels.tokens.lock().await;
    let good = map.get(&id).filter(|(_, until)| *until > Instant::now()).map(|t| t.0.clone());
    let token = match good {
        Some(t) => t,
        None => {
            let reply = api::call(app, call, &vars, Files::new()).await?;
            let token = api::pick(call, "token", &vars, "response", &reply);
            if to_text(&token).is_empty() {
                return Err(Error::bad(format!("{} gave no access token.", def.name)));
            }
            let seconds = to_num(&api::pick(call, "expires", &vars, "response", &reply)).unwrap_or(1800.0);
            map.insert(id, (token.clone(), Instant::now() + Duration::from_secs_f64((seconds - 120.0).clamp(30.0, 86_000.0))));
            token
        }
    };
    vars.insert("accessToken".into(), token);
    Ok(vars)
}

/// Makes a call with a fresh access token where the service wants one.
async fn call(app: &App, conn: &Connection, def: &ApiDef, name: &str, vars: &Vars, files: Files<'_>) -> Result<Value> {
    let vars = with_token(app, conn, def, vars.clone()).await?;
    api::call(app, def.call(name)?, &vars, files).await
}

async fn receive_all(app: App, conn: Connection, def: ApiDef) {
    let base = own_vars(&app, &def, &conn);
    app.channels.set(&app, &conn.id, "starting", "Connecting");
    let ready = async {
        let ready = with_token(&app, &conn, &def, base.clone()).await?;
        let name = test(&app, &def, &ready).await?;
        if def.calls.contains_key("setup") {
            if to_text(&base["hookUrl"]).is_empty() {
                return Err(Error::bad("Set the public address in Settings, Online, so the service can reach this computer."));
            }
            call(&app, &conn, &def, "setup", &base, Files::new()).await?;
        }
        Ok(name)
    };
    let polls = def.calls.contains_key("poll");
    match ready.await {
        Ok(_) if !polls && def.socket.is_none() && !def.calls.contains_key("test") => app.channels.set(&app, &conn.id, "ok", "Waiting for messages"),
        Ok(name) => app.channels.set(&app, &conn.id, "ok", name),
        Err(e) => app.channels.set(&app, &conn.id, "error", api::mask(&e.text, &def, &base)),
    }
    if def.socket.is_some() {
        listen(app, conn, def, base).await;
    } else if polls {
        poll(app, conn, def, base).await;
    }
}

async fn poll(app: App, conn: Connection, def: ApiDef, base: Vars) {
    let key = format!("cursor {}", conn.id);
    let mut cursor: Value = app.db().kv(&key).ok().flatten().and_then(|v| serde_json::from_str(&v).ok()).unwrap_or(0.into());
    let mut wait = 1;
    loop {
        let mut v = base.clone();
        v.insert("cursor".into(), cursor.clone());
        let Ok(c) = def.call("poll") else { return };
        // Most services hold the line until something happens; with the others we must not hurry.
        let pause = if c.timeout >= 25 { Duration::from_millis(50) } else { Duration::from_millis(1500) };
        match call(&app, &conn, &def, "poll", &v, Files::new()).await {
            Ok(body) => {
                if app.channels.status().get(&conn.id).is_some_and(|s| s.state == "error") {
                    app.channels.set(&app, &conn.id, "ok", "Connected");
                }
                wait = 1;
                if let (Some(src), true) = (def.read.get("joins"), def.calls.contains_key("join")) {
                    for join in openbot_core::expr::list(&api::read(src, &v, vec![("body", body.clone())])) {
                        let mut v = v.clone();
                        v.insert("join".into(), join);
                        if let Err(e) = call(&app, &conn, &def, "join", &v, Files::new()).await {
                            tracing::warn!("{}: {}", conn.name, api::mask(&e.text, &def, &base));
                        }
                    }
                }
                let list = items(&def, &v, &body);
                let mut next = cursor.clone();
                if let Some(src) = def.read.get("cursor") {
                    for item in list.iter().chain(list.is_empty().then_some(&Value::Null)) {
                        let new = api::read(src, &v, vec![("item", item.clone()), ("body", body.clone())]);
                        if !new.is_null() {
                            next = new;
                        }
                    }
                }
                if next != cursor {
                    cursor = next;
                    let _ = app.db().set_kv(&key, &cursor.to_string());
                }
                for item in list {
                    receive(&app, &conn, &def, item, &body);
                }
                tokio::time::sleep(pause).await;
            }
            Err(e) => {
                app.channels.set(&app, &conn.id, "error", api::mask(&e.text, &def, &base));
                tokio::time::sleep(Duration::from_secs(wait)).await;
                wait = (wait * 2).min(60);
            }
        }
    }
}

// ---- Connections that stay open ----------------------------------------------------------------

/// Keeps a WebSocket open and handles what comes through it.
async fn listen(app: App, conn: Connection, def: ApiDef, base: Vars) {
    let mut wait = 1;
    loop {
        let began = Instant::now();
        let why = match one_socket(&app, &conn, &def, &base).await {
            // Services close connections now and then, and ask us to come back.
            Ok(()) => None,
            Err(e) => Some(api::mask(&e.text, &def, &base)),
        };
        if began.elapsed() > Duration::from_secs(60) {
            wait = 1;
        }
        if let Some(why) = why {
            app.channels.set(&app, &conn.id, "error", why);
            tokio::time::sleep(Duration::from_secs(wait)).await;
            wait = (wait * 2).min(120);
        } else {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
}

async fn one_socket(app: &App, conn: &Connection, def: &ApiDef, base: &Vars) -> Result<()> {
    use tokio_tungstenite::tungstenite::Message;
    let Some(socket) = &def.socket else { return Ok(()) };
    let mut vars = with_token(app, conn, def, base.clone()).await?;
    if let Some(open) = def.calls.get("open") {
        let reply = api::call(app, open, &vars, Files::new()).await?;
        vars.insert("opened".into(), api::pick(open, "url", &vars, "response", &reply));
    }
    for k in socket.keep.keys() {
        vars.insert(k.clone(), Value::Null);
    }
    let url = render(&socket.url, &openbot_core::expr::Scope { vars: &vars, extra: vec![], clock: api::clock() });
    let parsed = reqwest::Url::parse(&url).map_err(|_| Error::bad("The socket address isn't valid."))?;
    if !["ws", "wss"].contains(&parsed.scheme()) {
        return Err(Error::bad("The socket address must start with wss:// or ws://."));
    }
    let host = parsed.host_str().unwrap_or("").to_string();
    let limit = Duration::from_secs(20);
    let (ws, _) = tokio::time::timeout(limit, tokio_tungstenite::connect_async(url.as_str()))
        .await
        .map_err(|_| Error::bad(format!("{host} took too long to answer.")))?
        .map_err(|e| Error::bad(format!("{host} isn't reachable: {e}")))?;
    let (mut tx, mut rx) = ws.split();
    let lost = |e: tokio_tungstenite::tungstenite::Error| Error::bad(format!("The connection to {host} broke: {e}"));
    for s in socket.send.iter().filter(|s| s.when.is_empty()) {
        tx.send(Message::text(api::filled(&s.body, &vars, vec![])?.to_string())).await.map_err(lost)?;
    }
    app.channels.set(app, &conn.id, "ok", "Connected");
    let mut every: Option<Duration> = None;
    let mut beat = Instant::now();
    let mut heard = Instant::now();
    loop {
        let next = every.map_or(Duration::from_secs(30), |e| e.saturating_sub(beat.elapsed()));
        tokio::select! {
            () = tokio::time::sleep(next) => {
                beat = Instant::now();
                if every.is_some() && !socket.beat.is_null() {
                    tx.send(Message::text(api::filled(&socket.beat, &vars, vec![])?.to_string())).await.map_err(lost)?;
                } else {
                    tx.send(Message::Ping(Bytes::new())).await.map_err(lost)?;
                }
                if heard.elapsed() > every.unwrap_or(Duration::from_secs(30)) * 3 + Duration::from_secs(15) {
                    return Err(Error::bad(format!("{host} went silent.")));
                }
            }
            item = rx.next() => {
                heard = Instant::now();
                let text = match item {
                    Some(Ok(Message::Text(t))) => t.to_string(),
                    Some(Ok(Message::Close(c))) => {
                        return match c.map(|c| (u16::from(c.code), c.reason.to_string())) {
                            // 4000 and up are the service's own reasons, such as a wrong token.
                            Some((code, reason)) if code >= 4000 && !reason.is_empty() => Err(Error::bad(format!("{host} closed the connection: {reason}"))),
                            _ => Ok(()),
                        };
                    }
                    Some(Ok(_)) => continue,
                    Some(Err(e)) => return Err(lost(e)),
                    None => return Ok(()),
                };
                let Ok(event) = serde_json::from_str::<Value>(&text) else { continue };
                let seen = |src: &str| api::read(src, &vars, vec![("event", event.clone())]);
                let new: Vec<(String, Value)> = socket.keep.iter().map(|(k, src)| (k.clone(), seen(src))).filter(|(_, v)| !v.is_null()).collect();
                if every.is_none() && !socket.every.is_empty() {
                    every = to_num(&seen(&socket.every)).filter(|s| *s > 0.5).map(Duration::from_secs_f64);
                    beat = Instant::now();
                }
                let again = !socket.again.is_empty() && truthy(&seen(&socket.again));
                let failed = to_text(&seen(&socket.fail));
                vars.extend(new);
                if !failed.trim().is_empty() {
                    return Err(Error::bad(failed));
                }
                for s in socket.send.iter().filter(|s| !s.when.is_empty()) {
                    if truthy(&api::read(&s.when, &vars, vec![("event", event.clone())])) {
                        tx.send(Message::text(api::filled(&s.body, &vars, vec![("event", event.clone())])?.to_string())).await.map_err(lost)?;
                    }
                }
                for item in items(def, &vars, &event) {
                    receive_with(app, conn, def, &vars, item, &event);
                }
                if again {
                    return Ok(());
                }
            }
        }
    }
}

// ---- Understanding -----------------------------------------------------------------------------

pub async fn test(app: &App, def: &ApiDef, vars: &Vars) -> Result<String> {
    let Some(call) = def.calls.get("test") else { return Ok("Ready".into()) };
    let reply = api::call(app, call, vars, Files::new()).await?;
    let name = to_text(&api::pick(call, "name", vars, "response", &reply));
    Ok(if name.trim().is_empty() { "Connected".into() } else { format!("Connected as {}", name.trim()) })
}

fn items(def: &ApiDef, vars: &Vars, body: &Value) -> Vec<Value> {
    let src = def.read.get("items").map_or("[body]", String::as_str);
    match api::read(src, vars, vec![("body", body.clone())]) {
        Value::Array(a) => a,
        _ => vec![],
    }
}

/// An incoming message, read through the definition's expressions.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Incoming {
    pub id: String,
    pub peer: Value,
    pub name: String,
    pub lang: String,
    pub text: String,
    pub choice: String,
    pub voice: String,
    /// A picture or document: its id or address, and its name.
    pub file: String,
    pub file_name: String,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub reply: String,
    pub start: bool,
    /// Whatever else is needed to answer, such as a thread. Kept with the person.
    pub keep: Value,
}

pub fn understand(def: &ApiDef, vars: &Vars, item: &Value, body: &Value) -> Incoming {
    let get = |k: &str| def.read.get(k).map_or(Value::Null, |src| api::read(src, vars, vec![("item", item.clone()), ("body", body.clone())]));
    let text = |k: &str| to_text(&get(k));
    Incoming {
        id: text("id"),
        peer: get("peer"),
        name: text("name"),
        lang: text("lang"),
        text: text("text"),
        choice: text("choice"),
        voice: text("voice"),
        file: text("file"),
        file_name: text("fileName"),
        lat: to_num(&get("lat")).filter(|_| !get("lat").is_null()),
        lon: to_num(&get("lon")).filter(|_| !get("lon").is_null()),
        reply: text("reply"),
        start: truthy(&get("start")),
        keep: get("keep"),
    }
}

impl Incoming {
    fn is_empty(&self) -> bool {
        to_text(&self.peer).is_empty()
            || (self.text.trim().is_empty() && self.choice.is_empty() && self.voice.is_empty() && self.file.is_empty() && self.lat.is_none() && !self.start)
    }
}

/// Handles one message in the background, so the service gets its answer at once.
fn receive(app: &App, conn: &Connection, def: &ApiDef, item: Value, body: &Value) {
    receive_with(app, conn, def, &own_vars(app, def, conn), item, body);
}

fn receive_with(app: &App, conn: &Connection, def: &ApiDef, vars: &Vars, item: Value, body: &Value) {
    let msg = understand(def, vars, &item, body);
    if msg.is_empty() || (!msg.id.is_empty() && !app.channels.first_time(format!("{} {}", conn.id, msg.id))) {
        return;
    }
    // One person's messages are answered in the order they were sent, however long each one takes.
    let manager = &app.channels;
    let person = format!("{} {}", conn.id, to_text(&msg.peer));
    let mut busy = manager.busy.lock().unwrap();
    busy.retain(|_, m| !m.is_finished());
    let before = busy.remove(&person);
    let (app, conn, def, vars) = (app.clone(), conn.clone(), def.clone(), vars.clone());
    let this = tokio::spawn(async move {
        if let Some(before) = before {
            let _ = before.await;
        }
        if let Err(e) = answer(&app, &conn, &def, vars, msg).await {
            let text = api::mask(&e.text, &def, &api::vars(&def, &conn));
            tracing::warn!("{}: {text}", conn.name);
            app.channels.set(&app, &conn.id, "error", text);
        }
    });
    busy.insert(person, this);
}

/// Turns a message into input for the bot, and returns what the bot said to it.
async fn talk(app: &App, conn: &Connection, def: &ApiDef, vars: &mut Vars, msg: Incoming) -> Result<(Arc<Live>, Vec<Event>, bool)> {
    let peer = to_text(&msg.peer);
    let is_new = {
        let db = app.db();
        let db = db.get();
        db.query_row("SELECT 1 FROM sessions WHERE channel = ?1 AND peer = ?2 LIMIT 1", [&conn.id, &peer], |_| Ok(())).optional()?.is_none()
    };
    let lang = msg.lang.split(['-', '_']).next().unwrap_or("").to_string();
    let live = runtime::for_peer(app, &conn.id, &conn.bot, &peer, &msg.name, &lang)?;
    vars.insert("peer".into(), msg.peer.clone());
    vars.insert("reply".into(), msg.reply.clone().into());
    vars.insert("voice".into(), msg.voice.clone().into());
    vars.insert("keep".into(), msg.keep.clone());
    remember_way(app, &live, &msg.keep)?;
    for name in ["ack", "typing"] {
        if def.calls.get(name).is_some_and(|c| api::applies(c, vars)) {
            // Nice to have; a failure must not cost the reply.
            let _ = call(app, conn, def, name, vars, Files::new()).await;
        }
    }
    let mut events = Vec::new();
    let mut spoke = false;
    if is_new || msg.start {
        events = runtime::turn(app, &live, Input::Start).await?;
    }
    // The first words of someone who has just been greeted may start a topic, but they can't be the
    // answer to a question that hadn't been asked yet.
    let welcomed = events.iter().any(|e| matches!(e, Event::Message(_)));
    let too_early = is_new && msg.choice.is_empty() && (!live.takes_anything().await || (welcomed && only_greets(app, &live, &msg.text).await));
    let input = if msg.start || too_early {
        None
    } else if let Some(n) = msg.choice.strip_prefix("suggest:") {
        let offered = {
            let state = live.state.lock().await;
            let (packs, loaded) = (app.packs(), live.loaded());
            Engine::new(&loaded.bot, &packs, runtime::clock(&loaded.bot)).waiting(&state).suggest
        };
        n.parse::<usize>().ok().and_then(|n| offered.get(n).cloned()).map(|text| Input::Text { text })
    } else if !msg.choice.is_empty() {
        Some(Input::Choice { id: msg.choice })
    } else if !msg.voice.is_empty() {
        spoke = true;
        let heard = async {
            let bytes = fetch_media(app, conn, def, vars, &msg.voice).await?;
            let wav = if bytes.starts_with(b"RIFF") { bytes } else { voice::convert(&bytes, &["-ar", "16000", "-ac", "1", "-f", "wav", "{{output}}"]).await? };
            voice::listen(app, &live.lang().await, &wav).await
        };
        let text = heard.await.unwrap_or_else(|e| {
            tracing::warn!("{}: {}", conn.name, api::mask(&e.text, def, vars));
            String::new()
        });
        if text.is_empty() {
            let text = app.packs().text(&live.lang().await, "didntHear");
            events.retain(|e| !matches!(e, Event::Wait(_)));
            events.push(Event::Message(Said { role: "bot".into(), text, ..Default::default() }));
            return Ok((live, events, false));
        }
        Some(Input::Spoken { text })
    } else if !msg.file.is_empty() {
        let bytes = fetch_media(app, conn, def, vars, &msg.file).await?;
        let name = if msg.file_name.is_empty() { "file".into() } else { msg.file_name.clone() };
        let file = visitor::keep_file(app, &live, &name, &bytes.into())?;
        if !msg.text.trim().is_empty() {
            // The words under a picture come first, then the picture.
            events.retain(|e| !matches!(e, Event::Wait(_)));
            events.extend(runtime::turn(app, &live, Input::Text { text: msg.text }).await?);
        }
        Some(file)
    } else if let (Some(lat), Some(lon)) = (msg.lat, msg.lon) {
        Some(Input::Place { lat, lon })
    } else {
        Some(by_number(app, &live, &msg.text).await.unwrap_or(Input::Text { text: msg.text }))
    };
    if let Some(input) = input {
        // On a first contact the greeting has just been said; answer the message after it.
        events.retain(|e| !matches!(e, Event::Wait(_)));
        events.extend(runtime::turn(app, &live, input).await?);
    }
    Ok((live, events, spoke))
}

/// "Hi" needs no second answer when the bot has just said hello by itself.
async fn only_greets(app: &App, live: &Live, text: &str) -> bool {
    let state = live.state.lock().await;
    let (packs, loaded) = (app.packs(), live.loaded());
    Engine::new(&loaded.bot, &packs, runtime::clock(&loaded.bot)).greeted_already(&state, text)
}

/// Where a service has no buttons, choices are a numbered list, and people answer with a number.
async fn by_number(app: &App, live: &Live, text: &str) -> Option<Input> {
    if !live.numbered.load(Ordering::Relaxed) {
        return None;
    }
    let state = live.state.lock().await;
    let (packs, loaded) = (app.packs(), live.loaded());
    let waiting = Engine::new(&loaded.bot, &packs, runtime::clock(&loaded.bot)).waiting(&state);
    let said = openbot_core::text::places(text, waiting.choices.len()).filter(|said| said.len() == 1 || waiting.expect == "choices")?;
    let id = said.iter().map(|i| waiting.choices[*i].id.as_str()).collect::<Vec<_>>().join(",");
    Some(Input::Choice { id })
}

async fn answer(app: &App, conn: &Connection, def: &ApiDef, mut vars: Vars, msg: Incoming) -> Result<()> {
    let (live, events, spoke) = talk(app, conn, def, &mut vars, msg).await?;
    deliver(app, conn, def, &vars, &events, spoke && conn.voice, &live).await?;
    if app.channels.status().get(&conn.id).is_none_or(|s| s.state != "ok") {
        app.channels.set(app, &conn.id, "ok", "Connected");
    }
    Ok(())
}

/// Keeps what a service needs besides an address to reach someone later.
fn remember_way(app: &App, live: &Live, keep: &Value) -> Result<()> {
    if !live.contact.is_empty() && keep.as_object().is_some_and(|k| !k.is_empty()) {
        app.db().set_kv(&format!("way {}", live.contact), &keep.to_string())?;
    }
    Ok(())
}

/// Gets a recording or a file that a message only mentions.
async fn fetch_media(app: &App, conn: &Connection, def: &ApiDef, vars: &Vars, id: &str) -> Result<Vec<u8>> {
    let mut vars = with_token(app, conn, def, vars.clone()).await?;
    vars.insert("voice".into(), id.into());
    vars.insert("media".into(), id.into());
    if let Some(call) = def.calls.get("media") {
        let reply = api::call(app, call, &vars, Files::new()).await?;
        vars.insert("media".into(), api::pick(call, "url", &vars, "response", &reply));
    }
    let res = api::follow(app, api::send(app, api::prepare(def.call("download")?, &vars)?, Files::new()).await?).await?;
    api::limited(api::ok(res).await?, visitor::MAX_FILE).await
}

// ---- Sending -----------------------------------------------------------------------------------

/// A picture, recording or document, and where the public can get it.
struct Media {
    /// image, audio, video or file
    kind: &'static str,
    blob: Option<Blob>,
    url: String,
    name: String,
}

fn media(app: &App, live: &Live, src: &str) -> Result<Media> {
    let (kind, rest) = match src.split_once(':') {
        Some(("asset", r)) => ("image", r),
        Some(("audio", r)) => ("audio", r),
        Some(("video", r)) => ("video", r),
        Some(("file", r)) => ("file", r),
        _ => ("image", src),
    };
    if rest.starts_with("https://") || rest.starts_with("http://") {
        let name = rest.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("").to_string();
        return Ok(Media { kind, blob: None, url: rest.into(), name });
    }
    let row: Option<(String, Vec<u8>)> =
        app.db().get().query_row("SELECT mime, data FROM assets WHERE bot = ?1 AND id = ?2", [&live.bot, rest], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let (mime, bytes) = row.ok_or_else(|| Error::missing("That picture"))?;
    let end = mime_guess::get_mime_extensions_str(&mime).and_then(|e| e.first()).unwrap_or(&"bin");
    let name = format!("{kind}.{end}");
    let base = app.settings().public_url.clone();
    let url = if base.is_empty() { String::new() } else { format!("{base}/api/v1/bots/{}/media/{rest}", live.bot) };
    Ok(Media { kind, blob: Some(Blob { name: name.clone(), mime, bytes: bytes.into() }), url, name })
}

/// Messages on their way out. Some services take several in one request.
struct Out<'a> {
    app: &'a App,
    conn: &'a Connection,
    def: &'a ApiDef,
    list: Vec<Value>,
}

impl Out<'_> {
    async fn send(&mut self, name: &str, vars: &Vars, files: Files<'_>) -> Result<()> {
        let c = self.def.call(name)?;
        if c.collect.is_null() {
            return call(self.app, self.conn, self.def, name, vars, files).await.map(|_| ());
        }
        self.list.push(api::filled(&c.collect, vars, vec![])?);
        Ok(())
    }

    async fn flush(&mut self, vars: &Vars) -> Result<()> {
        if self.list.is_empty() {
            return Ok(());
        }
        let most = self.def.call("send")?.max.max(1);
        for (i, part) in self.list.chunks(most).enumerate() {
            let mut v = vars.clone();
            v.insert("messages".into(), part.into());
            v.insert("first".into(), (i == 0).into());
            // A reply is free where a new message may cost something, but it only works once.
            let name = if self.def.calls.get("respond").is_some_and(|c| api::applies(c, &v)) { "respond" } else { "send" };
            let done = call(self.app, self.conn, self.def, name, &v, Files::new()).await;
            if done.is_err() && name == "respond" {
                call(self.app, self.conn, self.def, "send", &v, Files::new()).await?;
            } else {
                done?;
            }
        }
        self.list.clear();
        Ok(())
    }
}

/// What a set of events comes to: messages, and what the visitor can choose from afterwards.
fn gather(events: &[Event]) -> (Vec<&Said>, Vec<Pick>, bool) {
    let mut said = Vec::new();
    let mut choices: Vec<Pick> = Vec::new();
    let mut wants_place = false;
    for e in events {
        match e {
            Event::Message(m) => said.push(m),
            Event::Wait(w) => {
                choices.clone_from(&w.choices);
                if choices.is_empty() {
                    choices = w.suggest.iter().enumerate().map(|(i, t)| Pick { id: format!("suggest:{i}"), label: t.clone(), ..Default::default() }).collect();
                }
                wants_place = w.expect == "location";
            }
            _ => {}
        }
    }
    (said, choices, wants_place)
}

fn numbered(choices: &[Pick]) -> String {
    let line = |(n, c): (usize, &Pick)| format!("\n{}. {}{}", n + 1, c.label, if c.note.is_empty() { String::new() } else { format!(" – {}", c.note) });
    choices.iter().enumerate().map(line).collect()
}

/// Sends replies on a channel, joining each question with its choices.
async fn deliver(app: &App, conn: &Connection, def: &ApiDef, vars: &Vars, events: &[Event], aloud: bool, live: &Live) -> Result<()> {
    let (said, choices, wants_place) = gather(events);
    let lang = live.lang().await;
    let offers = !choices.is_empty() && !choices[0].id.starts_with("suggest:");
    let lone;
    let said = if said.is_empty() && offers {
        lone = Said { text: app.packs().text(&lang, "retryChoice"), ..Default::default() };
        vec![&lone]
    } else {
        said
    };
    let mut out = Out { app, conn, def, list: vec![] };
    live.numbered.store(false, Ordering::Relaxed);
    let last = said.len().saturating_sub(1);
    for (i, m) in said.iter().enumerate() {
        let mut v = vars.clone();
        let mut text = markup::write(&m.text, &def.markup);
        let mut waits = i == last && !choices.is_empty();
        if !m.image.is_empty() {
            let media = media(app, live, &m.image)?;
            v.insert("fileUrl".into(), media.url.clone().into());
            v.insert("name".into(), media.name.clone().into());
            v.insert("kind".into(), media.kind.into());
            // The words go under the picture when they fit there and no buttons follow.
            let caption = if waits || !m.links.is_empty() || text.chars().count() > 900 { String::new() } else { text.clone() };
            v.insert("text".into(), caption.clone().into());
            v.insert("caption".into(), caption.clone().into());
            if send_media(&mut out, &mut v, media).await? {
                if !caption.is_empty() {
                    text.clear();
                }
            } else if let Some(url) = v.get("fileUrl").map(to_text).filter(|u| !u.is_empty()) {
                text = format!("{text}\n{url}").trim().to_string();
            }
        }
        if !m.links.is_empty() {
            v.insert("links".into(), json!(m.links));
            v.insert("text".into(), text.clone().into());
            let fits = def.calls.get("links").is_some_and(|c| (c.max == 0 || m.links.len() <= c.max) && !text.is_empty() && api::applies(c, &v));
            if fits {
                out.send("links", &v, Files::new()).await?;
                text.clear();
            } else {
                text += &m.links.iter().map(|l| format!("\n{}", markup::link(&l.label, &l.url, &def.markup))).collect::<String>();
            }
        }
        if waits {
            v.insert("menu".into(), app.packs().text(&lang, "retryChoice").into());
            v.insert("choices".into(), json!(choices));
            v.insert("text".into(), if text.trim().is_empty() && offers { v["menu"].clone() } else { text.clone().into() });
            let cards = choices.iter().any(|c| !c.image.is_empty());
            let fits = |name: &str| def.calls.get(name).is_some_and(|c| (c.max == 0 || choices.len() <= c.max) && api::applies(c, &v));
            let short = def.limit == 0 || text.chars().count() <= def.limit;
            if short && !to_text(&v["text"]).is_empty() {
                let name = if cards && fits("cards") {
                    Some("cards")
                } else if fits("choices") {
                    Some("choices")
                } else if fits("list") {
                    Some("list")
                } else {
                    None
                };
                if let Some(name) = name {
                    out.send(name, &v, Files::new()).await?;
                    text.clear();
                    waits = false;
                }
            }
            if waits && offers {
                text += &numbered(&choices);
                live.numbered.store(true, Ordering::Relaxed);
            }
        }
        if !text.trim().is_empty() {
            for piece in markup::pieces(text.trim(), def.limit) {
                v.insert("text".into(), piece.into());
                out.send("text", &v, Files::new()).await?;
            }
        }
    }
    if wants_place && def.calls.contains_key("place") {
        let mut v = vars.clone();
        v.insert("text".into(), "📍".into());
        out.send("place", &v, Files::new()).await?;
    }
    out.flush(vars).await?;
    if aloud && def.calls.contains_key("voice") {
        let all = said.iter().map(|m| m.text.as_str()).collect::<Vec<_>>().join(" ");
        let spoken = async {
            let wav = voice::speak(app, &lang, &all).await?;
            let ogg = voice::convert(&wav, &["-c:a", "libopus", "-b:a", "32k", "-ar", "48000", "-ac", "1", "-f", "ogg", "{{output}}"]).await?;
            let blob = Blob { name: "reply.ogg".into(), mime: "audio/ogg".into(), bytes: ogg.into() };
            send_file(&mut out, "voice", &mut vars.clone(), blob).await
        };
        if let Err(e) = spoken.await {
            // The text has already arrived.
            tracing::warn!("{}: voice reply: {}", conn.name, api::mask(&e.text, def, vars));
        }
    }
    Ok(())
}

/// Sends a picture, sound, video or file the way the service can. False when it can't.
async fn send_media(out: &mut Out<'_>, vars: &mut Vars, media: Media) -> Result<bool> {
    let def = out.def;
    // One request may serve all kinds.
    let Some((name, c)) = [media.kind, "attach"].into_iter().find_map(|n| def.calls.get_key_value(n)) else { return Ok(false) };
    let by_address = c.form.is_empty() && !def.calls.contains_key("upload");
    if by_address {
        if media.url.is_empty() || !api::applies(c, vars) {
            return Ok(false);
        }
        out.send(name, vars, Files::new()).await?;
        return Ok(true);
    }
    let blob = match media.blob {
        Some(b) => b,
        None => {
            // Services that want the file itself get it from the web through us.
            let url = reqwest::Url::parse(&media.url).map_err(|_| Error::bad("The picture's address isn't valid."))?;
            let res =
                api::ok(out.app.http.pick(&url).get(url).timeout(Duration::from_secs(20)).send().await.map_err(|_| Error::bad("The picture isn't reachable."))?).await?;
            let mime = res.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("application/octet-stream").split(';').next().unwrap_or("").to_string();
            Blob { name: if media.name.is_empty() { "file".into() } else { media.name }, mime, bytes: api::limited(res, 40 << 20).await?.into() }
        }
    };
    let name = name.clone();
    send_file(out, &name, vars, blob).await?;
    Ok(true)
}

/// Sends a file: directly, or by uploading it first where the service wants that.
async fn send_file(out: &mut Out<'_>, name: &str, vars: &mut Vars, blob: Blob) -> Result<()> {
    vars.insert("mime".into(), blob.mime.clone().into());
    vars.insert("name".into(), blob.name.clone().into());
    vars.insert("size".into(), blob.bytes.len().into());
    let mut files = Files::new();
    if let Some(upload) = out.def.calls.get("upload") {
        let ready = with_token(out.app, out.conn, out.def, vars.clone()).await?;
        let reply = api::call(out.app, upload, &ready, Files::from([("file", blob)])).await?;
        vars.insert("media".into(), api::pick(upload, "id", &ready, "response", &reply));
    } else {
        // Definitions call it by its kind, or just "file".
        let form = &out.def.call(name)?.form;
        let key = ["audio", "image", "video", "document", "file"].into_iter().find(|k| form.values().any(|v| *v == format!("@{k}"))).unwrap_or("file");
        files.insert(key, blob);
    }
    out.send(name, vars, files).await
}

/// Passes on replies that a visitor's own message didn't cause, such as a staff member's.
pub async fn push(app: &App, live: &Arc<Live>, events: &[Event]) -> Result<()> {
    let settings = app.settings();
    let Some(conn) = settings.connection(&live.channel).filter(|c| c.enabled) else { return Ok(()) };
    let Ok(def) = app.api(&conn.api) else { return Ok(()) };
    if def.calls.is_empty() || !events.iter().any(|e| matches!(e, Event::Message(_))) {
        return Ok(());
    }
    let mut vars = own_vars(app, &def, conn);
    // Numeric ids must go back out as numbers.
    let peer = live.peer.parse::<i64>().ok().filter(|n| n.to_string() == live.peer).map_or_else(|| Value::from(live.peer.clone()), Value::from);
    vars.insert("peer".into(), peer);
    let way = app.db().kv(&format!("way {}", live.contact)).ok().flatten().and_then(|v| serde_json::from_str(&v).ok());
    vars.insert("keep".into(), way.unwrap_or_else(|| Value::Object(Map::new())));
    let sent = deliver(app, conn, &def, &vars, events, false, live).await;
    sent.map_err(|e| {
        let text = api::mask(&e.text, &def, &vars);
        app.channels.set(app, &conn.id, "error", text.clone());
        Error { text, ..e }
    })
}

// ---- Webhooks ----------------------------------------------------------------------------------

fn hook(app: &App, id: &str) -> Result<(Connection, ApiDef)> {
    let conn = app.settings().connection(id).filter(|c| c.enabled).cloned().ok_or_else(|| Error::missing("That page"))?;
    let def = app.api(&conn.api)?;
    if def.webhook.is_none() {
        return Err(Error::missing("That page"));
    }
    Ok((conn, def))
}

/// The check a service makes when a webhook is set up.
pub async fn hook_check(State(app): State<App>, Path(id): Path<String>, Query(query): Query<HashMap<String, String>>) -> Result<Response> {
    let (conn, def) = hook(&app, &id)?;
    let src = def.webhook.as_ref().map(|w| w.challenge.clone()).unwrap_or_default();
    let reply = if src.is_empty() { Value::Null } else { api::read(&src, &api::vars(&def, &conn), vec![("query", json!(query))]) };
    if reply.is_null() {
        return Err(Error::new(StatusCode::FORBIDDEN, "The verify token doesn't match."));
    }
    app.channels.set(&app, &conn.id, "ok", "Webhook confirmed");
    Ok(to_text(&reply).into_response())
}

/// A web form or JSON as one value.
fn parse_body(headers: &HeaderMap, raw: &Bytes) -> Result<Value> {
    let kind = headers.get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("");
    if kind.starts_with("application/x-www-form-urlencoded") {
        return Ok(url::form_urlencoded::parse(raw).map(|(k, v)| (k.into_owned(), Value::from(v.into_owned()))).collect::<Map<_, _>>().into());
    }
    Ok(serde_json::from_slice(raw)?)
}

pub async fn hook_receive(State(app): State<App>, Path(id): Path<String>, headers: HeaderMap, raw: Bytes) -> Result<Response> {
    let (conn, def) = hook(&app, &id)?;
    let mut vars = own_vars(&app, &def, &conn);
    let webhook = def.webhook.clone().unwrap_or_default();
    let body = parse_body(&headers, &raw)?;
    if let Err(e) = check_sender(&app, &conn, &vars, &webhook, &headers, &raw, &body).await {
        app.channels.set(&app, &conn.id, "error", format!("{} Check the connection's keys.", e.text));
        return Err(e);
    }
    if !webhook.first.is_empty() {
        let first = api::read(&webhook.first, &vars, vec![("body", body.clone())]);
        match first {
            Value::Null => {}
            v => return Ok(written(v)),
        }
    }
    let list = items(&def, &vars, &body);
    if webhook.answer.is_null() {
        for item in list {
            receive(&app, &conn, &def, item, &body);
        }
        return Ok(written(if webhook.done.is_empty() { "ok".into() } else { webhook.done.clone().into() }));
    }
    // This service takes the reply from the answer to its own request.
    let msg = list.first().map(|i| understand(&def, &vars, i, &body)).filter(|m| !m.is_empty());
    let Some(msg) = msg else { return Ok(Json(json!({})).into_response()) };
    if !msg.id.is_empty() && !app.channels.first_time(format!("{} {}", conn.id, msg.id)) {
        return Ok(Json(json!({})).into_response());
    }
    let work = talk(&app, &conn, &def, &mut vars, msg);
    let (live, events, _) =
        tokio::time::timeout(Duration::from_secs(28), work).await.map_err(|_| Error::new(StatusCode::GATEWAY_TIMEOUT, "The bot took too long."))??;
    let (said, choices, _) = gather(&events);
    let mut texts: Vec<String> = said
        .iter()
        .map(|m| {
            let links: String = m.links.iter().map(|l| format!("\n{}", markup::link(&l.label, &l.url, &def.markup))).collect();
            format!("{}{links}", markup::write(&m.text, &def.markup)).trim().to_string()
        })
        .filter(|t| !t.is_empty())
        .collect();
    if !choices.is_empty() && !choices[0].id.starts_with("suggest:") && !truthy(&json!(webhook.answer.to_string().contains("choices"))) {
        let list = numbered(&choices);
        live.numbered.store(true, Ordering::Relaxed);
        match texts.last_mut() {
            Some(t) => t.push_str(&list),
            None => texts.push(list.trim().into()),
        }
    }
    let text = texts.join("\n\n");
    let extra = vec![("texts", json!(texts)), ("text", text.into()), ("choices", json!(choices)), ("body", body)];
    let out = api::filled(&webhook.answer, &vars, extra)?;
    app.channels.set(&app, &conn.id, "ok", "Connected");
    Ok(written(out))
}

fn written(v: Value) -> Response {
    match v {
        // Phone and SMS services read XML.
        Value::String(s) if s.trim_start().starts_with('<') => ([("content-type", "application/xml")], s).into_response(),
        Value::String(s) => s.into_response(),
        v => Json(v).into_response(),
    }
}

/// Makes sure that a request really comes from the service.
async fn check_sender(app: &App, conn: &Connection, vars: &Vars, webhook: &api::Webhook, headers: &HeaderMap, raw: &Bytes, body: &Value) -> Result<()> {
    let refuse = |text: &str| Error::new(StatusCode::UNAUTHORIZED, text.to_string());
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let all: Map<String, Value> = headers.iter().filter_map(|(k, v)| Some((k.as_str().replace('-', "_"), v.to_str().ok()?.into()))).collect();
    let extra = || {
        vec![
            ("body", body.clone()),
            ("raw", String::from_utf8_lossy(raw).into_owned().into()),
            ("header", Value::Object(all.clone())),
            ("url", hook_url(app, conn).into()),
        ]
    };
    let text = |tpl: &str| render(tpl, &openbot_core::expr::Scope { vars, extra: extra(), clock: api::clock() });
    if let Some(s) = &webhook.signature {
        let secret = text(&s.secret);
        let given = header(&s.header);
        let given = given.strip_prefix(&s.prefix).unwrap_or("");
        let what = match s.over.trim() {
            "" => raw.to_vec(),
            over => match over.strip_prefix("js:") {
                Some(_) => to_text(&api::read(over, vars, extra())).into_bytes(),
                None => text(over).into_bytes(),
            },
        };
        if secret.is_empty() || !signed(&secret, &what, given, &s.hash, &s.encoding) {
            return Err(refuse("A message arrived with a wrong signature."));
        }
    }
    if let Some(t) = &webhook.token {
        let given = if t.read.is_empty() { header(&t.header) } else { to_text(&api::read(&t.read, vars, extra())) };
        let want = text(&t.secret);
        if want.is_empty() || !same(given.strip_prefix(&t.prefix).unwrap_or(""), &want) {
            return Err(refuse("A message arrived with a wrong token."));
        }
    }
    if let Some(j) = &webhook.jwt {
        let given = header("authorization");
        let token = given.strip_prefix("Bearer ").ok_or_else(|| refuse("A message arrived without a signed token."))?;
        jwt::check(app, token, &text(&j.issuer), &text(&j.audience), &text(&j.keys)).await.map_err(|e| refuse(&e))?;
    }
    Ok(())
}

fn signed(secret: &str, body: &[u8], signature: &str, hash: &str, encoding: &str) -> bool {
    use base64::prelude::{Engine as _, BASE64_STANDARD};
    use hmac::{Hmac, Mac};
    let bytes: Option<Vec<u8>> = if encoding == "base64" {
        BASE64_STANDARD.decode(signature).ok()
    } else {
        (0..signature.len() / 2).map(|i| u8::from_str_radix(signature.get(i * 2..i * 2 + 2)?, 16).ok()).collect()
    };
    let Some(given) = bytes.filter(|b| !b.is_empty()) else { return false };
    macro_rules! verify {
        ($hash:ty) => {
            Hmac::<$hash>::new_from_slice(secret.as_bytes()).is_ok_and(|mut m| {
                m.update(body);
                m.verify_slice(&given).is_ok()
            })
        };
    }
    if hash == "sha1" {
        verify!(sha1::Sha1)
    } else {
        verify!(sha2::Sha256)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(id: &str) -> ApiDef {
        api::builtin().iter().find(|d| d.id == id).unwrap().clone()
    }

    #[test]
    fn telegram_messages_are_understood() {
        let d = def("telegram");
        let body = json!({"ok": true, "result": [
            {"update_id": 7, "message": {"from": {"first_name": "Asha", "language_code": "kn-IN"}, "chat": {"id": 42}, "text": "/start"}},
            {"update_id": 8, "callback_query": {"id": "cb", "from": {"first_name": "Asha"}, "message": {"chat": {"id": 42}}, "data": "eng"}},
            {"update_id": 9, "message": {"chat": {"id": 42}, "voice": {"file_id": "F1"}}}
        ]});
        let list = items(&d, &Vars::new(), &body);
        let m: Vec<Incoming> = list.iter().map(|i| understand(&d, &Vars::new(), i, &body)).collect();
        assert_eq!((m[0].peer.clone(), m[0].start, m[0].lang.as_str()), (json!(42), true, "kn-IN"));
        assert_eq!((m[1].choice.as_str(), m[1].reply.as_str(), m[1].start), ("eng", "cb", false));
        assert_eq!(m[2].voice, "F1");
        assert_eq!(api::read(&d.read["cursor"], &Vars::new(), vec![("item", list[2].clone())]), json!(10));
    }

    #[test]
    fn whatsapp_messages_are_understood_with_and_without_a_phone_number() {
        let d = def("whatsapp");
        let wrap = |m: Value| json!({"entry": [{"changes": [{"value": {"contacts": [{"profile": {"name": "Ravi"}}], "messages": [m]}}]}]});
        let read = |m: Value| {
            let body = wrap(m);
            let list = items(&d, &Vars::new(), &body);
            understand(&d, &Vars::new(), &list[0], &body)
        };
        let m = read(json!({"from": "919876543210", "id": "wamid.1", "type": "text", "text": {"body": "Hello"}}));
        assert_eq!((m.peer, m.text.as_str(), m.name.as_str()), (json!("919876543210"), "Hello", "Ravi"));
        let m = read(json!({"from_user_id": "IN.99", "id": "wamid.2", "type": "interactive", "interactive": {"list_reply": {"id": "bio"}}}));
        assert_eq!((m.peer, m.choice.as_str()), (json!("IN.99"), "bio"));
        // Delivery receipts are not messages.
        assert!(items(&d, &Vars::new(), &json!({"entry": [{"changes": [{"value": {"statuses": [{}]}}]}]})).is_empty());
    }

    /// Reads a message the way a definition does, with some fields filled in.
    fn read(id: &str, fields: Value, body: Value) -> Vec<Incoming> {
        let d = def(id);
        let vars = fields.as_object().unwrap().clone();
        items(&d, &vars, &body).iter().map(|i| understand(&d, &vars, i, &body)).collect()
    }

    fn one(id: &str, fields: Value, body: Value) -> Incoming {
        let mut all = read(id, fields, body);
        assert_eq!(all.len(), 1, "{id}: {all:?}");
        all.remove(0)
    }

    #[test]
    fn telegram_files_and_places() {
        let msg = |m: Value| one("telegram", json!({}), json!({"result": [{"update_id": 1, "message": m}]}));
        let m = msg(json!({"chat": {"id": 1}, "caption": "my ticket", "photo": [{"file_id": "small"}, {"file_id": "big"}]}));
        assert_eq!((m.file.as_str(), m.file_name.as_str(), m.text.as_str()), ("big", "photo.jpg", "my ticket"));
        assert_eq!(msg(json!({"chat": {"id": 1}, "document": {"file_id": "d", "file_name": "a.pdf"}})).file_name, "a.pdf");
        let m = msg(json!({"chat": {"id": 1}, "location": {"latitude": 12.97, "longitude": 77.59}}));
        assert_eq!((m.lat, m.lon, m.file.as_str()), (Some(12.97), Some(77.59), ""));
    }

    #[test]
    fn messenger_and_instagram() {
        for id in ["messenger", "instagram"] {
            let wrap = |m: Value| json!({"entry": [{"messaging": [m]}]});
            let from = json!({"id": "U1"});
            let m = one(id, json!({}), wrap(json!({"sender": from, "message": {"mid": "m1", "text": "Yes", "quick_reply": {"payload": "c1"}}})));
            assert_eq!((m.peer, m.choice.as_str(), m.id.as_str()), (json!("U1"), "c1", "m1"));
            let m = one(id, json!({}), wrap(json!({"sender": from, "postback": {"mid": "m2", "payload": "GET_STARTED"}})));
            assert_eq!((m.start, m.choice.as_str()), (true, ""));
            let m =
                one(id, json!({}), wrap(json!({"sender": from, "message": {"mid": "m3", "attachments": [{"type": "image", "payload": {"url": "https://x/p.jpg"}}]}})));
            assert_eq!((m.file.as_str(), m.voice.as_str()), ("https://x/p.jpg", ""));
            let m = one(
                id,
                json!({}),
                wrap(json!({"sender": from, "message": {"mid": "m4", "attachments": [{"type": "location", "payload": {"coordinates": {"lat": 1.5, "long": 2.5}}}]}})),
            );
            assert_eq!((m.lat, m.lon), (Some(1.5), Some(2.5)));
            assert!(read(id, json!({}), wrap(json!({"sender": from, "message": {"is_echo": true, "text": "mine"}}))).is_empty());
            assert!(read(id, json!({}), wrap(json!({"sender": from, "delivery": {}}))).is_empty());
        }
    }

    #[test]
    fn slack_threads_and_buttons() {
        let event = |e: Value| json!({"type": "events_api", "envelope_id": "E", "payload": {"event": e}});
        let m = one("slack", json!({}), event(json!({"type": "message", "channel": "D1", "user": "U1", "text": "fish &amp; chips", "ts": "1.1", "client_msg_id": "a"})));
        assert_eq!((m.peer, m.text.as_str(), m.id.as_str()), (json!("D1"), "fish & chips", "a"));
        let m = one("slack", json!({}), event(json!({"type": "app_mention", "channel": "C1", "text": "<@UBOT> hours?", "ts": "2.2"})));
        assert_eq!((m.peer, m.text.as_str()), (json!("C1:2.2"), "hours?"));
        assert!(read("slack", json!({}), event(json!({"type": "message", "bot_id": "B", "channel": "D1", "text": "mine"}))).is_empty());
        assert!(read("slack", json!({}), json!({"type": "hello"})).is_empty());
        let press = json!({"type": "interactive", "payload": {"type": "block_actions", "channel": {"id": "C1"}, "user": {"id": "U1"}, "message": {"thread_ts": "2.2"}, "actions": [{"value": "c2", "action_ts": "3.3"}]}});
        let m = one("slack", json!({}), press);
        assert_eq!((m.peer, m.choice.as_str()), (json!("C1:2.2"), "c2"));
    }

    #[test]
    fn discord_answers_when_it_is_asked() {
        let say = |d: Value| json!({"op": 0, "t": "MESSAGE_CREATE", "s": 5, "d": d});
        let me = json!({"me": "99"});
        let m =
            one("discord", me.clone(), say(json!({"id": "1", "channel_id": "c", "author": {"id": "7", "username": "asha", "global_name": "Asha"}, "content": "hello"})));
        assert_eq!((m.peer, m.name.as_str(), m.keep), (json!("c"), "Asha", Value::Null));
        let in_server =
            |mentions: Value| say(json!({"id": "1", "guild_id": "g", "channel_id": "c", "author": {"username": "asha"}, "content": "<@99> hello", "mentions": mentions}));
        assert_eq!(one("discord", me.clone(), in_server(json!([{"id": "99"}]))).text, "hello");
        assert!(read("discord", me.clone(), in_server(json!([]))).is_empty());
        assert!(read("discord", me.clone(), say(json!({"author": {"bot": true}, "channel_id": "c", "content": "x"}))).is_empty());
        let m = one(
            "discord",
            me,
            json!({"t": "INTERACTION_CREATE", "d": {"id": "i", "token": "tok", "type": 3, "channel_id": "c", "locale": "hi", "user": {"username": "asha"}, "data": {"custom_id": "c1"}}}),
        );
        assert_eq!((m.choice.as_str(), m.lang.as_str(), m.keep["token"].as_str()), ("c1", "hi", Some("tok")));
    }

    #[test]
    fn teams_and_google_chat() {
        let m = one(
            "teams",
            json!({}),
            json!({"type": "message", "id": "1", "serviceUrl": "https://smba.example/in/", "from": {"name": "Asha"}, "conversation": {"id": "conv"}, "text": "<at>Guide</at> hours?", "locale": "en-IN"}),
        );
        assert_eq!((m.text.as_str(), m.keep, m.peer), ("hours?", json!({"service": "https://smba.example/in"}), json!("conv")));
        assert_eq!(one("teams", json!({}), json!({"type": "message", "conversation": {"id": "c"}, "value": {"choice": "c1"}})).choice, "c1");
        assert!(read("teams", json!({}), json!({"type": "typing"})).is_empty());
        let old = json!({"type": "MESSAGE", "space": {"name": "spaces/A"}, "user": {"name": "users/1", "displayName": "Asha"}, "message": {"name": "m/1", "text": "@Guide hours?", "argumentText": " hours?"}});
        let m = one("google-chat", json!({}), old);
        assert_eq!((m.peer, m.text.as_str(), m.name.as_str()), (json!("spaces/A/users/1"), "hours?", "Asha"));
        let new = json!({"chat": {"user": {"name": "users/2", "displayName": "Ravi"}, "messagePayload": {"space": {"name": "spaces/B"}, "message": {"name": "m/2", "text": "hi"}}}});
        assert_eq!(one("google-chat", json!({}), new.clone()).peer, json!("spaces/B/users/2"));
        let answer = def("google-chat").webhook.unwrap().answer;
        let say = |body: Value| api::filled(&answer, &Vars::new(), vec![("text", "Hello".into()), ("body", body)]).unwrap();
        assert_eq!(say(json!({"type": "MESSAGE"})), json!({"text": "Hello"}));
        assert_eq!(say(new)["hostAppDataAction"]["chatDataAction"]["createMessageAction"]["message"]["text"], "Hello");
    }

    #[test]
    fn line_and_viber() {
        let all = read(
            "line",
            json!({}),
            json!({"events": [
                {"type": "message", "webhookEventId": "1", "replyToken": "r", "source": {"type": "user", "userId": "U"}, "message": {"id": "9", "type": "text", "text": "hi"}},
                {"type": "postback", "source": {"type": "group", "groupId": "G", "userId": "U"}, "postback": {"data": "c1"}},
                {"type": "message", "source": {"userId": "U"}, "message": {"id": "77", "type": "audio"}},
                {"type": "unfollow", "source": {"userId": "U"}}]}),
        );
        assert_eq!(all.len(), 3);
        assert_eq!((all[0].text.as_str(), all[0].reply.as_str()), ("hi", "r"));
        assert_eq!((all[1].peer.clone(), all[1].choice.as_str()), (json!("G"), "c1"));
        assert_eq!((all[2].voice.as_str(), all[2].file.as_str()), ("77", ""));
        let say = |t: &str| {
            one("viber", json!({}), json!({"event": "message", "message_token": 1, "sender": {"id": "V", "name": "Asha"}, "message": {"type": "text", "text": t}}))
        };
        assert_eq!((say("hi").text.as_str(), say("hi").choice.as_str()), ("hi", ""));
        assert_eq!((say("choice:c1").text.as_str(), say("choice:c1").choice.as_str()), ("", "c1"));
        assert!(one("viber", json!({}), json!({"event": "conversation_started", "user": {"id": "V", "name": "Asha"}})).start);
    }

    #[test]
    fn matrix_skips_what_was_said_before_it_came() {
        let body = json!({"next_batch": "s2", "rooms": {"invite": {"!new:x": {}}, "join": {"!a:x": {"timeline": {"events": [
            {"type": "m.room.message", "event_id": "$1", "sender": "@asha:x", "content": {"msgtype": "m.text", "body": "hello"}},
            {"type": "m.room.message", "event_id": "$2", "sender": "@bot:x", "content": {"msgtype": "m.text", "body": "mine"}},
            {"type": "m.room.message", "event_id": "$3", "sender": "@asha:x", "content": {"msgtype": "m.image", "body": "photo.png", "url": "mxc://x/abc"}},
            {"type": "m.room.message", "event_id": "$4", "sender": "@asha:x", "content": {"msgtype": "m.location", "body": "here", "geo_uri": "geo:12.5,77.5;u=10"}},
            {"type": "m.room.member", "sender": "@asha:x"}]}}}}});
        assert!(read("matrix", json!({"user": "@bot:x", "cursor": 0}), body.clone()).is_empty());
        let all = read("matrix", json!({"user": "@bot:x", "cursor": "s1"}), body.clone());
        assert_eq!(all.len(), 3);
        assert_eq!((all[0].peer.clone(), all[0].name.as_str(), all[0].text.as_str()), (json!("!a:x"), "asha", "hello"));
        assert_eq!((all[1].file.as_str(), all[1].file_name.as_str(), all[1].text.as_str()), ("mxc://x/abc", "photo.png", ""));
        assert_eq!((all[2].lat, all[2].lon), (Some(12.5), Some(77.5)));
        let d = def("matrix");
        assert_eq!(api::read(&d.read["joins"], &Vars::new(), vec![("body", body.clone())]), json!(["!new:x"]));
        assert_eq!(api::read(&d.read["cursor"], &Vars::new(), vec![("body", body)]), json!("s2"));
        let vars = json!({"url": "https://x", "token": "t", "cursor": 0}).as_object().unwrap().clone();
        assert_eq!(api::prepare(d.call("poll").unwrap(), &vars).unwrap().url, "https://x/_matrix/client/v3/sync?timeout=25000");
        let vars = json!({"url": "https://x", "token": "t", "cursor": "s1_2", "peer": "!a:x", "text": "hi", "media": "mxc://x/abc"}).as_object().unwrap().clone();
        assert_eq!(api::prepare(d.call("poll").unwrap(), &vars).unwrap().url, "https://x/_matrix/client/v3/sync?timeout=25000&since=s1_2");
        assert!(api::prepare(d.call("text").unwrap(), &vars).unwrap().url.starts_with("https://x/_matrix/client/v3/rooms/%21a%3Ax/send/m.room.message/"));
        assert_eq!(api::prepare(d.call("download").unwrap(), &vars).unwrap().url, "https://x/_matrix/client/v1/media/download/x/abc");
    }

    #[test]
    fn team_chat_servers() {
        let post = |kind: &str, mentions: &str, text: &str| {
            let post = json!({"id": "p", "user_id": "u", "channel_id": "c", "root_id": "", "message": text, "type": ""}).to_string();
            json!({"event": "posted", "data": {"post": post, "channel_type": kind, "mentions": mentions, "sender_name": "@asha"}})
        };
        let me = json!({"me": "bot"});
        assert_eq!(one("mattermost", me.clone(), post("D", "", "hello")).peer, json!("c"));
        let m = one("mattermost", me.clone(), post("O", "[\"bot\"]", "@guide hello"));
        assert_eq!((m.peer, m.text.as_str(), m.name.as_str()), (json!("c:p"), "hello", "asha"));
        assert!(read("mattermost", me, post("O", "", "hello all")).is_empty());
        let m = one(
            "rocketchat",
            json!({}),
            json!({"token": "t", "channel_id": "R", "user_id": "U", "user_name": "asha", "message_id": "1", "text": "!guide hours", "trigger_word": "!guide"}),
        );
        assert_eq!((m.peer, m.text.as_str()), (json!("R/U"), "hours"));
        let m = one(
            "zulip",
            json!({}),
            json!({"token": "t", "data": "@**Guide** hours", "message": {"id": 5, "sender_id": 7, "sender_full_name": "Asha", "stream_id": 3, "subject": "visit"}}),
        );
        assert_eq!((m.peer, m.text.as_str()), (json!("3/visit/7"), "hours"));
        let said = json!({"message": "{mention-call1} hours", "parameters": {}}).to_string();
        let m = one(
            "nextcloud-talk",
            json!({}),
            json!({"type": "Create", "actor": {"type": "Person", "name": "Asha"}, "object": {"id": "5", "name": "message", "content": said}, "target": {"id": "room"}}),
        );
        assert_eq!((m.peer, m.text.as_str()), (json!("room"), "hours"));
    }

    #[test]
    fn phones_and_signal() {
        let m = one(
            "signal",
            json!({}),
            json!([{"envelope": {"sourceNumber": "+911", "sourceName": "Asha", "timestamp": 5, "dataMessage": {"message": "hi", "attachments": [{"id": "v.aac", "contentType": "audio/aac"}]}}}, {"envelope": {"typingMessage": {}}}]),
        );
        assert_eq!((m.peer, m.voice.as_str(), m.file.as_str(), m.id.as_str()), (json!("+911"), "v.aac", "", "5"));
        let m = one(
            "twilio",
            json!({}),
            json!({"From": "whatsapp:+911", "Body": "hi", "MessageSid": "S", "MediaUrl0": "https://x/m", "MediaContentType0": "image/jpeg", "Latitude": "12.5", "Longitude": "77.5"}),
        );
        assert_eq!((m.peer, m.file.as_str(), m.voice.as_str(), m.lat), (json!("whatsapp:+911"), "https://x/m", "", Some(12.5)));
        let m = one("android-sms", json!({}), json!({"event": "sms:received", "payload": {"messageId": "a", "message": "hi", "sender": "+911", "simNumber": 1}}));
        assert_eq!((m.peer, m.text.as_str()), (json!("+911"), "hi"));
        // The rule of the service: the address, then every field in order of its name.
        let over = def("twilio").webhook.unwrap().signature.unwrap().over;
        let what = api::read(&over, &Vars::new(), vec![("url", "https://x/hook".into()), ("body", json!({"To": "2", "From": "1"}))]);
        assert_eq!(what, json!("https://x/hookFrom1To2"));
    }

    #[test]
    fn every_service_can_say_something() {
        let choices = json!([{"id": "a", "label": "A label that is quite long indeed", "note": "with a note"}, {"id": "b", "label": "B", "note": ""}]);
        for d in api::builtin().iter().filter(|d| d.kind == "channel" && !d.calls.is_empty()) {
            let mut vars: Vars =
                d.fields.iter().map(|f| (f.key.clone(), if f.value.is_empty() { "https://field.example".into() } else { f.value.clone().into() })).collect();
            for (k, v) in json!({"peer": "peer:1", "text": "Hello", "choices": choices, "menu": "Options", "links": [{"label": "Map", "url": "https://x.org"}], "messages": [{}], "keep": {"service": "https://s"}, "accessToken": "tok",
                "fileUrl": "https://x.org/p.jpg", "name": "p.jpg", "caption": "", "kind": "image", "media": "https://x.org/m", "mime": "image/jpeg", "size": 5, "hookUrl": "https://h/hook", "first": true, "reply": "r", "cursor": 1, "join": "j", "lang": "en"}).as_object().unwrap() {
                vars.insert(k.clone(), v.clone());
            }
            for (name, call) in &d.calls {
                if !call.collect.is_null() {
                    let one = api::filled(&call.collect, &vars, vec![]).unwrap_or_else(|e| panic!("{} {name}: {e}", d.id));
                    assert!(one.is_object());
                    continue;
                }
                let r = api::prepare(call, &vars).unwrap_or_else(|e| panic!("{} {name}: {e}", d.id));
                assert!(reqwest::Url::parse(&r.url).is_ok(), "{} {name}: {}", d.id, r.url);
                if name == "choices" {
                    let body = r.body.to_string();
                    assert!(body.contains("\"a\"") || body.contains("choice:a"), "{}: {body}", d.id);
                }
                if name == "text" {
                    assert!(r.body.to_string().contains("Hello"), "{}: {}", d.id, r.body);
                }
            }
        }
    }

    #[test]
    fn translation_services() {
        let d = def("bhashini");
        let reply = json!({"pipelineResponseConfig": [{"taskType": "translation", "config": [{"serviceId": "S"}]}], "pipelineInferenceAPIEndPoint": {"callbackUrl": "https://c", "inferenceApiKey": {"name": "Authorization", "value": "K"}}});
        let token = api::pick(d.call("token").unwrap(), "token", &Vars::new(), "response", &reply);
        assert_eq!(token, json!({"url": "https://c", "key": "K", "service": "S"}));
        let mut vars = json!({"from": "en", "to": "kn", "texts": ["One", "Two"]}).as_object().unwrap().clone();
        vars.insert("accessToken".into(), token);
        let r = api::prepare(d.call("translate").unwrap(), &vars).unwrap();
        assert_eq!((r.url.as_str(), r.body["inputData"]["input"].clone()), ("https://c", json!([{"source": "One"}, {"source": "Two"}])));
        let said = json!({"pipelineResponse": [{"taskType": "translation", "output": [{"source": "One", "target": "ಒಂದು"}, {"source": "Two", "target": "ಎರಡು"}]}]});
        assert_eq!(api::pick(d.call("translate").unwrap(), "texts", &vars, "response", &said), json!(["ಒಂದು", "ಎರಡು"]));
        let said = json!({"data": {"translations": [{"translatedText": "ಒಂದು"}]}});
        assert_eq!(api::pick(def("google-translate").call("translate").unwrap(), "texts", &vars, "response", &said), json!(["ಒಂದು"]));
    }

    #[test]
    fn signatures() {
        // From RFC 4231, test case 2.
        let good = "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843";
        let check = |body: &[u8], s: &str| signed("Jefe", body, s, "", "");
        assert!(check(b"what do ya want for nothing?", good));
        assert!(!check(b"what do ya want for nothing!", good));
        assert!(!check(b"x", "") && !check(b"x", "zz") && !check(b"x", "é"));
        // From RFC 2202, test case 2, written as Twilio does.
        assert!(signed("Jefe", b"what do ya want for nothing?", "7/zfauXrL6LSdBbV8YTfnCWafHk=", "sha1", "base64"));
    }

    #[test]
    fn command_lines() {
        assert_eq!(split_command(r#"whisper-server -m "/my models/a.bin" --port 8178 ''"#), ["whisper-server", "-m", "/my models/a.bin", "--port", "8178", ""]);
        assert_eq!(split_command(r"C:\tools\piper.exe -m x"), [r"C:\tools\piper.exe", "-m", "x"]);
    }
}
