//! What visitors can reach: starting a conversation, writing, speaking and sending files.

use crate::app::App;
use crate::auth::{digest, identify, random_id, ClientIp, Role};
use crate::db::now;
use crate::error::{Error, Result};
use crate::improve::{self, Trouble};
use crate::runtime::{self, create, find, load, load_live, turn, turn_and_push, Live, New, Note};
use crate::stats::{self, Tally};
use crate::{hooks, voice};
use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::sse::{Event as Sse, KeepAlive, Sse as SseStream};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_util::{SinkExt, StreamExt};
use openbot_core::{Bot, Engine, Event, Input};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::IpAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;

pub const MAX_FILE: usize = 20 << 20;

/// Everything a chat window needs to draw itself.
pub fn config(app: &App, id: &str, draft: bool) -> Result<Value> {
    let loaded = load(app, id, draft)?;
    let packs = app.packs();
    let bot = &loaded.bot;
    let keys: Vec<&String> = packs.get("en").strings.keys().collect();
    let languages: Vec<Value> = runtime::tongues(bot, &packs)
        .into_iter()
        .map(|code| {
            let p = packs.get(code);
            let own = p.code == *code || code.starts_with(&p.code);
            let strings: serde_json::Map<String, Value> = keys.iter().map(|k| (k.to_string(), packs.text(code, k).into())).collect();
            json!({
                "code": code, "native": if own { p.native.clone() } else { code.to_string() }, "name": if own { p.name.clone() } else { code.to_string() },
                "rtl": own && p.rtl, "strings": strings, "translated": !bot.languages.iter().any(|l| l == code),
                "listen": bot.look.listen && voice::choose(app, "stt", code).is_some(), "speak": voice::choose(app, "tts", code).is_some(),
            })
        })
        .collect();
    Ok(json!({
        "id": id, "name": bot.name, "description": bot.description, "defaultLanguage": bot.default_language, "languages": languages,
        "look": bot.look, "kiosk": bot.kiosk,
    }))
}

/// How the chat button on another website looks: little enough to fetch with every page.
pub fn button(bot: &Bot) -> Value {
    let l = &bot.look;
    json!({ "accent": l.accent, "theme": l.theme, "side": l.side, "corners": l.corners, "launcher": l.launcher, "invite": l.invite, "inviteAfter": l.invite_after, "lang": bot.default_language })
}

pub async fn button_look(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>) -> Result<Response> {
    let live = load_live(&app, &id)?;
    let mut res = with_cors(&app, &headers, &id, Json(button(&live.bot)));
    res.headers_mut().insert(header::CACHE_CONTROL, "public, max-age=300".parse().expect("static"));
    Ok(res)
}

fn cors(app: &App, headers: &HeaderMap, bot: &str) -> Option<String> {
    let origin = headers.get(header::ORIGIN)?.to_str().ok()?.to_string();
    let sites = load_live(app, bot).ok()?.bot.access.sites.clone();
    (sites.is_empty() || sites.iter().any(|s| s.trim_end_matches('/').eq_ignore_ascii_case(&origin))).then_some(origin)
}

fn with_cors(app: &App, headers: &HeaderMap, bot: &str, res: impl IntoResponse) -> Response {
    let mut res = res.into_response();
    if let Some(v) = cors(app, headers, bot).and_then(|o| o.parse().ok()) {
        res.headers_mut().insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, v);
        res.headers_mut().insert(header::VARY, "Origin".parse().expect("static"));
    }
    res
}

/// Answers a browser's check before it sends a request from another website.
pub async fn preflight() -> Response {
    let allow = [
        (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
        (header::ACCESS_CONTROL_ALLOW_METHODS, "GET, POST"),
        (header::ACCESS_CONTROL_ALLOW_HEADERS, "content-type, accept"),
        (header::ACCESS_CONTROL_MAX_AGE, "86400"),
    ];
    (StatusCode::NO_CONTENT, allow).into_response()
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Which {
    draft: bool,
}

fn may_draft(app: &App, headers: &HeaderMap, draft: bool) -> Result<bool> {
    if draft && identify(app, headers).is_none_or(|u| u.role < Role::Editor) {
        return Err(Error::new(StatusCode::UNAUTHORIZED, "Sign in to test a bot that isn't published."));
    }
    Ok(draft)
}

pub async fn bots_live(State(app): State<App>) -> Result<Json<Value>> {
    let list: Vec<Value> = app
        .live_bots()
        .iter()
        .filter_map(|id| load_live(&app, id).ok().map(|l| json!({ "id": id, "name": l.bot.name, "description": l.bot.description, "languages": l.bot.languages })))
        .collect();
    Ok(Json(json!(list)))
}

pub async fn bot_config(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>, Query(q): Query<Which>) -> Result<Response> {
    let draft = may_draft(&app, &headers, q.draft)?;
    Ok(with_cors(&app, &headers, &id, Json(config(&app, &id, draft)?)))
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Begin {
    lang: String,
    vars: serde_json::Map<String, Value>,
    draft: bool,
    channel: String,
    /// Wait for the client to connect before the bot speaks.
    quiet: bool,
    /// Who this is: the token an earlier conversation returned, or, from callers with an API key, an id
    /// of their own.
    visitor: String,
    name: String,
    /// For authors: talk to this agent alone.
    agent: String,
}

pub async fn begin(State(app): State<App>, ClientIp(ip): ClientIp, headers: HeaderMap, Path(id): Path<String>, body: Option<Json<Begin>>) -> Result<Response> {
    let body = body.map(|b| b.0).unwrap_or_default();
    app.hub.allow(&app, ip, "start", 20)?;
    let draft = may_draft(&app, &headers, body.draft)?;
    let channel = match body.channel.as_str() {
        "kiosk" | "widget" | "page" | "test" => body.channel.as_str(),
        _ => "api",
    };
    let ours = body.visitor.len() == 64 && body.visitor.bytes().all(|b| b.is_ascii_hexdigit());
    let trusted = !body.visitor.is_empty() && !ours && identify(&app, &headers).is_some_and(|u| u.role >= Role::Operator);
    let loaded = load(&app, &id, draft)?;
    let mut token = String::new();
    // Nobody can claim to be someone else: without a key, only a token we made ourselves counts.
    let peer: String = if trusted {
        body.visitor.chars().take(120).collect()
    } else if loaded.remembers && loaded.bot.look.remember && ["page", "widget"].contains(&channel) {
        token = if ours { body.visitor } else { random_id() + &random_id() };
        format!("web {}", &digest(&token)[..32])
    } else {
        String::new()
    };
    let name: String = body.name.chars().take(80).collect();
    let mut vars = body.vars;
    // Those names are ours.
    vars.retain(|k, _| !k.starts_with('#'));
    if draft && !body.agent.is_empty() {
        vars.insert(crate::runs::ALONE.into(), json!({ "agent": body.agent, "task": "" }));
    }
    let live = create(&app, New { bot: &id, draft, lang: &body.lang, channel, peer: &peer, name: &name, vars })?;
    let events = if body.quiet { vec![] } else { turn(&app, &live, Input::Start).await? };
    let mut out = reply(&live, &events);
    if !token.is_empty() {
        out["visitor"] = token.into();
    }
    Ok(with_cors(&app, &headers, &id, Json(out)))
}

fn reply(live: &Live, events: &[Event]) -> Value {
    let texts: Vec<&str> = events
        .iter()
        .filter_map(|e| match e {
            Event::Message(m) if !m.text.is_empty() => Some(m.text.as_str()),
            _ => None,
        })
        .collect();
    let events: Vec<&Event> = events.iter().filter(|e| live.draft || e.public()).collect();
    json!({ "session": live.id, "reply": texts.join("\n"), "events": events })
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum Say {
    Choice { choice: String },
    Lang { lang: String },
    Place { lat: f64, lon: f64 },
    Text { text: String },
}

impl Say {
    fn input(self) -> Input {
        match self {
            Say::Text { text } => Input::Text { text },
            Say::Choice { choice } => Input::Choice { id: choice },
            Say::Lang { lang } => Input::Lang { lang },
            Say::Place { lat, lon } => Input::Place { lat, lon },
        }
    }
}

fn streams(headers: &HeaderMap) -> bool {
    headers.get(header::ACCEPT).is_some_and(|a| a.as_bytes().starts_with(b"text/event-stream"))
}

/// One message. Asks for `text/event-stream` get the reply as it is written.
pub async fn message(State(app): State<App>, ClientIp(ip): ClientIp, headers: HeaderMap, Path(id): Path<String>, Json(body): Json<Say>) -> Result<Response> {
    app.hub.allow(&app, ip, "message", 60)?;
    let live = find(&app, &id)?;
    let input = body.input();
    let bot = live.bot.clone();
    if !streams(&headers) {
        let events = turn(&app, &live, input).await?;
        return Ok(with_cors(&app, &headers, &bot, Json(reply(&live, &events))));
    }
    let mut rx = live.listen();
    let (app2, live2) = (app.clone(), live.clone());
    let mut run = tokio::spawn(async move { turn(&app2, &live2, input).await.map(|_| ()) });
    let (tx, stream) = tokio::sync::mpsc::channel::<Result<Sse, std::convert::Infallible>>(64);
    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                item = rx.recv() => match item {
                    Ok(text) => {
                        let last = &*text == "{\"t\":\"idle\"}";
                        if tx.send(Ok(Sse::default().data(&*text))).await.is_err() || last {
                            return;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => return,
                },
                r = &mut run => if let Ok(Err(e)) = r {
                    let _ = tx.send(Ok(Sse::default().data(json!({ "t": "error", "text": e.text }).to_string()))).await;
                    return;
                },
            }
        }
    });
    let body = SseStream::new(futures_util::stream::unfold(stream, |mut s| async { s.recv().await.map(|i| (i, s)) })).keep_alive(KeepAlive::default());
    Ok(with_cors(&app, &headers, &bot, body))
}

/// A spoken message: a WAV file in, the transcript and the replies out.
pub async fn audio(State(app): State<App>, ClientIp(ip): ClientIp, headers: HeaderMap, Path(id): Path<String>, body: Bytes) -> Result<Response> {
    app.hub.allow(&app, ip, "audio", 30)?;
    let live = find(&app, &id)?;
    let text = voice::listen(&app, &live.lang().await, &body).await?;
    let events = if text.is_empty() { vec![] } else { turn(&app, &live, Input::Spoken { text: text.clone() }).await? };
    let mut out = reply(&live, &events);
    out["heard"] = text.into();
    Ok(with_cors(&app, &headers, &live.bot, Json(out)))
}

#[derive(Deserialize)]
pub struct Named {
    name: String,
}

/// A picture or document from the visitor. The body is the file itself.
pub async fn upload(State(app): State<App>, ClientIp(ip): ClientIp, headers: HeaderMap, Path(id): Path<String>, Query(q): Query<Named>, body: Bytes) -> Result<Response> {
    app.hub.allow(&app, ip, "file", 10)?;
    let live = find(&app, &id)?;
    let input = keep_file(&app, &live, &q.name, &body)?;
    let events = turn_and_push(&app, &live, input).await?;
    Ok(with_cors(&app, &headers, &live.bot, Json(reply(&live, &events))))
}

/// Stores a file someone sent, and makes it the next input.
pub fn keep_file(app: &App, live: &Live, name: &str, body: &Bytes) -> Result<Input> {
    if body.is_empty() || body.len() > MAX_FILE {
        return Err(Error::bad("Send a file of up to 20 MB."));
    }
    let name: String = name.rsplit(['/', '\\']).next().unwrap_or("").chars().filter(|c| !c.is_control()).take(120).collect();
    let name = if name.trim().is_empty() { "file".to_string() } else { name };
    let mime = kind_of(body, &name);
    let id = random_id() + &random_id();
    app.db().get().execute("INSERT INTO files VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)", params![id, live.id, name, mime, body.len() as i64, now(), body.to_vec()])?;
    Ok(Input::File { url: format!("/api/v1/files/{id}"), name, mime, size: body.len() as u64 })
}

/// What a file is, going by its contents. The name only counts for kinds that can't do harm.
pub fn kind_of(b: &[u8], name: &str) -> String {
    let at = |i: usize, s: &[u8]| b.len() >= i + s.len() && &b[i..i + s.len()] == s;
    let kind = if at(0, b"\x89PNG") {
        "image/png"
    } else if at(0, b"\xFF\xD8\xFF") {
        "image/jpeg"
    } else if at(0, b"RIFF") && at(8, b"WEBP") {
        "image/webp"
    } else if at(0, b"GIF8") {
        "image/gif"
    } else if at(0, b"RIFF") && at(8, b"WAVE") {
        "audio/wav"
    } else if at(0, b"OggS") {
        if name.to_lowercase().ends_with(".ogv") {
            "video/ogg"
        } else {
            "audio/ogg"
        }
    } else if at(0, b"ID3") || (b.len() > 2 && b[0] == 0xFF && b[1] & 0xE6 == 0xE2) {
        "audio/mpeg"
    } else if at(0, b"fLaC") {
        "audio/flac"
    } else if at(4, b"ftypM4A") {
        "audio/mp4"
    } else if at(4, b"ftyp") {
        "video/mp4"
    } else if at(0, b"\x1A\x45\xDF\xA3") {
        "video/webm"
    } else if at(0, b"%PDF") {
        "application/pdf"
    } else if at(0, b"glTF") {
        "model/gltf-binary"
    } else {
        let end = name.rsplit('.').next().unwrap_or("").to_lowercase();
        return match end.as_str() {
            "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp" | "zip" | "csv" | "txt" => mime_guess::from_ext(&end).first_or_octet_stream().to_string(),
            _ => "application/octet-stream".into(),
        };
    };
    kind.into()
}

/// Whether a browser may show this kind itself, rather than saving it.
pub fn shows(mime: &str) -> bool {
    (mime.starts_with("image/") && mime != "image/svg+xml") || mime.starts_with("audio/") || mime.starts_with("video/") || mime == "model/gltf-binary"
}

/// Sends stored bytes, answering requests for a part, which players need for sound and video.
pub fn serve_bytes(headers: &HeaderMap, mime: &str, name: &str, data: Vec<u8>, cache: &'static str) -> Response {
    let place = if shows(mime) { "inline" } else { "attachment" };
    let clean: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "._- ".contains(c) { c } else { '_' }).collect();
    let total = data.len();
    let span =
        headers.get(header::RANGE).and_then(|v| v.to_str().ok()?.strip_prefix("bytes=")?.split_once('-').map(|(a, b)| (a.trim().to_string(), b.trim().to_string())));
    let span = span.and_then(|(a, b)| match (a.parse::<usize>(), b.parse::<usize>()) {
        (Ok(a), Ok(b)) => Some((a, b.min(total.saturating_sub(1)))),
        (Ok(a), _) => Some((a, total.saturating_sub(1))),
        (_, Ok(last)) => Some((total.saturating_sub(last), total.saturating_sub(1))),
        _ => None,
    });
    let mut res = match span.filter(|(a, b)| a <= b && *a < total) {
        Some((a, b)) => (StatusCode::PARTIAL_CONTENT, [(header::CONTENT_RANGE, format!("bytes {a}-{b}/{total}"))], data[a..=b].to_vec()).into_response(),
        None => data.into_response(),
    };
    let h = res.headers_mut();
    let mut put = |k, v: String| v.parse().map(|v| h.insert(k, v));
    let _ = put(header::CONTENT_TYPE, mime.into());
    let _ = put(header::CONTENT_DISPOSITION, format!("{place}; filename=\"{clean}\""));
    let _ = put(header::CACHE_CONTROL, cache.into());
    let _ = put(header::ACCEPT_RANGES, "bytes".into());
    // Whatever is inside, it can't run anything here.
    let _ = put(header::CONTENT_SECURITY_POLICY, "default-src 'none'; sandbox".into());
    let _ = put(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*".into());
    res
}

/// A file from a conversation. Its long id is the key to it.
pub async fn file(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>) -> Result<Response> {
    let row: Option<(String, String, Vec<u8>)> =
        app.db().get().query_row("SELECT name, mime, data FROM files WHERE id = ?1", [&id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
    let (name, mime, data) = row.ok_or_else(|| Error::missing("That file"))?;
    Ok(serve_bytes(&headers, &mime, &name, data, "private, max-age=3600"))
}

#[derive(Deserialize)]
pub struct Speak {
    text: String,
    #[serde(default)]
    lang: String,
}

/// Reads a sentence aloud in the conversation's language.
pub async fn speech(State(app): State<App>, ClientIp(ip): ClientIp, headers: HeaderMap, Path(id): Path<String>, Json(body): Json<Speak>) -> Result<Response> {
    app.hub.allow(&app, ip, "speech", 120)?;
    let live = find(&app, &id)?;
    let known = {
        let packs = app.packs();
        let loaded = live.loaded();
        let known = runtime::tongues(&loaded.bot, &packs).contains(&body.lang.as_str());
        known
    };
    // Speech may be asked for while a reply is still being written, so don't wait for the conversation.
    let lang = if known { body.lang } else { live.lang().await };
    let text: String = body.text.chars().take(1500).collect();
    let wav = voice::speak(&app, &lang, &text).await?;
    Ok(with_cors(&app, &headers, &live.bot, ([(header::CONTENT_TYPE, "audio/wav")], wav)))
}

#[derive(Deserialize)]
pub struct Rate {
    /// The reply's id.
    id: String,
    up: bool,
}

fn rate(app: &App, live: &Live, body: &Rate) -> Result<()> {
    let db = app.db();
    let found: Option<(i64, String, i64)> = db
        .get()
        .query_row("SELECT n, text, rating FROM messages WHERE session = ?1 AND mid = ?2 AND role = 'bot' ORDER BY n DESC LIMIT 1", [&live.id, &body.id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    let (n, answer, before) = found.ok_or_else(|| Error::missing("That reply"))?;
    let rating = if body.up { 1 } else { -1 };
    if before == rating {
        return Ok(());
    }
    db.get().execute("UPDATE messages SET rating = ?1 WHERE n = ?2", params![rating, n])?;
    if live.draft || before != 0 {
        return Ok(());
    }
    let question: Option<String> = db
        .get()
        .query_row("SELECT text FROM messages WHERE session = ?1 AND n < ?2 AND role = 'user' ORDER BY n DESC LIMIT 1", params![live.id, n], |r| r.get(0))
        .optional()?;
    let mut tally = Tally::default();
    tally.add("rating", if body.up { "up" } else { "down" });
    stats::save(app, &live.bot, &tally);
    let question = question.unwrap_or_default();
    if !body.up {
        let lang: String = db.get().query_row("SELECT lang FROM sessions WHERE id = ?1", [&live.id], |r| r.get(0))?;
        improve::miss(app, &live.bot, Trouble { kind: "unhelpful", node: "", text: &question, lang: &lang, best: "", score: 0.0, answer: &answer, session: &live.id });
    }
    hooks::tell(app, "rating", &live.bot, json!({ "session": live.id, "up": body.up, "question": question, "answer": answer }));
    Ok(())
}

/// Whether an answer helped.
pub async fn rating(State(app): State<App>, ClientIp(ip): ClientIp, headers: HeaderMap, Path(id): Path<String>, Json(body): Json<Rate>) -> Result<Response> {
    app.hub.allow(&app, ip, "message", 60)?;
    let live = find(&app, &id)?;
    rate(&app, &live, &body)?;
    Ok(with_cors(&app, &headers, &live.bot, Json(json!({ "ok": true }))))
}

/// The messages of a conversation. Staff also see notes and what translated messages meant.
pub fn transcript(app: &App, id: &str, staff: bool) -> Result<Vec<Value>> {
    let db = app.db();
    let db = db.get();
    let mut q = db.prepare(
        "SELECT n, at, role, text, event, mid, rating FROM (SELECT * FROM messages WHERE session = ?1 AND (?2 OR role NOT IN ('note', 'work')) ORDER BY n DESC LIMIT 400) ORDER BY n",
    )?;
    let rows = q.query_map(params![id, staff], |r| {
        let extra: String = r.get(4)?;
        let mut v = serde_json::from_str::<Value>(&extra).unwrap_or_else(|_| json!({}));
        if !staff {
            v.as_object_mut().map(|o| (o.remove("meant"), o.remove("who")));
        }
        let mid: String = r.get(5)?;
        v["t"] = "message".into();
        v["id"] = if mid.is_empty() { format!("h{}", r.get::<_, i64>(0)?) } else { mid }.into();
        v["at"] = r.get::<_, i64>(1)?.into();
        v["role"] = r.get::<_, String>(2)?.into();
        v["text"] = r.get::<_, String>(3)?.into();
        let rating: i64 = r.get(6)?;
        if rating != 0 {
            v["rating"] = rating.into();
        }
        Ok(v)
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub async fn history(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>) -> Result<Response> {
    let live = find(&app, &id)?;
    Ok(with_cors(&app, &headers, &live.bot, Json(json!({ "session": id, "messages": transcript(&app, &id, false)? }))))
}

/// Something happened elsewhere that a flow waits for. Needs an API key.
pub async fn event(State(app): State<App>, crate::auth::Operator(_): crate::auth::Operator, Path(id): Path<String>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let live = find(&app, &id)?;
    let name = body["event"].as_str().filter(|n| !n.trim().is_empty()).ok_or_else(|| Error::bad("Name the event, as in {\"event\": \"paid\"}."))?;
    let events = turn_and_push(&app, &live, Input::Event { name: name.trim().into(), data: body["data"].clone() }).await?;
    Ok(Json(reply(&live, &events)))
}

#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "camelCase")]
enum FromVisitor {
    Start,
    Text {
        text: String,
    },
    Choice {
        id: String,
    },
    Lang {
        lang: String,
    },
    Place {
        lat: f64,
        lon: f64,
    },
    Rate {
        id: String,
        up: bool,
    },
    Stop,
    /// They are typing, speaking or listening.
    Here,
    /// They have gone, or begin anew.
    Leave,
    /// For authors testing a draft.
    Debug {
        #[serde(default)]
        stops: Vec<String>,
        #[serde(default)]
        stepping: bool,
    },
    Go {
        #[serde(default)]
        sets: serde_json::Map<String, Value>,
    },
    Event {
        name: String,
        #[serde(default)]
        data: Value,
    },
}

pub async fn socket(State(app): State<App>, ClientIp(ip): ClientIp, Path(id): Path<String>, ws: WebSocketUpgrade) -> Result<Response> {
    let live = find(&app, &id)?;
    Ok(ws.max_message_size(12 << 20).on_upgrade(move |socket| serve(app, ip, live, socket)))
}

async fn serve(app: App, ip: IpAddr, live: Arc<Live>, socket: WebSocket) {
    let (mut tx, mut rx) = socket.split();
    let mut out = live.listen();
    let hello = {
        let status = match live.state.try_lock() {
            Ok(s) => {
                let packs = app.packs();
                let loaded = live.loaded();
                let mut events = Engine::new(&loaded.bot, &packs, runtime::clock(&loaded.bot)).status(&s);
                if !s.speaks.is_empty() {
                    for e in &mut events {
                        crate::translate::event(&app, &s, e).await;
                    }
                }
                events
            }
            Err(_) => vec![],
        };
        json!({ "t": "hello", "history": transcript(&app, &live.id, false).unwrap_or_default(), "status": status })
    };
    if tx.send(Message::Text(hello.to_string().into())).await.is_err() {
        return;
    }
    // Answered one after another, in the order they were sent, but apart from the loop below, so that
    // "stop" is heard while the bot is still talking.
    let (said, mut inputs) = tokio::sync::mpsc::unbounded_channel::<std::result::Result<Input, Bytes>>();
    tokio::spawn({
        let (app, live) = (app.clone(), live.clone());
        async move {
            while let Some(input) = inputs.recv().await {
                let result = match input {
                    Ok(Input::Leave) => runtime::leave(&app, &live, "The visitor has left.").await,
                    Ok(input) => turn_and_push(&app, &live, input).await.map(|_| ()),
                    Err(wav) => heard(&app, &live, &wav).await,
                };
                if let Err(e) = result {
                    live.send(&Note::Error { text: &e.text });
                    live.send(&Note::Idle);
                }
            }
        }
    });
    let mut ping = tokio::time::interval(Duration::from_secs(25));
    loop {
        tokio::select! {
            _ = ping.tick() => if tx.send(Message::Ping(Bytes::new())).await.is_err() { break },
            item = out.recv() => match item {
                Ok(text) => if tx.send(Message::Text(text.to_string().into())).await.is_err() { break },
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => break,
            },
            item = rx.next() => {
                let input = match item {
                    Some(Ok(Message::Text(text))) => match serde_json::from_str::<FromVisitor>(&text) {
                        Ok(FromVisitor::Stop) => { live.stop(); continue }
                        Ok(FromVisitor::Here) => { live.here(); continue }
                        Ok(FromVisitor::Start) => Ok(Input::Start),
                        Ok(FromVisitor::Leave) => Ok(Input::Leave),
                        Ok(FromVisitor::Text { text }) => Ok(Input::Text { text }),
                        Ok(FromVisitor::Choice { id }) => Ok(Input::Choice { id }),
                        Ok(FromVisitor::Lang { lang }) => Ok(Input::Lang { lang }),
                        Ok(FromVisitor::Place { lat, lon }) => Ok(Input::Place { lat, lon }),
                        Ok(FromVisitor::Rate { id, up }) => {
                            let _ = rate(&app, &live, &Rate { id, up });
                            continue;
                        }
                        // Only drafts can be taken apart, and only their authors can open those.
                        Ok(FromVisitor::Debug { stops, stepping }) if live.draft => {
                            *live.debug.stops.lock().unwrap() = stops.into_iter().collect();
                            live.debug.stepping.store(stepping, Ordering::Relaxed);
                            continue;
                        }
                        Ok(FromVisitor::Go { sets }) if live.draft => {
                            live.debug.sets.lock().unwrap().extend(sets);
                            live.debug.go.notify_one();
                            continue;
                        }
                        Ok(FromVisitor::Event { name, data }) if live.draft => Ok(Input::Event { name, data }),
                        _ => continue,
                    },
                    Some(Ok(Message::Binary(wav))) => Err(wav),
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    _ => continue,
                };
                let kind = if input.is_ok() { ("message", 60) } else { ("audio", 30) };
                if let Err(e) = app.hub.allow(&app, ip, kind.0, kind.1) {
                    live.send(&Note::Error { text: &e.text });
                    continue;
                }
                let _ = said.send(input);
            }
        }
    }
    if live.draft {
        // The editor was closed: don't stay stopped at a step.
        live.debug.stepping.store(false, Ordering::Relaxed);
        live.debug.stops.lock().unwrap().clear();
        live.debug.go.notify_one();
    }
}

async fn heard(app: &App, live: &Arc<Live>, wav: &[u8]) -> Result<()> {
    let lang = live.lang().await;
    let text = voice::listen(app, &lang, wav).await?;
    live.send(&Note::Heard { text: &text });
    if text.is_empty() {
        live.send(&Note::Idle);
        return Ok(());
    }
    turn_and_push(app, live, Input::Spoken { text }).await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_known_by_their_contents() {
        assert_eq!(kind_of(b"\x89PNG\r\n", "a.html"), "image/png");
        assert_eq!(kind_of(b"<html>", "a.html"), "application/octet-stream");
        assert_eq!(kind_of(b"a,b", "a.csv"), "text/csv");
        assert_eq!(kind_of(b"\0\0\0\x20ftypisom", "x"), "video/mp4");
        assert!(shows("image/png") && !shows("application/pdf") && !shows("image/svg+xml"));
    }

    #[test]
    fn parts_of_a_file() {
        let ask = |range: &str| {
            let mut h = HeaderMap::new();
            h.insert(header::RANGE, range.parse().unwrap());
            let r = serve_bytes(&h, "audio/mpeg", "a.mp3", b"0123456789".to_vec(), "no-cache");
            (r.status().as_u16(), r.headers().get(header::CONTENT_RANGE).map(|v| v.to_str().unwrap().to_string()))
        };
        assert_eq!(ask("bytes=2-4"), (206, Some("bytes 2-4/10".into())));
        assert_eq!(ask("bytes=7-"), (206, Some("bytes 7-9/10".into())));
        assert_eq!(ask("bytes=-3"), (206, Some("bytes 7-9/10".into())));
        assert_eq!(ask("bytes=50-"), (200, None));
    }
}
