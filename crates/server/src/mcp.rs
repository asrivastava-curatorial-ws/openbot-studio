//! Tools of other programs, through the Model Context Protocol.
//!
//! Servers of version 2026-07-28 take every request by itself; older ones want to be greeted first. Which
//! kind a server is comes out when it is first asked.

use crate::api::{self, vars, ApiDef, Files, Vars};
use crate::app::App;
use crate::channels::split_command;
use crate::error::{Error, Result};
use crate::settings::Connection;
use crate::{signin, voice};
use axum::http::StatusCode;
use base64::Engine as _;
use futures_util::StreamExt;
use openbot_core::engine::{clip, Outcome};
use openbot_core::expr::to_text;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, VecDeque};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, Command};
use tokio::sync::{oneshot, OnceCell};

/// The newest version, which needs no greeting, and the newest one that does.
const MODERN: &str = "2026-07-28";
const LEGACY: &str = "2025-11-25";
/// Programs that nobody has asked for this long are stopped.
const IDLE: Duration = Duration::from_secs(900);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Offer {
    pub name: String,
    pub title: String,
    pub description: String,
    pub input_schema: Value,
    pub annotations: Value,
}

/// Open connections to MCP servers, by the id of their connection.
#[derive(Default)]
pub struct Links {
    open: Mutex<HashMap<String, Arc<Link>>>,
}

pub struct Link {
    /// Settings it was made with. Other ones need a new link.
    made_from: String,
    def: ApiDef,
    conn: Connection,
    next: AtomicU64,
    used: Mutex<Instant>,
    /// The version agreed on, and whether it is one that needs a greeting.
    talk: OnceCell<Talk>,
    /// Given out by older web servers when they are greeted.
    session: Mutex<String>,
    program: tokio::sync::Mutex<Option<Arc<Program>>>,
    offers: Mutex<Vec<Offer>>,
}

#[derive(Clone, Debug)]
struct Talk {
    version: String,
    greeted: bool,
}

/// An answer that says no.
#[derive(Debug)]
struct Refusal {
    code: i64,
    text: String,
    data: Value,
}

struct Program {
    stdin: tokio::sync::Mutex<ChildStdin>,
    waiting: Mutex<HashMap<u64, oneshot::Sender<Value>>>,
    /// The last things it wrote to its log.
    log: Mutex<VecDeque<String>>,
    gone: AtomicBool,
    code: AtomicI64,
}

impl Links {
    pub fn forget(&self) {
        self.open.lock().unwrap().clear();
    }

    fn get(&self, app: &App, conn: &Connection) -> Result<Arc<Link>> {
        let def = app.api(&conn.api)?;
        if def.kind != "mcp" {
            return Err(Error::bad("That connection isn't an MCP server."));
        }
        let made_from = json!([conn.values, def]).to_string();
        let mut open = self.open.lock().unwrap();
        // Programs end with their link.
        open.retain(|_, l| l.used.lock().unwrap().elapsed() < IDLE);
        if let Some(l) = open.get(&conn.id).filter(|l| l.made_from == made_from) {
            *l.used.lock().unwrap() = Instant::now();
            return Ok(l.clone());
        }
        let link = Arc::new(Link { made_from, ..Link::new(def, conn) });
        open.insert(conn.id.clone(), link.clone());
        Ok(link)
    }
}

fn who_we_are() -> Value {
    json!({ "name": "OpenBot Studio", "version": env!("CARGO_PKG_VERSION") })
}

fn failed(text: impl Into<String>) -> Error {
    Error::new(StatusCode::BAD_GATEWAY, text)
}

impl Refusal {
    fn error(self, name: &str) -> Error {
        failed(format!("{name} refused: {} ({})", clip(&self.text, 400), self.code))
    }
}

/// Everything a server offers.
pub async fn list(app: &App, conn: &Connection) -> Result<Vec<Offer>> {
    app.mcp.get(app, conn)?.list(app).await
}

/// Uses one tool.
pub async fn call(app: &App, conn: &Connection, tool: &str, input: &Value, timeout: u32) -> Result<Outcome> {
    let link = app.mcp.get(app, conn)?;
    if link.offers.lock().unwrap().is_empty() && link.def.run.is_empty() {
        // Some servers want certain inputs in the head of the request, which only their list tells.
        let _ = link.list(app).await;
    }
    let got = link.ask(app, "tools/call", json!({ "name": tool, "arguments": input }), timeout.max(1).into()).await?;
    if got["resultType"] == "input_required" {
        return Err(failed(format!("\"{tool}\" wants to ask something first, which isn't possible here")));
    }
    let (text, structured) = (words(&got["content"]), &got["structuredContent"]);
    if got["isError"] == true {
        return Err(failed(if text.is_empty() { "it failed without saying why".into() } else { text }));
    }
    if !structured.is_null() {
        return Ok(Outcome::Value(structured.clone()));
    }
    // JSON written as text is still JSON.
    let read = serde_json::from_str::<Value>(&text).ok().filter(|v| v.is_object() || v.is_array());
    Ok(Outcome::Value(read.unwrap_or(text.into())))
}

/// What a result says, in words. Pictures and sounds are only named.
fn words(content: &Value) -> String {
    let one = |c: &Value| match c["type"].as_str().unwrap_or("") {
        "text" => to_text(&c["text"]),
        "resource" => c["resource"]["text"].as_str().map_or_else(|| format!("({})", to_text(&c["resource"]["uri"])), String::from),
        "resource_link" => format!("{}: {}", to_text(&c["name"]), to_text(&c["uri"])),
        kind @ ("image" | "audio") => format!("({} of type {})", if kind == "image" { "a picture" } else { "a sound" }, to_text(&c["mimeType"])),
        _ => String::new(),
    };
    content.as_array().into_iter().flatten().map(one).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n")
}

/// For the test button. Settings and definitions that aren't saved yet are tried on a link of their own.
pub async fn about(app: &App, def: &ApiDef, conn: &Connection) -> Result<String> {
    let link = Link::new(def.clone(), conn);
    let n = link.list(app).await?.len();
    let version = link.talk.get().map(|t| t.version.clone()).unwrap_or_default();
    Ok(format!("Connected. {n} {} (protocol {version}).", if n == 1 { "tool" } else { "tools" }))
}

impl Link {
    fn new(def: ApiDef, conn: &Connection) -> Self {
        Self {
            made_from: String::new(),
            conn: conn.clone(),
            def,
            next: AtomicU64::new(1),
            used: Mutex::new(Instant::now()),
            talk: OnceCell::new(),
            session: Mutex::default(),
            program: tokio::sync::Mutex::default(),
            offers: Mutex::default(),
        }
    }

    async fn list(&self, app: &App) -> Result<Vec<Offer>> {
        let mut all = Vec::new();
        let mut cursor = Value::Null;
        for _ in 0..50 {
            let params = if cursor.is_null() { json!({}) } else { json!({ "cursor": cursor }) };
            let got = self.ask(app, "tools/list", params, 60).await?;
            let page: Vec<Value> = got["tools"].as_array().cloned().unwrap_or_default();
            // One tool that can't be read doesn't spoil the others.
            all.extend(page.into_iter().filter_map(|t| serde_json::from_value::<Offer>(t).ok()).filter(|t| !t.name.is_empty()));
            cursor = got["nextCursor"].clone();
            if cursor.as_str().is_none_or(str::is_empty) {
                break;
            }
        }
        self.offers.lock().unwrap().clone_from(&all);
        Ok(all)
    }

    async fn ask(&self, app: &App, method: &str, params: Value, timeout: u64) -> Result<Value> {
        let talk = self.talk.get_or_try_init(|| self.meet(app)).await?.clone();
        match self.request(app, &talk, method, params.clone(), timeout).await {
            Ok(Ok(v)) => Ok(v),
            // An older server has forgotten us: greet it again.
            Ok(Err(r)) if talk.greeted && r.code == 404 => {
                self.greet(app, &talk.version).await?;
                self.request(app, &talk, method, params, timeout).await?.map_err(|r| r.error(&self.def.name))
            }
            Ok(Err(r)) => Err(r.error("The MCP server")),
            Err(e) => Err(e),
        }
    }

    /// Finds out how the server wants to be spoken to.
    async fn meet(&self, app: &App) -> Result<Talk> {
        let wanted = to_text(vars(&self.def, &self.conn).get("protocol").unwrap_or(&Value::Null));
        let wanted = wanted.trim();
        if !wanted.is_empty() {
            // Dates compare as texts.
            if wanted >= MODERN {
                return Ok(Talk { version: wanted.into(), greeted: false });
            }
            return self.greet(app, wanted).await;
        }
        let modern = Talk { version: MODERN.into(), greeted: false };
        let wait = if self.def.run.is_empty() { 20 } else { 6 };
        match self.request(app, &modern, "server/discover", json!({}), wait).await {
            Ok(Ok(_)) => Ok(modern),
            Ok(Err(r)) if r.code == -32022 => {
                let all: Vec<&str> = r.data["supported"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                match all.iter().filter(|v| **v >= MODERN).max() {
                    Some(v) => Ok(Talk { version: (*v).into(), greeted: false }),
                    None => self.greet(app, all.iter().max().copied().unwrap_or(LEGACY)).await,
                }
            }
            // It knows the new way, but not this question.
            Ok(Err(r)) if matches!(r.code, -32020 | -32021) => Ok(modern),
            // A program that is still starting, or an older server.
            _ => match self.greet(app, LEGACY).await {
                Err(e) if !self.def.run.is_empty() => match self.request(app, &modern, "server/discover", json!({}), 20).await {
                    Ok(Ok(_)) => Ok(modern),
                    _ => Err(e),
                },
                done => done,
            },
        }
    }

    async fn greet(&self, app: &App, version: &str) -> Result<Talk> {
        self.session.lock().unwrap().clear();
        let first = Talk { version: String::new(), greeted: true };
        let hello = json!({ "protocolVersion": version, "capabilities": {}, "clientInfo": who_we_are() });
        let got = self.request(app, &first, "initialize", hello, 120).await?.map_err(|r| r.error("The MCP server"))?;
        let version = got["protocolVersion"].as_str().unwrap_or(version).to_string();
        let talk = Talk { version, greeted: true };
        self.notify(app, &talk, "notifications/initialized").await?;
        Ok(talk)
    }

    fn message(talk: &Talk, id: Option<u64>, method: &str, mut params: Value) -> Value {
        if !talk.greeted {
            params["_meta"] = json!({
                "io.modelcontextprotocol/protocolVersion": talk.version,
                "io.modelcontextprotocol/clientInfo": who_we_are(),
                "io.modelcontextprotocol/clientCapabilities": {},
            });
        }
        let mut m = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        if let Some(id) = id {
            m["id"] = id.into();
        }
        m
    }

    async fn notify(&self, app: &App, talk: &Talk, method: &str) -> Result<()> {
        let message = Self::message(talk, None, method, json!({}));
        if self.def.run.is_empty() {
            self.post(app, talk, &message, method, 20).await.map(|_| ())
        } else {
            self.program(app).await?.write(&message).await
        }
    }

    async fn request(&self, app: &App, talk: &Talk, method: &str, params: Value, timeout: u64) -> Result<std::result::Result<Value, Refusal>> {
        *self.used.lock().unwrap() = Instant::now();
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let message = Self::message(talk, Some(id), method, params);
        let answer = if self.def.run.is_empty() {
            match self.read(self.post(app, talk, &message, method, timeout).await?, id, timeout).await? {
                Ok(v) => v,
                Err(refusal) => return Ok(Err(refusal)),
            }
        } else {
            self.program(app).await?.ask(id, &message, timeout).await?
        };
        if let Some(e) = answer.get("error").filter(|e| !e.is_null()) {
            return Ok(Err(Refusal { code: e["code"].as_i64().unwrap_or(0), text: to_text(&e["message"]), data: e["data"].clone() }));
        }
        Ok(Ok(answer["result"].clone()))
    }

    // ---- Over the web ----------------------------------------------------------------------------

    async fn post(&self, app: &App, talk: &Talk, message: &Value, method: &str, timeout: u64) -> Result<reqwest::Response> {
        let vars = api::values(app, &self.def, &self.conn).await;
        let mut ready = api::prepare(self.def.call("rpc")?, &vars)?;
        ready.body = message.clone();
        ready.timeout = timeout.clamp(1, 600);
        let mut head = |k: &str, v: String| ready.headers.push((k.into(), v));
        head("Accept", "application/json, text/event-stream".into());
        if !talk.version.is_empty() {
            head("MCP-Protocol-Version", talk.version.clone());
        }
        if talk.greeted {
            let session = self.session.lock().unwrap().clone();
            if !session.is_empty() {
                head("Mcp-Session-Id", session);
            }
        } else {
            head("Mcp-Method", method.into());
            if method == "tools/call" {
                let name = to_text(&message["params"]["name"]);
                head("Mcp-Name", header(&name));
                let offers = self.offers.lock().unwrap();
                let schema = offers.iter().find(|o| o.name == name).map(|o| o.input_schema["properties"].clone()).unwrap_or_default();
                for (key, rule) in schema.as_object().into_iter().flatten() {
                    let given = &message["params"]["arguments"][key];
                    if let Some(h) = rule["x-mcp-header"].as_str().filter(|_| !given.is_null()) {
                        head(&format!("Mcp-Param-{h}"), header(&to_text(given)));
                    }
                }
            }
        }
        let clean = |e: Error| Error { text: api::mask(&e.text, &self.def, &vars), ..e };
        let sent: Vec<String> = ready.headers.iter().map(|h| h.1.clone()).collect();
        let mut again = ready.clone();
        let mut res = api::send(app, ready, Files::new()).await.map_err(clean)?;
        if res.status() == StatusCode::UNAUTHORIZED {
            if let Some(new) = signin::instead(app, &sent).await {
                again.headers.iter_mut().zip(&new).for_each(|(h, v)| h.1.clone_from(v));
                res = api::send(app, again, Files::new()).await.map_err(clean)?;
                if res.status() == StatusCode::UNAUTHORIZED {
                    signin::refused(app, &new);
                }
            }
        }
        if let Some(s) = res.headers().get("mcp-session-id").and_then(|h| h.to_str().ok()) {
            *self.session.lock().unwrap() = s.into();
        }
        Ok(res)
    }

    /// Reads the answer to one request, which comes as JSON or as a stream of events.
    async fn read(&self, res: reqwest::Response, id: u64, timeout: u64) -> Result<std::result::Result<Value, Refusal>> {
        let status = res.status().as_u16();
        let kind = res.headers().get("content-type").and_then(|h| h.to_str().ok()).unwrap_or("").to_string();
        if !res.status().is_success() {
            let text = String::from_utf8_lossy(&api::limited(res, 1 << 20).await?).into_owned();
            let v: Value = serde_json::from_str(&text).unwrap_or_default();
            if let Some(code) = v["error"]["code"].as_i64().filter(|_| status != 404) {
                return Ok(Err(Refusal { code, text: to_text(&v["error"]["message"]), data: v["error"]["data"].clone() }));
            }
            if status == 401 || status == 403 {
                return Err(failed("The MCP server wants you to sign in, or refuses this access token."));
            }
            let text = if text.trim().is_empty() { format!("answered {status}") } else { clip(text.trim(), 300) };
            return Ok(Err(Refusal { code: status.into(), text, data: Value::Null }));
        }
        if !kind.starts_with("text/event-stream") {
            let body = api::limited(res, 32 << 20).await?;
            let v: Value = serde_json::from_slice(&body).map_err(|_| failed("That address doesn't answer like an MCP server."))?;
            return Ok(Ok(v));
        }
        let until = Instant::now() + Duration::from_secs(timeout);
        let mut body = res.bytes_stream();
        let (mut buf, mut data) = (Vec::new(), String::new());
        while let Ok(Some(part)) = tokio::time::timeout_at(until.into(), body.next()).await {
            buf.extend_from_slice(&part.map_err(|e| failed(format!("The connection broke: {e}")))?);
            if buf.len() > 32 << 20 {
                return Err(failed("The answer is too large."));
            }
            while let Some(end) = buf.iter().position(|b| *b == b'\n') {
                let line = String::from_utf8_lossy(&buf.drain(..=end).collect::<Vec<u8>>()).trim_end().to_string();
                if let Some(d) = line.strip_prefix("data:") {
                    data.push_str(d.trim_start());
                } else if line.is_empty() && !data.is_empty() {
                    let v: Value = serde_json::from_str(&std::mem::take(&mut data)).unwrap_or_default();
                    if v["id"] == id && (v.get("result").is_some() || v.get("error").is_some()) {
                        return Ok(Ok(v));
                    }
                }
            }
        }
        Err(failed("The MCP server didn't finish its answer."))
    }

    // ---- With a program on this computer -----------------------------------------------------------

    async fn program(&self, app: &App) -> Result<Arc<Program>> {
        let mut slot = self.program.lock().await;
        if let Some(p) = slot.as_ref().filter(|p| !p.gone.load(Ordering::Relaxed)) {
            return Ok(p.clone());
        }
        let program = Program::start(app, &self.def, &api::values(app, &self.def, &self.conn).await).await?;
        *slot = Some(program.clone());
        let again = self.talk.get().filter(|t| t.greeted).map(|t| t.version.clone());
        drop(slot);
        if let Some(version) = again {
            // It was started anew, so it has to be greeted anew.
            let hello = Self::message(
                &Talk { version: String::new(), greeted: true },
                Some(0),
                "initialize",
                json!({ "protocolVersion": version, "capabilities": {}, "clientInfo": who_we_are() }),
            );
            program.ask(0, &hello, 120).await?;
            program.write(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).await?;
        }
        Ok(program)
    }
}

/// A value as it may stand in the head of a request.
fn header(v: &str) -> String {
    let plain = v.bytes().all(|b| (0x20..0x7f).contains(&b) || b == b'\t') && v.trim() == v && !(v.starts_with("=?base64?") && v.ends_with("?="));
    if plain {
        v.into()
    } else {
        format!("=?base64?{}?=", base64::engine::general_purpose::STANDARD.encode(v))
    }
}

impl Program {
    async fn start(app: &App, def: &ApiDef, v: &Vars) -> Result<Arc<Self>> {
        let scope = openbot_core::expr::Scope { vars: v, extra: vec![("models", app.models_dir().display().to_string().into())], clock: api::clock() };
        // The first part is the program itself; the others may each hold several words.
        let mut parts = def.run.iter().map(|a| openbot_core::template::render(a, &scope));
        let name = parts.next().unwrap_or_default();
        let args: Vec<String> = parts.flat_map(|p| split_command(&p)).collect();
        let path = voice::program(name.trim()).ok_or_else(|| Error::bad(format!("The program \"{name}\" isn't installed.")))?;
        let mut cmd = Command::new(path);
        cmd.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        for pair in split_command(&to_text(v.get("env").unwrap_or(&Value::Null))) {
            if let Some((k, v)) = pair.split_once('=') {
                cmd.env(k, v);
            }
        }
        let folder = to_text(v.get("folder").unwrap_or(&Value::Null));
        if !folder.is_empty() {
            cmd.current_dir(folder);
        }
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000);
        let mut child = cmd.spawn().map_err(|e| Error::bad(format!("\"{name}\" can't be started: {e}")))?;
        let (stdin, stdout, stderr) = match (child.stdin.take(), child.stdout.take(), child.stderr.take()) {
            (Some(i), Some(o), Some(e)) => (i, o, e),
            _ => return Err(Error::bad("The program can't be spoken to.")),
        };
        let program = Arc::new(Self {
            stdin: tokio::sync::Mutex::new(stdin),
            waiting: Mutex::default(),
            log: Mutex::default(),
            gone: AtomicBool::new(false),
            code: AtomicI64::new(0),
        });
        let weak = Arc::downgrade(&program);
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Some(p) = weak.upgrade() else { return };
                let mut log = p.log.lock().unwrap();
                log.push_back(clip(&line, 300));
                if log.len() > 20 {
                    log.pop_front();
                }
            }
        });
        // The program lives as long as someone may still ask it something.
        let weak = Arc::downgrade(&program);
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            loop {
                let line = tokio::select! {
                    line = lines.next_line() => line,
                    () = tokio::time::sleep(Duration::from_secs(5)) => {
                        if weak.strong_count() == 0 {
                            let _ = child.kill().await;
                            return;
                        }
                        continue;
                    }
                };
                let Some(p) = weak.upgrade() else {
                    let _ = child.kill().await;
                    return;
                };
                let Ok(Some(line)) = line else {
                    let code = tokio::time::timeout(Duration::from_secs(2), child.wait()).await.ok().and_then(|s| s.ok()?.code());
                    p.code.store(code.unwrap_or(-1).into(), Ordering::Relaxed);
                    p.gone.store(true, Ordering::Relaxed);
                    // Whoever still waits hears that nothing will come.
                    p.waiting.lock().unwrap().clear();
                    let _ = child.kill().await;
                    return;
                };
                let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                match (v["id"].as_u64(), v["method"].as_str()) {
                    (_, Some(method)) if !v["id"].is_null() => {
                        // It asks us something. We are there, but there is nothing else we could do for it.
                        let answer = if method == "ping" {
                            json!({ "jsonrpc": "2.0", "id": v["id"], "result": {} })
                        } else {
                            json!({ "jsonrpc": "2.0", "id": v["id"], "error": { "code": -32601, "message": "not supported" } })
                        };
                        let _ = p.write(&answer).await;
                    }
                    (Some(id), None) => {
                        if let Some(tx) = p.waiting.lock().unwrap().remove(&id) {
                            let _ = tx.send(v);
                        }
                    }
                    _ => {}
                }
            }
        });
        Ok(program)
    }

    fn why(&self) -> String {
        let log: Vec<String> = self.log.lock().unwrap().iter().cloned().collect();
        let said = clip(log.join(" ").trim(), 400);
        format!("The program ended (code {}).{}", self.code.load(Ordering::Relaxed), if said.is_empty() { said } else { format!(" It said: {said}") })
    }

    async fn write(&self, message: &Value) -> Result<()> {
        let mut stdin = self.stdin.lock().await;
        let line = format!("{message}\n");
        let done = async {
            stdin.write_all(line.as_bytes()).await?;
            stdin.flush().await
        };
        if done.await.is_err() {
            tokio::time::sleep(Duration::from_millis(200)).await;
            return Err(failed(self.why()));
        }
        Ok(())
    }

    async fn ask(&self, id: u64, message: &Value, timeout: u64) -> Result<Value> {
        let (tx, rx) = oneshot::channel();
        self.waiting.lock().unwrap().insert(id, tx);
        if self.gone.load(Ordering::Relaxed) {
            return Err(failed(self.why()));
        }
        self.write(message).await?;
        match tokio::time::timeout(Duration::from_secs(timeout), rx).await {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(_)) => Err(failed(self.why())),
            Err(_) => {
                self.waiting.lock().unwrap().remove(&id);
                Err(failed("The MCP server took too long to answer."))
            }
        }
    }
}

/// How a tool is described to people who import it.
pub fn describe(o: &Offer) -> Value {
    let title = [&o.title, &to_text(&o.annotations["title"])].into_iter().find(|t| !t.trim().is_empty()).cloned().unwrap_or_default();
    json!({
        "name": o.name,
        "title": if title.is_empty() { o.name.replace(['_', '-'], " ") } else { title },
        "about": o.description,
        "schema": if o.input_schema.is_object() { o.input_schema.clone() } else { json!({ "type": "object", "properties": Map::new() }) },
        "reads": o.annotations["readOnlyHint"] == true,
        "destroys": o.annotations["readOnlyHint"] != true && o.annotations["destructiveHint"] != false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_in_headers() {
        assert_eq!(header("us-west1"), "us-west1");
        assert_eq!(header("Hello, 世界"), "=?base64?SGVsbG8sIOS4lueVjA==?=");
        assert_eq!(header(" padded "), "=?base64?IHBhZGRlZCA=?=");
        assert_eq!(header("line1\nline2"), "=?base64?bGluZTEKbGluZTI=?=");
        assert_eq!(header("=?base64?literal?="), "=?base64?PT9iYXNlNjQ/bGl0ZXJhbD89?=");
    }

    #[test]
    fn results_in_words() {
        let content = json!([{ "type": "text", "text": "One" }, { "type": "image", "mimeType": "image/png", "data": "x" }, { "type": "resource_link", "name": "Plan", "uri": "file:///plan" }, { "type": "resource", "resource": { "uri": "x", "text": "Two" } }]);
        assert_eq!(words(&content), "One\n(a picture of type image/png)\nPlan: file:///plan\nTwo");
        assert_eq!(words(&Value::Null), "");
    }
}
