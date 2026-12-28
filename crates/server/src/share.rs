//! A bot's flows, agents and documents as tools for other programs' models: a server for the Model Context
//! Protocol. Speaks version 2026-07-28, where every request stands for itself, and the older ones that begin
//! with a greeting.

use crate::app::App;
use crate::auth::{identify, same, same_origin, ClientIp, Editor};
use crate::error::{Error, Result};
use crate::runtime::{self, Live, Loaded};
use crate::{knowledge, runs};
use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::Engine as _;
use openbot_core::engine::clip;
use openbot_core::expr::to_text;
use openbot_core::{schema, Bot};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

const MODERN: &str = "2026-07-28";
const LEGACY: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];
/// Clients may keep the list of tools for this long.
const KEEP_MS: u32 = 60_000;

/// One thing that is offered.
struct Offer {
    name: String,
    title: String,
    about: String,
    schema: Value,
    what: What,
}

enum What {
    Flow(String),
    Agent(String),
    Documents,
}

/// A name that every model takes: letters, digits and `_`.
fn plain_name(name: &str, id: &str, taken: &[Offer]) -> String {
    let mut out = String::new();
    for c in openbot_core::text::fold(name).chars() {
        match c {
            'a'..='z' | '0'..='9' => out.push(c),
            _ if !out.is_empty() && !out.ends_with('_') => out.push('_'),
            _ => {}
        }
    }
    let out = out.trim_matches('_');
    let base = if out.is_empty() { id.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect() } else { out.chars().take(60).collect::<String>() };
    (1..).map(|n| if n == 1 { base.clone() } else { format!("{base}_{n}") }).find(|n| !taken.iter().any(|t| t.name == *n)).unwrap_or(base)
}

fn offers(bot: &Bot) -> Vec<Offer> {
    let mut out: Vec<Offer> = Vec::new();
    for wanted in &bot.access.tools {
        let (kind, id) = wanted.split_once(':').unwrap_or((wanted, ""));
        let one = match kind {
            "flow" => bot.flows.get(id).filter(|_| bot.start_of(id).is_some()).map(|f| Offer {
                name: plain_name(&f.name, id, &out),
                title: f.name.clone(),
                about: f.about.clone(),
                schema: schema::plain(f.inputs.iter().filter(|i| !i.name.trim().is_empty())),
                what: What::Flow(id.into()),
            }),
            "agent" => bot.agents.get(id).map(|a| Offer {
                name: plain_name(&a.name, id, &out),
                title: a.name.clone(),
                about: a.about.clone(),
                schema: json!({ "type": "object", "properties": { "task": { "type": "string", "description": "What it has to do, with everything it needs to know." } }, "required": ["task"] }),
                what: What::Agent(id.into()),
            }),
            "documents" => Some(Offer {
                name: plain_name("search documents", "documents", &out),
                title: "Search documents".into(),
                about: format!("Finds passages in the documents of {}.", bot.name),
                schema: json!({ "type": "object", "properties": { "query": { "type": "string", "description": "What to look for, in a few words." } }, "required": ["query"] }),
                what: What::Documents,
            }),
            _ => None,
        };
        out.extend(one);
    }
    out
}

/// The names under which things are offered, for the studio.
pub fn names(bot: &Bot) -> Map<String, Value> {
    let key = |o: &Offer| match &o.what {
        What::Flow(id) => format!("flow:{id}"),
        What::Agent(id) => format!("agent:{id}"),
        What::Documents => "documents".into(),
    };
    offers(bot).iter().map(|o| (key(o), o.name.as_str().into())).collect()
}

/// The part of the address that lets in whoever knows it.
pub fn token(app: &App, bot: &str) -> String {
    runs::token(app, "mcp", bot)
}

/// What the draft offers to other programs, under which names, and at which address.
pub async fn about(State(app): State<App>, Editor(_): Editor, Path(id): Path<String>) -> Result<Json<Value>> {
    let bot: Bot = serde_json::from_value(crate::bots::load(&app, &id)?.1)?;
    Ok(Json(json!({ "names": names(&bot), "token": token(&app, &id) })))
}

#[derive(Deserialize)]
pub struct At {
    bot: String,
    #[serde(default)]
    token: String,
}

fn no(status: StatusCode, id: &Value, code: i64, text: &str, data: Value) -> Response {
    let mut e = json!({ "code": code, "message": text });
    if !data.is_null() {
        e["data"] = data;
    }
    let mut m = json!({ "jsonrpc": "2.0", "error": e });
    if !id.is_null() {
        m["id"] = id.clone();
    }
    (status, Json(m)).into_response()
}

/// A name from the head of a request, which is encoded when it isn't plain letters.
fn decoded(v: &str) -> Option<String> {
    match v.strip_prefix("=?base64?").and_then(|v| v.strip_suffix("?=")) {
        Some(b) => String::from_utf8(base64::engine::general_purpose::STANDARD.decode(b).ok()?).ok(),
        None => Some(v.into()),
    }
}

pub async fn serve(State(app): State<App>, ClientIp(ip): ClientIp, method: Method, headers: HeaderMap, Path(at): Path<At>, body: Bytes) -> Result<Response> {
    app.hub.allow(&app, ip, "call", 600)?;
    let loaded = runtime::load_live(&app, &at.bot).map_err(|_| Error::new(StatusCode::NOT_FOUND, "There is nothing here."))?;
    let bot = &loaded.bot;
    // Web pages may only come from here, or from websites that the author named.
    let origin = headers.get(header::ORIGIN).and_then(|o| o.to_str().ok()).unwrap_or("");
    if !same_origin(&headers) && !bot.access.sites.iter().any(|s| s.trim().trim_end_matches('/').eq_ignore_ascii_case(origin)) {
        return Err(Error::new(StatusCode::FORBIDDEN, "This request came from another website."));
    }
    let known = bot.access.open_tools && same(&at.token, &token(&app, &at.bot));
    // Cookies don't count, as any page that is open on this computer could send them along.
    let by_key = || headers.contains_key(header::AUTHORIZATION) && identify(&app, &headers).is_some_and(|u| u.may(&Method::POST, &format!("/mcp/{}", at.bot)));
    if !known && !by_key() {
        let mut res = Error::new(StatusCode::UNAUTHORIZED, "Send an API key as \"Authorization: Bearer …\".").into_response();
        res.headers_mut().insert(header::WWW_AUTHENTICATE, "Bearer".parse().expect("static"));
        return Ok(res);
    }
    if method != Method::POST {
        return Ok((StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "POST")]).into_response());
    }
    let Ok(message) = serde_json::from_slice::<Value>(&body) else { return Ok(no(StatusCode::BAD_REQUEST, &Value::Null, -32700, "This isn't JSON.", Value::Null)) };
    if !message.is_object() || !message["method"].is_string() && message.get("result").is_none() && message.get("error").is_none() {
        return Ok(no(StatusCode::BAD_REQUEST, &message["id"], -32600, "Send one request at a time.", Value::Null));
    }
    let id = message["id"].clone();
    // Remarks and answers need nothing from us.
    if id.is_null() || !message["method"].is_string() {
        return Ok(StatusCode::ACCEPTED.into_response());
    }
    let head = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("").trim().to_string();
    let params = &message["params"];
    let version = params["_meta"]["io.modelcontextprotocol/protocolVersion"].as_str().unwrap_or("");
    let told = head("mcp-protocol-version");
    // Dates compare as texts.
    let modern = !version.is_empty() || told.as_str() >= MODERN;
    let asked = message["method"].as_str().unwrap_or("");
    if modern {
        if told != version {
            return Ok(no(
                StatusCode::BAD_REQUEST,
                &id,
                -32020,
                &format!("Header mismatch: MCP-Protocol-Version '{told}' does not match '{version}' in the request"),
                Value::Null,
            ));
        }
        if version != MODERN {
            let all: Vec<&str> = std::iter::once(MODERN).chain(LEGACY).collect();
            return Ok(no(StatusCode::BAD_REQUEST, &id, -32022, "Unsupported protocol version", json!({ "supported": all, "requested": version })));
        }
        let name = params["name"].as_str().filter(|_| asked == "tools/call");
        if head("mcp-method") != asked || name.is_some_and(|n| decoded(&head("mcp-name")).as_deref() != Some(n)) {
            return Ok(no(StatusCode::BAD_REQUEST, &id, -32020, "Header mismatch: Mcp-Method and Mcp-Name must say what the request says", Value::Null));
        }
    }
    let answer = |mut result: Value| {
        if modern {
            result["resultType"] = "complete".into();
            result["_meta"] = json!({ "io.modelcontextprotocol/serverInfo": who(bot) });
        }
        Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
    };
    Ok(match asked {
        "server/discover" if modern => answer(json!({
            "supportedVersions": std::iter::once(MODERN).chain(LEGACY).collect::<Vec<_>>(), "capabilities": { "tools": {} }, "instructions": bot.description, "ttlMs": KEEP_MS, "cacheScope": "private",
        })),
        "initialize" if !modern => {
            let wanted = params["protocolVersion"].as_str().unwrap_or("");
            let version = LEGACY.iter().find(|v| **v == wanted).unwrap_or(&LEGACY[0]);
            answer(json!({ "protocolVersion": version, "capabilities": { "tools": {} }, "serverInfo": who(bot), "instructions": bot.description }))
        }
        "ping" if !modern => answer(json!({})),
        "tools/list" => {
            let tools: Vec<Value> =
                offers(bot).into_iter().map(|o| json!({ "name": o.name, "title": o.title, "description": o.about, "inputSchema": o.schema })).collect();
            let mut result = json!({ "tools": tools });
            if modern {
                (result["ttlMs"], result["cacheScope"]) = (KEEP_MS.into(), "private".into());
            }
            answer(result)
        }
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or("");
            let Some(offer) = offers(bot).into_iter().find(|o| o.name == name) else {
                return Ok(no(StatusCode::OK, &id, -32602, &format!("Unknown tool: {name}"), Value::Null));
            };
            let streams = head("accept").contains("text/event-stream");
            let work = Work { id, modern, who: who(bot), quit: Quit::default() };
            let input = params["arguments"].clone();
            let bot = at.bot.clone();
            if streams {
                stream(app.clone(), bot, loaded.clone(), offer, input, work)
            } else {
                Json(work.done(call(&app, &bot, &loaded, &offer, input, &work.quit).await)).into_response()
            }
        }
        // Newer clients want to see this in the status as well; older ones take it for a server that is gone.
        other => no(if modern { StatusCode::NOT_FOUND } else { StatusCode::OK }, &id, -32601, &format!("Method not found: {other}"), Value::Null),
    })
}

fn who(bot: &Bot) -> Value {
    json!({ "name": bot.name, "version": crate::VERSION })
}

/// Stops a run when nobody is there any more to hear of it.
#[derive(Default)]
struct Quit(std::sync::Mutex<Option<Arc<Live>>>);

impl Quit {
    fn stop(&self) {
        if let Some(live) = self.0.lock().unwrap().take() {
            live.cancelled.store(true, Ordering::Relaxed);
            live.stop();
        }
    }
}

struct Work {
    id: Value,
    modern: bool,
    who: Value,
    quit: Quit,
}

impl Work {
    fn done(&self, (body, failed): (Value, bool)) -> Value {
        let text = match &body {
            Value::String(t) => t.clone(),
            Value::Null => "Done.".into(),
            v => serde_json::to_string_pretty(v).unwrap_or_default(),
        };
        let mut result = json!({ "content": [{ "type": "text", "text": text }], "isError": failed });
        // Older clients only take objects here.
        if body.is_object() && !failed {
            result["structuredContent"] = body;
        }
        if self.modern {
            result["resultType"] = "complete".into();
            result["_meta"] = json!({ "io.modelcontextprotocol/serverInfo": self.who });
        }
        json!({ "jsonrpc": "2.0", "id": self.id, "result": result })
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        // In newer versions, hanging up means that the answer isn't wanted any more. In older ones it doesn't.
        if self.modern {
            self.quit.stop();
        }
    }
}

/// Answers with a stream of events, so that nothing in between gets impatient while a flow is at work.
fn stream(app: App, bot: String, loaded: Arc<Loaded>, offer: Offer, input: Value, work: Work) -> Response {
    let events = async_stream(app, bot, loaded, offer, input, work);
    let mut res = Body::from_stream(events).into_response();
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, "text/event-stream".parse().expect("static"));
    h.insert(header::CACHE_CONTROL, "no-store".parse().expect("static"));
    h.insert("x-accel-buffering", "no".parse().expect("static"));
    res
}

fn async_stream(app: App, bot: String, loaded: Arc<Loaded>, offer: Offer, input: Value, work: Work) -> impl futures_util::Stream<Item = std::io::Result<Bytes>> + Send {
    let (tx, rx) = tokio::sync::mpsc::channel::<Bytes>(4);
    tokio::spawn(async move {
        let job = call(&app, &bot, &loaded, &offer, input, &work.quit);
        tokio::pin!(job);
        let mut pulse = tokio::time::interval(Duration::from_secs(10));
        loop {
            tokio::select! {
                done = &mut job => {
                    work.quit.0.lock().unwrap().take();
                    let _ = tx.send(format!("event: message\ndata: {}\n\n", work.done(done)).into()).await;
                    return;
                }
                _ = pulse.tick() => {
                    // Nobody is listening any more.
                    if tx.send(Bytes::from_static(b":\n\n")).await.is_err() && work.modern {
                        return;
                    }
                }
            }
        }
    });
    futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|b| (Ok(b), rx)) })
}

/// Does what was asked. Gives the result, and whether it is a failure.
async fn call(app: &App, bot: &str, loaded: &Arc<Loaded>, offer: &Offer, input: Value, quit: &Quit) -> (Value, bool) {
    let input = match schema::settle(&offer.schema, &input) {
        Ok(v) => v,
        Err(e) => return (e.into(), true),
    };
    let values = input.as_object().cloned().unwrap_or_default();
    let order = runs::Order { bot: bot.into(), by: "mcp".into(), ..Default::default() };
    let order = match &offer.what {
        What::Documents => {
            let query = to_text(&input["query"]);
            let bot = &loaded.bot;
            let spoken: Vec<&str> = bot.languages.iter().map(String::as_str).collect();
            let lang = openbot_core::detect::language(&query, &spoken, &bot.default_language, &app.packs()).unwrap_or(&bot.default_language).to_string();
            let hits = knowledge::find(app, loaded, &query, &lang, &[], 6).await;
            let found: Vec<Value> = hits.iter().map(|h| json!({ "document": h.name, "page": h.page, "text": h.text })).collect();
            return if found.is_empty() { ("Nothing was found.".into(), false) } else { (json!({ "passages": found }), false) };
        }
        What::Flow(id) => runs::Order { flow: id.clone(), values, ..order },
        What::Agent(id) => runs::Order { agent: id.clone(), task: to_text(&input["task"]).replace("{{", "{ {"), ..order },
    };
    let started = match runs::start(app, order) {
        Ok(s) => s,
        Err(e) => return (e.text.into(), true),
    };
    *quit.0.lock().unwrap() = Some(started.live.clone());
    match tokio::time::timeout(runs::PATIENCE, started.answer).await {
        Ok(Ok(a)) if a.status >= 400 => (a.body.get("error").cloned().unwrap_or(a.body), true),
        Ok(Ok(a)) => (whole(a.body, &runtime::home(app)), false),
        _ => {
            // Nobody has to stay on the line for the rest.
            quit.0.lock().unwrap().take();
            let why = if runs::how_far(app, &started.id) == "deciding" { "A colleague has to decide first." } else { "It isn't finished yet." };
            (format!("{why} It goes on by itself. Its number is {}.", clip(&started.id, 40)).into(), false)
        }
    }
}

/// Files get addresses that work from elsewhere.
fn whole(v: Value, home: &str) -> Value {
    match v {
        Value::String(s) if s.starts_with("/api/v1/files/") => format!("{home}{s}").into(),
        Value::Array(a) => a.into_iter().map(|v| whole(v, home)).collect(),
        Value::Object(m) => m.into_iter().map(|(k, v)| (k, whole(v, home))).collect::<Map<_, _>>().into(),
        v => v,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_offered() {
        let mut bot = openbot_core::engine::blank("b", "Guide", "en");
        bot = serde_json::from_value({
            let mut v = json!(bot);
            v["flows"] = json!({ "f1": { "name": "Free seats", "inputs": [{ "name": "day", "kind": "date", "needed": true }] }, "f2": { "name": "ಸಂದರ್ಶನ" }, "f3": { "name": "No start" } });
            v["nodes"]["s1"] = json!({ "id": "s1", "flow": "f1", "type": "start" });
            v["nodes"]["s2"] = json!({ "id": "s2", "flow": "f2", "type": "start" });
            v["agents"] = json!({ "a": { "name": "Free Seats!" } });
            v["access"] = json!({ "tools": ["flow:f1", "agent:a", "flow:f2", "flow:f3", "flow:gone", "documents"] });
            v
        })
        .unwrap();
        let all = offers(&bot);
        assert_eq!(all.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["free_seats", "free_seats_2", "f2", "search_documents"]);
        assert_eq!(all[0].schema["required"], json!(["day"]));
        assert_eq!(names(&bot)["agent:a"], "free_seats_2");
        assert_eq!((decoded("=?base64?4LKG?=").as_deref(), decoded("plain").as_deref(), decoded("=?base64?!?=")), (Some("ಆ"), Some("plain"), None));
        assert_eq!(whole(json!({ "f": [{ "url": "/api/v1/files/x" }] }), "https://a")["f"][0]["url"], "https://a/api/v1/files/x");
    }
}
