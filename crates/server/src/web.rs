//! The web server: routes, pages, settings, storage, and listening on the right addresses.

use crate::api::{self, ApiDef};
use crate::app::{App, Options};
use crate::auth::{self, identify, random_id, Editor, Operator, Owner};
use crate::error::{Error, Result};
use crate::settings::{Connection, Settings};
use crate::storage::{self, Folders, Kind};
use crate::{
    backup, bots, channels, draft, forms, history, hooks, import, improve, inbox, knowledge, mail, mailbox, mcp, models, publish, runs, runtime, share, signin, sql,
    stats, tables, testing, tools, translate, visitor, voice,
};
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{any, delete, get, options, post, put};
use axum::{Json, Router};
use axum_server::tls_rustls::RustlsConfig;
use futures_util::StreamExt;
use openbot_core::lang::Pack;
use openbot_core::Packs;
use rust_embed::RustEmbed;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

const MAX_MODEL: u64 = 8 << 30;

#[derive(RustEmbed)]
#[folder = "../../ui/dist"]
#[allow_missing = true]
struct Ui;

// ---- Pages -------------------------------------------------------------------------------------

fn page(name: &str, csp: &str) -> Response {
    let Some(file) = Ui::get(name) else {
        return (StatusCode::NOT_FOUND, "The interface isn't built yet. Run: npm --prefix ui run build").into_response();
    };
    // Built pages use relative addresses so that exported sites work in any folder. Here every page
    // shares one set of assets at the root.
    let html = String::from_utf8_lossy(&file.data).replacen("<head>", "<head><base href=\"/\">", 1);
    let mut res = Html(html).into_response();
    let h = res.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    if let Ok(v) = csp.parse() {
        h.insert(header::CONTENT_SECURITY_POLICY, v);
    }
    res
}

const CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https:; \
    media-src 'self' blob: https:; font-src 'self' data:; connect-src 'self' ws: wss: blob: data:; worker-src 'self' blob:; object-src 'none'; base-uri 'self'; form-action 'self'";

async fn studio() -> Response {
    page("index.html", &format!("{CSP}; frame-ancestors 'none'"))
}

async fn tester() -> Response {
    page("test.html", &format!("{CSP}; frame-ancestors 'none'"))
}

/// A bot's own page, kiosk screen or widget. Only allowed websites may put it in a frame.
async fn chat(State(app): State<App>, Path(id): Path<String>) -> Response {
    let sites = runtime::load_live(&app, &id).map(|l| l.bot.access.sites.clone()).unwrap_or_default();
    let clean: Vec<String> = sites.iter().map(|s| s.trim().replace([';', ',', ' ', '\''], "")).filter(|s| !s.is_empty()).collect();
    let who = if clean.is_empty() { "*".to_string() } else { format!("'self' {}", clean.join(" ")) };
    page("chat.html", &format!("{CSP}; frame-ancestors {who}"))
}

async fn file(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let Some(file) = Ui::get(path).filter(|_| !path.ends_with(".html")) else {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    };
    let cache = if path.starts_with("assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
    let mime = if path.ends_with(".wasm") { "application/wasm".into() } else { mime_guess::from_path(path).first_or_octet_stream().to_string() };
    let mut res = ([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, cache.into())], file.data.into_owned()).into_response();
    if path == "embed.js" {
        res.headers_mut().insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    }
    res
}

/// The files that a page refers to, following its own references only.
fn parts_of(page: &str) -> Vec<String> {
    let manifest: Value = Ui::get(".vite/manifest.json").and_then(|f| serde_json::from_slice(&f.data).ok()).unwrap_or_default();
    let mut todo = vec![page.to_string()];
    let (mut seen, mut out) = (Vec::new(), Vec::new());
    while let Some(key) = todo.pop() {
        if seen.contains(&key) {
            continue;
        }
        let entry = &manifest[&key];
        for list in ["imports", "dynamicImports"] {
            todo.extend(entry[list].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)));
        }
        let own = entry["file"].as_str().into_iter();
        let more = ["css", "assets"].iter().flat_map(|k| entry[*k].as_array().into_iter().flatten().filter_map(Value::as_str));
        for f in own.chain(more) {
            if !out.iter().any(|o| o == f) {
                out.push(f.to_string());
            }
        }
        seen.push(key);
    }
    out
}

/// The styles of a page, for others that should look like it.
pub fn styles(page: &str) -> Vec<String> {
    parts_of(page).into_iter().filter(|f| f.ends_with(".css")).collect()
}

/// The parts of the interface an exported website needs.
pub fn site_files() -> Result<Vec<(String, Vec<u8>)>> {
    let read = |name: &str| Ui::get(name).map(|f| f.data.into_owned());
    let html = read("chat.html").ok_or_else(|| Error::bad("The interface isn't built into this copy of OpenBot."))?;
    let html = String::from_utf8_lossy(&html).replacen("<head>", "<head><meta name=\"openbot\" content=\"site\">", 1);
    let mut out = vec![("index.html".to_string(), html.into_bytes())];
    // The studio's code is left out.
    out.extend(parts_of("chat.html").into_iter().filter_map(|f| read(&f).map(|bytes| (f, bytes))));
    for name in ["openbot.wasm", "embed.js", "favicon.svg"] {
        out.push((name.into(), read(name).ok_or_else(|| Error::bad(format!("{name} is missing from this copy of OpenBot.")))?));
    }
    Ok(out)
}

async fn guard(State(app): State<App>, req: Request, next: Next) -> Response {
    if app.moving.load(Ordering::Relaxed) && !req.uri().path().starts_with("/api/storage") && req.uri().path() != "/api/ws" {
        let mut res = Error::new(StatusCode::SERVICE_UNAVAILABLE, "Moving files. This takes a moment.").into_response();
        res.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("3"));
        return res;
    }
    harden(next.run(req).await)
}

fn harden(mut res: Response) -> Response {
    let h = res.headers_mut();
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("strict-origin-when-cross-origin"));
    h.entry(header::HeaderName::from_static("permissions-policy")).or_insert(HeaderValue::from_static("camera=(self), geolocation=(self), microphone=(self)"));
    res
}

// ---- Who am I, and what is set up --------------------------------------------------------------

async fn me(State(app): State<App>, headers: HeaderMap) -> Json<Value> {
    let user = identify(&app, &headers);
    Json(json!({
        "user": user, "version": crate::VERSION, "desktop": app.options.desktop, "problem": Value::Null,
        "firstRun": !app.folders().chosen,
    }))
}

async fn health() -> Json<Value> {
    Json(json!({ "ok": true, "version": crate::VERSION }))
}

pub fn addresses() -> Vec<String> {
    let mut list: Vec<IpAddr> = if_addrs::get_if_addrs().unwrap_or_default().into_iter().filter(|i| !i.is_loopback()).map(|i| i.ip()).filter(IpAddr::is_ipv4).collect();
    // Real network cards before container bridges.
    list.sort_by_key(|ip| (ip.to_string().starts_with("172."), ip.to_string()));
    list.dedup();
    list.iter().map(ToString::to_string).collect()
}

/// Links to share: on this computer, on the network and online.
async fn places(State(app): State<App>, Operator(_): Operator) -> Json<Value> {
    let s = app.settings();
    Json(json!({
        "local": format!("http://127.0.0.1:{}", app.options.port),
        "lan": s.lan.then(|| addresses().iter().map(|ip| format!("https://{ip}:{}", s.lan_port)).collect::<Vec<_>>()),
        "public": (!s.public_url.is_empty()).then(|| s.public_url.clone()),
        "publicPort": s.public_port,
        // Its bots are open to everyone already, and this studio only to its owner.
        "server": app.options.public_only,
    }))
}

/// Settings for the owner. Secrets are replaced by a mark, which means "unchanged" when sent back.
pub const KEPT: &str = "••••••••";

fn masked(app: &App) -> Value {
    let mut s = (*app.settings()).clone();
    for c in &mut s.connections {
        let Ok(def) = app.api(&c.api) else { continue };
        for f in def.fields.iter().filter(|f| f.secret) {
            // The name of a kept key or a sign-in isn't a secret itself.
            if let Some(v) = c.values.get_mut(&f.key).filter(|v| !v.is_empty() && !is_name(v)) {
                *v = KEPT.into();
            }
        }
    }
    s.targets.iter_mut().for_each(|t| t.token = KEPT.into());
    s.hooks.iter_mut().for_each(|h| h.secret = KEPT.into());
    s.secrets.values_mut().for_each(|v| *v = KEPT.into());
    let mut v = json!(s);
    v.as_object_mut().map(|m| m.remove("apis"));
    v
}

/// `{{secret.name}}`, and nothing else.
fn is_name(v: &str) -> bool {
    v.strip_prefix("{{secret.").and_then(|v| v.strip_suffix("}}")).is_some_and(|n| n.chars().all(openbot_core::expr::is_name_char))
}

async fn settings(State(app): State<App>, Owner(_): Owner) -> Json<Value> {
    Json(json!({
        "settings": masked(&app), "apis": app.apis(), "languages": language_list(&app), "models": models::list(&app),
        "status": app.channels.status(), "programs": { "ffmpeg": voice::program("ffmpeg").is_some(), "espeak": voice::program("espeak-ng").is_some(), "pdftotext": voice::program("pdftotext").is_some() },
        "chat": app.chat_connection().await.map(|c| json!({ "id": c.id, "api": c.api, "url": c.values.get("url") })),
        "mailer": mail::connection(&app).map(|c| c.id),
    }))
}

/// Every language with a file, and what listens to and speaks it.
fn language_list(app: &App) -> Vec<Value> {
    let (packs, s) = (app.packs(), app.settings());
    let have = models::installed(&app.models_dir());
    let total = packs.get("en").strings.len();
    packs
        .all()
        .map(|p| {
            let said = p.strings.values().filter(|t| !t.is_empty()).count();
            json!({
                "code": p.code, "name": p.name, "native": p.native, "rtl": p.rtl, "script": p.script, "draft": p.draft, "missing": total - said.min(total),
                "builtin": Packs::is_builtin(&p.code), "changed": s.languages.iter().any(|l| l.code == p.code) && Packs::is_builtin(&p.code),
                "listen": voice::choose_among(app, &have, "stt", &p.code).map(|e| e.name().to_string()),
                "speak": voice::choose_among(app, &have, "tts", &p.code).map(|e| e.name().to_string()),
            })
        })
        .collect()
}

/// Languages for the editor, which editors need without seeing the rest of the settings.
async fn languages(State(app): State<App>, Operator(_): Operator) -> Json<Value> {
    let list = language_list(&app);
    let s = app.settings();
    let connections: Vec<Value> = s
        .connections
        .iter()
        .filter_map(|c| Some((c, app.api(&c.api).ok()?)))
        .map(|(c, d)| json!({ "id": c.id, "name": c.name, "kind": d.kind, "api": c.api, "bot": c.bot, "enabled": c.enabled }))
        .collect();
    Json(json!({
        "languages": list, "model": app.chat_connection().await.is_some(), "meaning": s.meaning && crate::meaning::installed(&app).is_some(),
        "translator": s.translator != "off" && (connections.iter().any(|c| c["kind"] == "translate" && c["enabled"] == true) || app.chat_connection().await.is_some()),
        "mail": mail::connection(&app).is_some(), "connections": connections,
        "secrets": signin::names(&app), "teams": s.teams, "replies": s.replies, "public": !s.public_url.is_empty(),
    }))
}

/// Changes simple settings. Lists have their own calls below.
async fn set_settings(State(app): State<App>, Owner(me): Owner, Json(patch): Json<Value>) -> Result<Json<Value>> {
    let allowed = [
        "chat",
        "voices",
        "denoise",
        "lan",
        "lanPort",
        "publicPort",
        "publicUrl",
        "apiHosts",
        "folders",
        "keepDays",
        "parallel",
        "phonePort",
        "secrets",
        "teams",
        "replies",
        "translator",
        "mailer",
        "meaning",
        "backups",
    ];
    let keys: Vec<String> = patch.as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
    if let Some(k) = keys.iter().find(|k| !allowed.contains(&k.as_str())) {
        return Err(Error::bad(format!("\"{k}\" can't be set here.")));
    }
    app.change(|s| {
        let mut v = serde_json::to_value(&*s)?;
        for (k, x) in patch.as_object().into_iter().flatten() {
            v[k] = x.clone();
        }
        let mut new: Settings = serde_json::from_value(v)?;
        // The mark stands for "as before".
        for (k, v) in new.secrets.iter_mut().filter(|(_, v)| *v == KEPT) {
            *v = s.secrets.get(k).cloned().unwrap_or_default();
        }
        new.secrets.retain(|k, v| !v.is_empty() && k.chars().all(openbot_core::expr::is_name_char));
        if let Some(k) = new.secrets.keys().find(|k| !s.secrets.contains_key(*k) && s.connection(k).is_some()) {
            return Err(Error::bad(format!("There is a sign-in named \"{k}\" already.")));
        }
        let ports = [app.options.port, new.lan_port, new.public_port];
        if new.lan_port == app.options.port || (new.public_port != 0 && (new.public_port == new.lan_port || new.public_port == app.options.port)) {
            return Err(Error::bad(format!("Choose ports that are different from each other ({ports:?}).")));
        }
        *s = new;
        s.public_url = s.public_url.trim().trim_end_matches('/').into();
        s.voices.values_mut().for_each(|v| v.speed = v.speed.clamp(0.4, 2.5));
        Ok(())
    })
    .await?;
    app.db().log(&me.name, "changed settings", &keys.join(", "));
    Ok(Json(json!({ "ok": true })))
}

async fn save_connection(State(app): State<App>, Owner(me): Owner, Json(mut c): Json<Connection>) -> Result<Json<Value>> {
    let def = app.api(&c.api)?;
    if c.name.trim().is_empty() {
        c.name.clone_from(&def.name);
    }
    if def.kind == "channel" && c.enabled {
        bots::must_exist(&app, &c.bot).map_err(|_| Error::bad("Choose which bot answers."))?;
    }
    let old = app.settings().connection(&c.id).cloned();
    let new = old.is_none();
    if def.kind == "signin" && new {
        // Bots know it by this name.
        let wanted = if c.id.is_empty() { crate::tools::slug(&c.name) } else { c.id.chars().filter(|x| openbot_core::expr::is_name_char(*x)).collect() };
        let taken = signin::names(&app);
        c.id = (1..).map(|n| if n == 1 { wanted.clone() } else { format!("{wanted}_{n}") }).find(|n| !taken.contains(n) && !n.is_empty()).unwrap_or_default();
    } else if c.id.is_empty() {
        c.id = random_id()[..16].into();
    }
    for f in &def.fields {
        let v = c.values.entry(f.key.clone()).or_default();
        if v == KEPT {
            *v = old.as_ref().and_then(|o| o.values.get(&f.key)).cloned().unwrap_or_default();
        }
        if v.is_empty() && !f.generate.is_null() {
            let r = random_id();
            *v = if f.generate == "uuid" { format!("{}-{}-4{}-a{}-{}", &r[..8], &r[8..12], &r[13..16], &r[17..20], &r[20..]) } else { r[..24].into() };
        }
        if f.required && c.enabled && v.trim().is_empty() {
            return Err(Error::bad(format!("Fill in \"{}\".", f.label)));
        }
    }
    let id = c.id.clone();
    app.db().log(&me.name, if new { "added connection" } else { "changed connection" }, &c.name);
    app.change(|s| {
        match s.connections.iter_mut().find(|x| x.id == c.id) {
            Some(slot) => *slot = c,
            None => {
                // The first model server added is the one to use.
                if def.kind == "chat" && ["", "off"].contains(&s.chat.as_str()) {
                    s.chat.clone_from(&c.id);
                }
                s.connections.push(c);
            }
        }
        Ok(())
    })
    .await?;
    Ok(Json(json!({ "id": id })))
}

async fn remove_connection(State(app): State<App>, Owner(me): Owner, Path(id): Path<String>) -> Result<Json<Value>> {
    let name = app.settings().connection(&id).map(|c| c.name.clone()).ok_or_else(|| Error::missing("That connection"))?;
    app.change(|s| {
        s.connections.retain(|c| c.id != id);
        if s.chat == id {
            s.chat.clear();
        }
        Ok(())
    })
    .await?;
    signin::forget(&app, &id)?;
    app.db().log(&me.name, "removed connection", &name);
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct Probe {
    connection: Connection,
    /// Try an edited definition before saving it.
    #[serde(default)]
    def: Option<ApiDef>,
}

impl Probe {
    fn resolve(self, app: &App) -> Result<(Connection, ApiDef)> {
        let mut c = self.connection;
        let def = match self.def {
            Some(d) => {
                d.check()?;
                d
            }
            None => app.api(&c.api)?,
        };
        if let Some(old) = app.settings().connection(&c.id) {
            for (k, v) in c.values.iter_mut().filter(|(_, v)| *v == KEPT) {
                *v = old.values.get(k).cloned().unwrap_or_default();
            }
        }
        Ok((c, def))
    }
}

/// Tries a connection: asks for its models, or who it is.
async fn try_connection(State(app): State<App>, Owner(_): Owner, Json(body): Json<Probe>) -> Result<Json<Value>> {
    let (c, def) = body.resolve(&app)?;
    let vars = api::values(&app, &def, &c).await;
    let mask = |e: Error| Error { text: api::mask(&e.text, &def, &vars), ..e };
    if let Some(call) = def.calls.get("models") {
        let reply = api::call(&app, call, &vars, api::Files::new()).await.map_err(mask)?;
        let list = api::pick(call, "list", &vars, "response", &reply);
        let n = list.as_array().map_or(0, Vec::len);
        let found = format!("Connected, with {n} {}.", if n == 1 { "model" } else { "models" });
        // A list says little. Unless it is only for finding by meaning, the model has to answer as well.
        let chosen = vars.get("model").is_some_and(|m| !openbot_core::expr::is_empty(m));
        let speaks = chosen || list.as_array().into_iter().flatten().any(|m| !api::is_embedder(&openbot_core::expr::to_text(m)));
        if def.kind != "chat" || !def.calls.contains_key("chat") || !speaks {
            return Ok(Json(json!({ "text": found, "models": list })));
        }
        return Ok(Json(match crate::llm::trial(&app, &def, &c).await.map_err(mask) {
            Ok((said, set)) => json!({ "text": format!("{found} {said}"), "models": list, "values": set.map(|[k, v]| json!({ k: v })) }),
            Err(e) => json!({ "text": format!("{found} But the model didn't answer: {}", e.text), "models": list, "failed": true }),
        }));
    }
    if def.kind == "chat" {
        let (said, set) = crate::llm::trial(&app, &def, &c).await.map_err(mask)?;
        return Ok(Json(json!({ "text": said, "values": set.map(|[k, v]| json!({ k: v })) })));
    }
    let own = match def.kind.as_str() {
        "mcp" => Some(mcp::about(&app, &def, &c).await),
        "database" => Some(sql::about(&app, &def, &c).await),
        "mailbox" => Some(mailbox::about(&app, &def, &c).await),
        _ => None,
    };
    if let Some(said) = own {
        return Ok(Json(json!({ "text": said.map_err(mask)? })));
    }
    if def.kind == "email" && !def.calls.contains_key("test") {
        return Ok(Json(json!({ "text": mail::test(&vars).await? })));
    }
    if def.kind == "translate" && !def.calls.contains_key("test") {
        let mut vars = channels::with_token(&app, &c, &def, vars.clone()).await.map_err(mask)?;
        vars.extend([("from".to_string(), "en".into()), ("to".to_string(), "hi".into()), ("texts".to_string(), json!(["Welcome"]))]);
        let call = def.call("translate")?;
        let reply = api::call(&app, call, &vars, api::Files::new()).await.map_err(mask)?;
        let said = openbot_core::expr::to_text(&api::pick(call, "texts", &vars, "response", &reply)[0]);
        if said.is_empty() {
            return Err(Error::bad("It answered, but there was no translation in the answer."));
        }
        return Ok(Json(json!({ "text": format!("Connected. \"Welcome\" in Hindi: {said}") })));
    }
    let ready = channels::with_token(&app, &c, &def, vars.clone()).await.map_err(mask)?;
    Ok(Json(json!({ "text": channels::test(&app, &def, &ready).await.map_err(mask)? })))
}

/// The models that a server offers, for whoever chooses one in the editor.
async fn models_of(State(app): State<App>, Editor(_): Editor, Query(q): Query<Of>) -> Result<Json<Vec<String>>> {
    Ok(Json(crate::llm::models(&app, &q.server).await?))
}

#[derive(Deserialize)]
struct Of {
    #[serde(default)]
    server: String,
}

/// Sends a short message to see whether email works.
async fn try_mail(State(app): State<App>, Owner(_): Owner, Json(body): Json<Value>) -> Result<Json<Value>> {
    let to = body["to"].as_str().unwrap_or("").to_string();
    mail::send(&app, mail::Mail { to: &to, reply_to: "", subject: "OpenBot Studio", text: "Email from your bots works.", rich: false, files: vec![] }).await?;
    Ok(Json(json!({ "text": format!("Sent to {to}.") })))
}

/// How a connection's channel would write a message, and what the API offers.
async fn openapi() -> Response {
    ([(header::CONTENT_TYPE, "application/json")], include_str!("../openapi.json").replace("{version}", crate::VERSION)).into_response()
}

#[derive(Deserialize)]
struct Preview {
    def: ApiDef,
    #[serde(default)]
    connection: Connection,
    /// A sample of what the service sends.
    #[serde(default)]
    sample: Value,
    #[serde(default)]
    call: String,
}

/// Shows what an edited definition would send, or how it would read a message. Nothing is sent.
async fn preview_api(State(app): State<App>, Owner(_): Owner, Json(body): Json<Preview>) -> Result<Json<Value>> {
    let probe = Probe { connection: body.connection, def: Some(body.def) };
    let (c, def) = probe.resolve(&app)?;
    let mut vars = api::vars(&def, &c);
    if !body.call.is_empty() {
        let example = json!({
            "peer": 12345, "text": "Hello!", "reply": "reply-id", "voice": "voice-id", "media": "media-id", "mime": "audio/ogg", "menu": "Options", "cursor": 1,
            "choices": [{ "id": "a", "label": "First choice" }, { "id": "b", "label": "Second choice" }], "lang": "en", "speed": 1, "texts": ["Hello"],
            "messages": [{ "role": "system", "text": "Be helpful." }, { "role": "user", "text": "Hello!" }], "temperature": 0.3, "maxTokens": 400,
            "links": [{ "label": "Our website", "url": "https://example.org" }], "fileUrl": "https://example.org/picture.jpg", "name": "picture.jpg", "size": 1024, "kind": "image", "caption": "A picture",
            "to": "hi", "from": "en", "first": true, "accessToken": "access-token", "keep": {}, "join": "room", "hookUrl": "https://bots.example.org/hooks/id",
            "replyTo": "", "subject": "Hello", "html": "<p>Hello!</p>",
            "back": signin::back(&app), "state": "state", "challenge": "challenge", "verifier": "verifier", "code": "code", "refresh": "refresh-token", "access": "access-token",
        });
        for (k, v) in example.as_object().into_iter().flatten() {
            vars.entry(k.clone()).or_insert(v.clone());
        }
        let call = def.call(&body.call)?;
        if !call.collect.is_null() {
            let one = api::filled(&call.collect, &vars, vec![])?;
            return Ok(Json(json!({ "request": serde_json::to_string_pretty(&one)? })));
        }
        let r = api::prepare(call, &vars)?;
        let shown = json!({ "method": r.method, "url": r.url, "headers": r.headers.iter().cloned().collect::<BTreeMap<_, _>>(), "body": r.body, "form": r.form.iter().cloned().collect::<BTreeMap<_, _>>() });
        let text = api::mask(&serde_json::to_string_pretty(&shown)?, &def, &vars);
        return Ok(Json(json!({ "request": text })));
    }
    let src = def.read.get("items").map_or("[body]", String::as_str);
    let items = api::read(src, &vars, vec![("body", body.sample.clone())]);
    let read: Vec<Value> = items.as_array().into_iter().flatten().map(|i| json!(channels::understand(&def, &vars, i, &body.sample))).collect();
    Ok(Json(json!({ "messages": read })))
}

async fn save_api(State(app): State<App>, Owner(me): Owner, Json(def): Json<ApiDef>) -> Result<Json<Value>> {
    def.check()?;
    if let Some(shipped) = api::builtin().iter().find(|d| d.id == def.id) {
        if shipped.kind != def.kind {
            return Err(Error::bad("A built-in API keeps its kind. Use another id for a different one."));
        }
    }
    app.db().log(&me.name, "changed API", &def.id);
    app.change(|s| {
        s.apis.insert(def.id.clone(), def);
        Ok(())
    })
    .await?;
    Ok(Json(json!({ "ok": true })))
}

/// Goes back to the built-in definition, or deletes one the user made.
async fn reset_api(State(app): State<App>, Owner(me): Owner, Path(id): Path<String>) -> Result<Json<Value>> {
    let shipped = api::builtin().iter().any(|d| d.id == id);
    if !shipped && app.settings().connections.iter().any(|c| c.api == id) {
        return Err(Error::bad("Remove the connections that use this API first."));
    }
    app.change(|s| {
        s.apis.remove(&id);
        Ok(())
    })
    .await?;
    app.db().log(&me.name, "reset API", &id);
    Ok(Json(json!({ "ok": true })))
}

/// More languages the speech recogniser was trained on, for adding one.
async fn known_languages(Editor(_): Editor) -> Response {
    ([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "private, max-age=86400")], include_str!("../languages.json")).into_response()
}

async fn language(State(app): State<App>, Editor(_): Editor, Path(code): Path<String>) -> Result<Json<Value>> {
    let packs = app.packs();
    let pack = packs.all().find(|p| p.code == code).ok_or_else(|| Error::missing("That language"))?;
    Ok(Json(json!({ "pack": pack, "original": Packs::original(&code), "english": packs.get("en") })))
}

/// Translates the bot's own phrases into a language. Nothing is saved: a person looks at them first.
/// The body may hold the language as it is on the screen, also when it isn't saved yet.
async fn fill_language(State(app): State<App>, Owner(_): Owner, Path(code): Path<String>, body: Option<Json<Pack>>) -> Result<Json<Value>> {
    let packs = app.packs();
    let given = body.map(|b| b.0).filter(|p| p.code == code);
    let mut pack = given.or_else(|| packs.all().find(|p| p.code == code).cloned()).ok_or_else(|| Error::missing("That language"))?;
    let english = packs.get("en");
    let missing: Vec<(&String, &String)> = english.strings.iter().filter(|(k, _)| pack.strings.get(*k).is_none_or(String::is_empty)).collect();
    let words = [
        ("yes", ["yes", "yes please", "okay", "sure", "correct"], pack.yes.is_empty()),
        ("no", ["no", "no thanks", "not now", "never", "wrong"], pack.no.is_empty()),
        ("exit", ["goodbye", "stop", "that's all", "nothing else", "exit"], pack.exit.is_empty()),
        ("greet", ["hello", "hi", "good morning", "good evening", "how are you"], pack.greet.is_empty()),
        ("thank", ["thank you", "thanks", "thanks a lot", "many thanks", "thank you very much"], pack.thank.is_empty()),
    ];
    let mut texts: Vec<String> = missing.iter().map(|(_, v)| v.to_string()).collect();
    texts.extend(words.iter().filter(|w| w.2).flat_map(|w| w.1).map(String::from));
    if texts.is_empty() {
        return Ok(Json(json!({ "pack": pack })));
    }
    let mut done = crate::translate::many(&app, "en", &code, texts).await?.into_iter();
    for ((key, _), text) in missing.iter().zip(done.by_ref()) {
        pack.strings.insert(key.to_string(), text);
    }
    for (name, list, _) in words.iter().filter(|w| w.2) {
        let mut said: Vec<String> = done.by_ref().take(list.len()).map(|t| t.trim_end_matches(['.', '!', '।', '。']).to_lowercase()).collect();
        said.dedup();
        match *name {
            "yes" => pack.yes = said,
            "no" => pack.no = said,
            "greet" => pack.greet = said,
            "thank" => pack.thank = said,
            _ => pack.exit = said,
        }
    }
    pack.draft = true;
    Ok(Json(json!({ "pack": pack })))
}

async fn save_language(State(app): State<App>, Owner(me): Owner, Json(mut p): Json<Pack>) -> Result<Json<Value>> {
    let ok = (2..=12).contains(&p.code.len()) && p.code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !ok || p.name.trim().is_empty() || p.native.trim().is_empty() {
        return Err(Error::bad("Give the language a code such as ta, its English name and its own name."));
    }
    if let Some(d) = &mut p.dates {
        for (list, most) in [(&mut d.months, 12), (&mut d.short, 12), (&mut d.days, 7), (&mut d.near, 4), (&mut d.units, 4)] {
            list.truncate(most);
        }
        if d.long.trim().is_empty() {
            d.long = "{d} {month} {y}".into();
        }
    }
    if let Some(n) = &mut p.numbers {
        // Either every number up to 99, or the ten digits.
        n.words.truncate(if n.words.len() >= 100 { 100 } else { 10 });
        let none = n.words.is_empty() && !n.more.is_empty();
        if !none && n.words.len() < 10 || n.words.iter().any(|w| w.trim().is_empty()) {
            return Err(Error::bad("Write all numbers from 0 to 9, or from 0 to 99, one on each line."));
        }
    }
    app.db().log(&me.name, "saved language", &p.code);
    app.change(|s| {
        s.languages.retain(|x| x.code != p.code);
        s.languages.push(p);
        Ok(())
    })
    .await?;
    Ok(Json(json!({ "ok": true })))
}

async fn remove_language(State(app): State<App>, Owner(me): Owner, Path(code): Path<String>) -> Result<Json<Value>> {
    app.change(|s| {
        s.languages.retain(|x| x.code != code);
        Ok(())
    })
    .await?;
    app.db().log(&me.name, "removed language", &code);
    Ok(Json(json!({ "ok": true })))
}

// ---- Voice tools -------------------------------------------------------------------------------

#[derive(Deserialize)]
struct Lang {
    lang: String,
}

async fn try_speech(State(app): State<App>, Editor(_): Editor, Json(body): Json<Value>) -> Result<Response> {
    let text: String = body["text"].as_str().unwrap_or("").chars().take(500).collect();
    let wav = voice::speak(&app, body["lang"].as_str().unwrap_or("en"), &text).await?;
    Ok(([(header::CONTENT_TYPE, "audio/wav")], wav).into_response())
}

async fn try_listening(State(app): State<App>, Editor(_): Editor, Query(q): Query<Lang>, body: Bytes) -> Result<Json<Value>> {
    let at = std::time::Instant::now();
    let text = voice::listen(&app, &q.lang, &body).await?;
    Ok(Json(json!({ "text": text, "ms": at.elapsed().as_millis() as u64 })))
}

async fn get_model(State(app): State<App>, Owner(me): Owner, Path(id): Path<String>, Json(body): Json<Value>) -> Result<Json<Value>> {
    models::download(&app, &id, body["url"].as_str().map(String::from))?;
    app.db().log(&me.name, "downloaded model", &id);
    Ok(Json(json!({ "ok": true })))
}

/// Installs a model from a file that is already on this computer.
async fn import_model(State(app): State<App>, Owner(me): Owner, Json(body): Json<Value>) -> Result<Json<Value>> {
    let path = PathBuf::from(body["path"].as_str().unwrap_or(""));
    if !path.is_file() {
        return Err(Error::bad("There is no file at that path on the computer running OpenBot."));
    }
    let dir = app.models_dir();
    let lang = body["language"].as_str().unwrap_or("").to_string();
    let model = tokio::task::spawn_blocking(move || models::import(&dir, &path, &lang)).await??;
    app.engines.forget();
    app.db().log(&me.name, "imported model", &model.name);
    app.tell(json!({ "t": "models" }));
    Ok(Json(json!(model)))
}

#[derive(Deserialize)]
struct Named {
    name: String,
    #[serde(default)]
    language: String,
}

/// Installs a model sent by the browser, for when the file isn't on the computer running OpenBot.
async fn upload_model(State(app): State<App>, Owner(me): Owner, Query(q): Query<Named>, body: Body) -> Result<Json<Value>> {
    let name = q.name.rsplit(['/', '\\']).next().unwrap_or("").to_string();
    let root = app.models_dir();
    let dir = root.join(format!(".upload-{}", random_id()));
    tokio::fs::create_dir_all(&dir).await?;
    let path = dir.join(if name.is_empty() { "model" } else { &name });
    let save = async {
        let mut file = tokio::fs::File::create(&path).await?;
        let mut parts = body.into_data_stream();
        let mut size = 0u64;
        while let Some(part) = parts.next().await {
            let part = part.map_err(|_| Error::bad("The upload was interrupted."))?;
            size += part.len() as u64;
            if size > MAX_MODEL {
                return Err(Error::bad("Use a file under 8 GB."));
            }
            file.write_all(&part).await?;
        }
        file.sync_all().await?;
        let from = path.clone();
        let lang = q.language.clone();
        tokio::task::spawn_blocking(move || models::import(&root, &from, &lang)).await?
    };
    let result = save.await;
    let _ = tokio::fs::remove_dir_all(&dir).await;
    let model = result?;
    app.engines.forget();
    app.db().log(&me.name, "imported model", &model.name);
    app.tell(json!({ "t": "models" }));
    Ok(Json(json!(model)))
}

async fn remove_model(State(app): State<App>, Owner(me): Owner, Path(id): Path<String>) -> Result<Json<Value>> {
    models::remove(&app, &id)?;
    app.db().log(&me.name, "removed model", &id);
    app.tell(json!({ "t": "models" }));
    Ok(Json(json!({ "ok": true })))
}

async fn cancel_job(State(app): State<App>, Owner(_): Owner, Path(id): Path<String>) -> Json<Value> {
    app.cancel_job(&id);
    Json(json!({ "ok": true }))
}

// ---- Storage -----------------------------------------------------------------------------------

fn describe(folders: &Folders) -> Value {
    let one = |k: Kind| {
        let dir = folders.get(k);
        json!({ "path": dir, "size": storage::size(dir), "free": storage::free(dir), "available": dir.exists() })
    };
    json!({ "projects": one(Kind::Projects), "models": one(Kind::Models), "chosen": folders.chosen, "default": storage::default_root() })
}

async fn storage_info(State(app): State<App>, Owner(_): Owner) -> Result<Json<Value>> {
    let folders = app.folders();
    Ok(Json(tokio::task::spawn_blocking(move || describe(&folders)).await?))
}

#[derive(Deserialize)]
struct At {
    #[serde(default)]
    path: String,
}

async fn storage_browse(Owner(_): Owner, Query(q): Query<At>) -> Result<Json<Value>> {
    let at = (!q.path.is_empty()).then(|| PathBuf::from(q.path));
    Ok(Json(storage::browse(at.as_deref())?))
}

#[derive(Deserialize)]
struct Where {
    kind: Kind,
    to: PathBuf,
    /// move, or fresh to leave the old files where they are
    #[serde(default)]
    mode: String,
}

async fn storage_plan(State(app): State<App>, Owner(_): Owner, Json(body): Json<Where>) -> Result<Json<Value>> {
    let folders = app.folders();
    Ok(Json(json!(tokio::task::spawn_blocking(move || storage::plan(&folders, body.kind, &body.to)).await?)))
}

/// Confirms the folders in use, so a missing drive is noticed next time.
async fn storage_keep(State(app): State<App>, Owner(_): Owner) -> Result<Json<Value>> {
    let mut folders = app.folders();
    folders.save()?;
    app.switch(folders)?;
    Ok(Json(json!({ "ok": true })))
}

async fn storage_move(State(app): State<App>, Owner(me): Owner, Json(body): Json<Where>) -> Result<Json<Value>> {
    let old = app.folders();
    let (kind, to) = (body.kind, body.to);
    let plan = storage::plan(&old, kind, &to);
    if let Some(problem) = plan.problem {
        return Err(Error::bad(problem));
    }
    let copy = !plan.reuse && body.mode != "fresh";
    let mut job = app.start_job(&format!("storage-{}", kind.name()), "storage", &format!("Moving the {} folder", kind.name()))?;
    let app2 = app.clone();
    tokio::spawn(async move {
        let app = app2;
        let work = app.clone();
        app.moving.store(kind == Kind::Projects, Ordering::Relaxed);
        let result = tokio::task::spawn_blocking(move || -> Result<()> {
            // Let running requests finish before the database is copied.
            std::thread::sleep(Duration::from_millis(if kind == Kind::Projects { 600 } else { 0 }));
            work.engines.forget();
            let from = old.get(kind).to_path_buf();
            if copy {
                if kind == Kind::Projects {
                    work.db().flush()?;
                }
                storage::copy(&from, &to, kind, |done, total| {
                    job.progress(done, total);
                })?;
            }
            let arrived = if copy { storage::arrived(&from, &to).unwrap_or_default() } else { vec![] };
            let mut new = old.clone();
            match kind {
                Kind::Projects => new.projects.clone_from(&to),
                Kind::Models => new.models.clone_from(&to),
            }
            new.chosen = true;
            let ready = if copy { Ok(()) } else { std::fs::create_dir_all(&to).map_err(Error::from).and_then(|()| new.open(kind)) };
            let result = ready.and_then(|()| {
                work.switch(new.clone())?;
                new.save()
            });
            if result.is_ok() && copy {
                // Only now, with everything checked and in use in the new place.
                if let Err(e) = storage::remove_moved(&from, &arrived, kind) {
                    tracing::warn!("the old folder {} couldn't be emptied: {e}", from.display());
                }
            }
            job.finish(&result);
            result
        })
        .await;
        app.moving.store(false, Ordering::Relaxed);
        if matches!(result, Ok(Ok(()))) {
            app.db().log(&me.name, "changed folder", &format!("{}: {}", kind.name(), app.folders().get(kind).display()));
        }
        app.channels.sync(&app).await;
        app.tell(json!({ "t": "storage" }));
    });
    Ok(Json(json!({ "ok": true })))
}

// ---- Routes ------------------------------------------------------------------------------------

/// What anyone may reach: bot pages, the conversation API and webhooks.
fn public_routes() -> Router<App> {
    Router::new()
        .route("/b/{bot}", get(chat))
        .route("/k/{bot}", get(chat))
        .route("/w/{bot}", get(chat))
        .route("/api/health", get(health))
        .route("/api/openapi.json", get(openapi))
        .route("/metrics", get(stats::metrics))
        .route("/api/v1/bots", get(visitor::bots_live))
        .route("/api/v1/bots/{bot}", get(visitor::bot_config))
        .route("/api/v1/bots/{bot}/button", get(visitor::button_look))
        .route("/api/v1/bots/{bot}/media/{id}", get(bots::asset))
        .route("/api/v1/bots/{bot}/sessions", post(visitor::begin).options(visitor::preflight))
        .route("/api/v1/sessions/{id}", get(visitor::history))
        .route("/api/v1/sessions/{id}/messages", post(visitor::message).options(visitor::preflight))
        .route("/api/v1/sessions/{id}/audio", post(visitor::audio).options(visitor::preflight).layer(DefaultBodyLimit::max(24 << 20)))
        .route("/api/v1/sessions/{id}/files", post(visitor::upload).options(visitor::preflight).layer(DefaultBodyLimit::max(visitor::MAX_FILE + 1024)))
        .route("/api/v1/sessions/{id}/rating", post(visitor::rating).options(visitor::preflight))
        .route("/api/v1/sessions/{id}/events", post(visitor::event))
        .route("/api/v1/sessions/{id}/speech", post(visitor::speech).options(visitor::preflight))
        .route("/api/v1/sessions/{id}/ws", get(visitor::socket))
        .route("/api/v1/files/{id}", get(visitor::file))
        .route("/hooks/{id}", get(channels::hook_check).post(channels::hook_receive))
        .route("/signin/back", get(signin::come_back))
        .route("/run/{bot}/{routine}", any(runs::called).layer(DefaultBodyLimit::max(20 << 20)))
        .route("/run/{bot}/{routine}/{token}", any(runs::called).layer(DefaultBodyLimit::max(20 << 20)))
        .route("/go/{id}/{token}", get(runs::go_on).post(runs::go_on))
        .route("/form/{bot}/{routine}", get(forms::show).post(forms::send).layer(DefaultBodyLimit::max(forms::MAX_FORM)))
        .route("/decide/{id}/{token}", get(forms::ask).post(forms::settle))
        .route("/mcp/{bot}", any(share::serve).layer(DefaultBodyLimit::max(20 << 20)))
        .route("/mcp/{bot}/{token}", any(share::serve).layer(DefaultBodyLimit::max(20 << 20)))
        .route("/api/v1/bots/{bot}/flows/{flow}/run", post(runs::api_flow).layer(DefaultBodyLimit::max(20 << 20)))
        .route("/api/v1/bots/{bot}/flows/{flow}/many", post(runs::api_many).layer(DefaultBodyLimit::max(40 << 20)))
        .route("/api/v1/bots/{bot}/agents/{agent}/run", post(runs::api_agent).layer(DefaultBodyLimit::max(20 << 20)))
        .route("/api/v1/bots/{bot}/runs/{id}", get(runs::api_run))
        .route("/api/deploy", get(publish::deploy_check).put(publish::receive).layer(DefaultBodyLimit::max(publish::MAX_BUNDLE)))
        .fallback(file)
}

/// The studio and everything behind a sign-in.
fn studio_routes() -> Router<App> {
    Router::new()
        .route("/", get(studio))
        .route("/test/{bot}", get(tester))
        .route("/api/me", get(me))
        .route("/api/login", post(auth::login))
        .route("/api/logout", post(auth::logout))
        .route("/api/invite", post(auth::accept))
        .route("/api/me/password", post(auth::set_password))
        .route("/api/me/codes", post(auth::second_on).delete(auth::second_off))
        .route("/api/colleagues", get(auth::colleagues))
        .route("/api/keys", get(auth::keys).post(auth::add_key))
        .route("/api/keys/{id}", delete(auth::remove_key))
        .route("/api/hooks", post(hooks::save))
        .route("/api/hooks/{id}", get(hooks::deliveries).post(hooks::test).delete(hooks::remove))
        .route("/api/backups", get(backup::list).post(backup::create).put(backup::upload).layer(DefaultBodyLimit::disable()))
        .route("/api/backups/{name}", get(backup::download).post(backup::restore).delete(backup::delete))
        .route("/api/memory", get(translate::memory).put(translate::correct))
        .route("/api/mail/test", post(try_mail))
        .route("/api/users", get(auth::users).post(auth::add_user))
        .route("/api/users/{id}", put(auth::edit_user).delete(auth::remove_user))
        .route("/api/activity", get(auth::activity))
        .route("/api/ws", get(bots::socket))
        .route("/api/places", get(places))
        .route("/api/languages", get(languages).post(save_language))
        .route("/api/languages/known", get(known_languages))
        .route("/api/languages/{code}", get(language).delete(remove_language))
        .route("/api/languages/{code}/fill", post(fill_language))
        .route("/api/settings", get(settings).put(set_settings))
        .route("/api/connections", post(save_connection))
        .route("/api/connections/test", post(try_connection))
        .route("/api/connections/{id}", delete(remove_connection))
        .route("/api/signins", get(signin::list))
        .route("/api/signins/find", post(signin::discover))
        .route("/api/signins/{id}", post(signin::begin).put(signin::finish).delete(signin::leave))
        .route("/api/apis", post(save_api))
        .route("/api/apis/preview", post(preview_api))
        .route("/api/apis/{id}", delete(reset_api))
        .route("/api/models/of", get(models_of))
        .route("/api/models/import", post(import_model))
        .route("/api/models/upload", post(upload_model))
        .route("/api/models/{id}", post(get_model).delete(remove_model))
        .route("/api/jobs/{id}", delete(cancel_job))
        .route("/api/voice/speak", post(try_speech))
        .route("/api/voice/listen", post(try_listening).layer(DefaultBodyLimit::max(24 << 20)))
        .route("/api/storage", get(storage_info))
        .route("/api/storage/browse", get(storage_browse))
        .route("/api/storage/plan", post(storage_plan))
        .route("/api/storage/keep", post(storage_keep))
        .route("/api/storage/move", post(storage_move))
        .route("/api/expression", post(bots::check_expression))
        .route("/api/functions", get(bots::functions))
        .route("/api/bots", get(bots::list).post(bots::create))
        .route("/api/bots/import", post(import::import).layer(DefaultBodyLimit::max(publish::MAX_BUNDLE)))
        .route("/api/bots/{bot}", get(bots::get).delete(bots::delete))
        .route("/api/bots/{bot}/problems", get(bots::problems))
        .route("/api/bots/{bot}/translate", post(translate::fill))
        .route("/api/bots/{bot}/history", get(history::list))
        .route("/api/bots/{bot}/history/{n}", get(history::get).post(history::change))
        .route("/api/bots/{bot}/comments", get(history::comments).post(history::comment))
        .route("/api/bots/{bot}/comments/{id}", put(history::edit_comment))
        .route("/api/bots/{bot}/tables", get(tables::list).post(tables::create))
        .route("/api/bots/{bot}/tables/{id}", put(tables::edit).delete(tables::delete))
        .route("/api/bots/{bot}/tables/{id}/rows", get(tables::read).post(tables::put).delete(tables::remove))
        .route("/api/bots/{bot}/tables/{id}/csv", get(tables::export).post(tables::import).layer(DefaultBodyLimit::max(40 << 20)))
        .route("/api/bots/{bot}/tests/run", post(testing::run_all))
        .route("/api/bots/{bot}/tests/{id}/run", post(testing::run_one))
        .route("/api/templates", get(bots::templates))
        .route("/api/bots/{bot}/offers", get(share::about))
        .route("/api/bots/{bot}/address", post(runs::renew))
        .route("/api/bots/{bot}/agents/draft", post(draft::agent))
        .route("/api/bots/{bot}/agents/{agent}/tools", get(draft::offered))
        .route("/api/bots/{bot}/prompt", post(draft::prompt))
        .route("/api/bots/{bot}/run", post(runs::try_out).layer(DefaultBodyLimit::max(20 << 20)))
        .route("/api/bots/{bot}/runs", get(runs::runs))
        .route("/api/bots/{bot}/runs/{id}", get(runs::run))
        .route("/api/bots/{bot}/runs/{id}/stop", post(runs::stop))
        .route("/api/bots/{bot}/routines", get(runs::routines))
        .route("/api/tools/services", get(tools::services))
        .route("/api/tools/read", post(tools::read).layer(DefaultBodyLimit::max(40 << 20)))
        .route("/api/bots/{bot}/tools/check", post(tools::check))
        .route("/api/bots/{bot}/tools/try", post(tools::try_out))
        .route("/api/bots/{bot}/misses", get(improve::list).post(improve::settle))
        .route("/api/bots/{bot}/understanding", get(improve::report).post(improve::try_out))
        .route("/api/bots/{bot}/people", get(inbox::people))
        .route("/api/bots/{bot}/people/csv", get(inbox::export_people))
        .route("/api/bots/{bot}/people/{id}", put(inbox::edit_person).delete(inbox::delete_person))
        .route("/api/bots/{bot}/people/{id}/data", get(inbox::export_person))
        .route("/api/bots/{bot}/broadcast", post(inbox::broadcast))
        .route("/api/bots/{bot}/conversations/csv", get(inbox::export))
        .route("/api/bots/{bot}/media", post(bots::add_asset).layer(DefaultBodyLimit::max(64 << 20)))
        .route("/api/bots/{bot}/docs", get(knowledge::list).post(knowledge::add).layer(DefaultBodyLimit::max(knowledge::MAX_FILE)))
        .route("/api/bots/{bot}/docs/{id}", get(knowledge::passages).put(knowledge::edit).post(knowledge::refresh).delete(knowledge::remove))
        .route("/api/bots/{bot}/pages", post(knowledge::add_page))
        .route("/api/bots/{bot}/search", get(knowledge::search))
        .route("/api/bots/{bot}/versions", get(publish::versions))
        .route("/api/bots/{bot}/publish", post(publish::publish).delete(publish::unpublish))
        .route("/api/bots/{bot}/revert", post(publish::revert))
        .route("/api/bots/{bot}/export", get(publish::export))
        .route("/api/bots/{bot}/site", get(publish::site))
        .route("/api/bots/{bot}/site/limits", get(publish::site_limits))
        .route("/api/bots/{bot}/kit", get(publish::kit))
        .route("/api/bots/{bot}/deploy", post(publish::deploy))
        .route("/api/bots/{bot}/stats", get(stats::report))
        .route("/api/targets", get(publish::targets).post(publish::add_target))
        .route("/api/targets/{id}", delete(publish::remove_target))
        .route("/api/conversations", get(inbox::conversations))
        .route("/api/conversations/{id}", get(inbox::conversation).post(inbox::act).delete(inbox::forget))
}

pub fn router(app: &App, public_only: bool) -> Router {
    let mut routes = public_routes();
    if !public_only {
        routes = routes.merge(studio_routes());
    }
    routes.layer(middleware::from_fn_with_state(app.clone(), guard)).with_state(app.clone())
}

// ---- Listening ---------------------------------------------------------------------------------

pub struct Running {
    pub app: App,
    pub address: SocketAddr,
    handle: axum_server::Handle,
}

impl Running {
    /// The address that opens the studio, signed in, on this computer. A public server may have none.
    pub fn studio_url(&self) -> Option<String> {
        Some(format!("http://127.0.0.1:{}/#key={}", self.app.options.studio_port()?, self.app.owner_key))
    }

    pub async fn stop(self) {
        self.app.channels.stop();
        self.handle.graceful_shutdown(Some(Duration::from_secs(3)));
        let _ = self.app.db().flush();
    }
}

/// Opens the app and starts serving it.
pub async fn serve(mut options: Options, folders: Folders) -> Result<Running> {
    // ring needs no C toolchain, unlike the alternative.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let taken = |at: SocketAddr, e: std::io::Error| Error::bad(format!("Port {} can't be used: {e}", at.port()));
    // Take the port first: a second copy must not touch the first one's files.
    let wanted = SocketAddr::from((options.host, options.port));
    let listener = match std::net::TcpListener::bind(wanted) {
        Ok(l) => l,
        // The desktop app can live on any port; a server was asked for this one.
        Err(e) if options.desktop && e.kind() == std::io::ErrorKind::AddrInUse => std::net::TcpListener::bind((options.host, 0))?,
        Err(e) => return Err(taken(wanted, e)),
    };
    let address = listener.local_addr()?;
    options.port = address.port();
    let studio = match options.studio.filter(|_| options.public_only) {
        Some(at) => {
            let l = std::net::TcpListener::bind(at).map_err(|e| taken(at, e))?;
            l.set_nonblocking(true)?;
            options.studio = Some(l.local_addr()?);
            Some(l)
        }
        None => None,
    };
    let app = App::open(options.clone(), folders)?;
    if let Some(dir) = &options.import {
        publish::import_folder(&app, dir).await?;
    }
    runs::wake_up(&app)?;
    listener.set_nonblocking(true)?;
    let handle = axum_server::Handle::new();
    let service = router(&app, options.public_only).into_make_service_with_connect_info::<SocketAddr>();
    let server = axum_server::from_tcp(listener).handle(handle.clone()).serve(service);
    tokio::spawn(async move {
        if let Err(e) = server.await {
            tracing::error!("server: {e}");
        }
    });
    if let Some(l) = studio {
        let service = router(&app, false).into_make_service_with_connect_info::<SocketAddr>();
        tokio::spawn(axum_server::from_tcp(l).handle(handle.clone()).serve(service));
    }
    tokio::spawn(runtime::watch(app.clone()));
    tokio::spawn(signin::watch(app.clone()));
    app.channels.sync(&app).await;
    if !options.public_only {
        tokio::spawn(extra_ports(app.clone()));
    }
    Ok(Running { app, address, handle })
}

/// Opens and closes the network and public ports as the settings change.
async fn extra_ports(app: App) {
    let mut news = app.news.subscribe();
    let mut lan: Option<(u16, axum_server::Handle)> = None;
    let mut public: Option<(u16, axum_server::Handle)> = None;
    loop {
        let s = app.settings();
        let want = s.lan.then_some(s.lan_port);
        if lan.as_ref().map(|l| l.0) != want {
            if let Some((_, h)) = lan.take() {
                app.channels.forget("lan");
                h.shutdown();
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            if let Some(port) = want {
                match open_lan(&app, port).await {
                    Ok(h) => {
                        lan = Some((port, h));
                        app.channels.note(&app, "lan", "ok", "");
                    }
                    Err(e) => app.channels.note(&app, "lan", "error", format!("Port {port} can't be opened: {e}")),
                }
            }
        }
        let want = (s.public_port != 0).then_some(s.public_port);
        if public.as_ref().map(|l| l.0) != want {
            if let Some((_, h)) = public.take() {
                app.channels.forget("public");
                h.shutdown();
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            if let Some(port) = want {
                match std::net::TcpListener::bind(("127.0.0.1", port)).and_then(|l| l.set_nonblocking(true).map(|()| l)) {
                    Ok(listener) => {
                        let handle = axum_server::Handle::new();
                        let service = router(&app, true).into_make_service_with_connect_info::<SocketAddr>();
                        tokio::spawn(axum_server::from_tcp(listener).handle(handle.clone()).serve(service));
                        public = Some((port, handle));
                        app.channels.note(&app, "public", "ok", "");
                    }
                    Err(e) => app.channels.note(&app, "public", "error", format!("Port {port} can't be opened: {e}")),
                }
            }
        }
        loop {
            match news.recv().await {
                Ok(m) if &*m == "{\"t\":\"settings\"}" => break,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                Err(_) => break,
                Ok(_) => {}
            }
        }
    }
}

/// The network port uses HTTPS, because browsers only allow the microphone on secure pages.
async fn open_lan(app: &App, port: u16) -> Result<axum_server::Handle> {
    let names: Vec<String> = addresses().into_iter().chain(["localhost".into(), "127.0.0.1".into()]).collect();
    let dir = app.folders().projects.join("certificate");
    let (cert, key, list) = (dir.join("cert.pem"), dir.join("key.pem"), dir.join("names.txt"));
    // Keep the certificate while the addresses stay the same, so browsers only ask once.
    if std::fs::read_to_string(&list).ok().as_deref() != Some(&names.join("\n")) || !cert.exists() || !key.exists() {
        let mut params = rcgen::CertificateParams::new(names.clone()).map_err(|e| Error::bad(e.to_string()))?;
        params.distinguished_name.push(rcgen::DnType::CommonName, "OpenBot Studio");
        params.not_before = rcgen::date_time_ymd(2025, 1, 1);
        params.not_after = rcgen::date_time_ymd(2045, 1, 1);
        let pair = rcgen::KeyPair::generate().map_err(|e| Error::bad(e.to_string()))?;
        let made = params.self_signed(&pair).map_err(|e| Error::bad(e.to_string()))?;
        std::fs::create_dir_all(&dir)?;
        std::fs::write(&key, pair.serialize_pem())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::write(&cert, made.pem())?;
        std::fs::write(&list, names.join("\n"))?;
    }
    let tls = RustlsConfig::from_pem_file(cert, key).await?;
    let listener = std::net::TcpListener::bind(("0.0.0.0", port))?;
    listener.set_nonblocking(true)?;
    let handle = axum_server::Handle::new();
    let service = router(app, false).into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(axum_server::from_tcp_rustls(listener, tls).handle(handle.clone()).serve(service));
    Ok(handle)
}

// ---- When the files can't be opened ------------------------------------------------------------

/// A small page that explains what is wrong with the storage folders and lets the owner choose
/// others. Runs only on this computer, until the folders work.
pub async fn repair(port: u16, key: String, folders: Folders, problem: String) -> Result<Folders> {
    use std::sync::{Arc, Mutex};
    struct Fix {
        folders: Mutex<Folders>,
        problem: Mutex<String>,
        key: String,
        done: tokio::sync::Notify,
    }
    type S = State<Arc<Fix>>;
    fn allowed(s: &Fix, h: &HeaderMap) -> Result<()> {
        let given = h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()?.strip_prefix("Bearer ")).unwrap_or("");
        if auth::same(given, &s.key) {
            Ok(())
        } else {
            Err(Error::new(StatusCode::UNAUTHORIZED, "Open this page from the OpenBot app."))
        }
    }
    async fn info(State(s): S) -> Json<Value> {
        Json(json!({ "user": null, "version": crate::VERSION, "desktop": true, "problem": *s.problem.lock().unwrap() }))
    }
    async fn look(State(s): S, h: HeaderMap) -> Result<Json<Value>> {
        allowed(&s, &h)?;
        Ok(Json(describe(&s.folders.lock().unwrap())))
    }
    async fn walk(State(s): S, h: HeaderMap, Query(q): Query<At>) -> Result<Json<Value>> {
        allowed(&s, &h)?;
        let at = (!q.path.is_empty()).then(|| PathBuf::from(q.path));
        Ok(Json(storage::browse(at.as_deref())?))
    }
    /// Uses another folder as it is, or tries the same one again.
    async fn choose(State(s): S, h: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>> {
        allowed(&s, &h)?;
        let mut f = s.folders.lock().unwrap().clone();
        for (k, slot) in [("projects", &mut f.projects), ("models", &mut f.models)] {
            if let Some(p) = body[k].as_str().map(PathBuf::from) {
                std::fs::create_dir_all(&p).map_err(|e| Error::bad(format!("Can't use {}: {e}", p.display())))?;
                *slot = p;
            }
        }
        f.open(Kind::Projects)?;
        crate::db::Db::open(&f.projects.join("openbot.db"))?;
        f.save()?;
        *s.folders.lock().unwrap() = f;
        s.done.notify_one();
        Ok(Json(json!({ "ok": true })))
    }
    let fix = Arc::new(Fix { folders: Mutex::new(folders), problem: Mutex::new(problem), key, done: tokio::sync::Notify::new() });
    let router = Router::new()
        .route("/", get(studio))
        .route("/api/me", get(info))
        .route("/api/storage", get(look))
        .route("/api/storage/browse", get(walk))
        .route("/api/storage/repair", post(choose))
        .route("/api/health", get(health))
        .route("/api/{*rest}", options(visitor::preflight))
        .fallback(file)
        .with_state(fix.clone());
    let handle = axum_server::Handle::new();
    let server = axum_server::bind(SocketAddr::from(([127, 0, 0, 1], port))).handle(handle.clone()).serve(router.into_make_service());
    let server = tokio::spawn(server);
    fix.done.notified().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    handle.shutdown();
    let _ = server.await;
    let folders = fix.folders.lock().unwrap().clone();
    Ok(folders)
}
