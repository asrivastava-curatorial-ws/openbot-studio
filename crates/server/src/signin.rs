//! Signing in to other services, so that bots may work there (OAuth 2).
//!
//! A sign-in is a connection, and its id is the name bots know it by: `secret.google` is the access token of
//! the sign-in "google". Such tokens last an hour or so, and are renewed before they run out.

use crate::api::{self, ApiDef, Files, Vars};
use crate::app::App;
use crate::auth::{random_id, Owner};
use crate::db::now;
use crate::error::{Error, Result};
use crate::settings::Connection;
use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::Json;
use base64::prelude::{Engine as _, BASE64_URL_SAFE_NO_PAD};
use openbot_core::engine::clip;
use openbot_core::expr::{to_num, to_text};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

/// Tokens are renewed when they have less than this left, so that long work doesn't end without one.
const MARGIN: i64 = 900;
/// How long someone may take to sign in.
const PATIENCE: Duration = Duration::from_secs(1200);
/// While a service can't be reached, visitors don't wait for it with every message.
const PAUSE: Duration = Duration::from_secs(30);
/// A service that refuses new tokens isn't asked for others so soon.
const WAIT: Duration = Duration::from_secs(600);

#[derive(Default)]
pub struct SignIns {
    held: RwLock<BTreeMap<String, Held>>,
    /// People who are signing in right now, by the `state` that the service gives back with them.
    away: Mutex<HashMap<String, Away>>,
    /// One renewal at a time: many services take each renewal key only once.
    busy: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// When a renewal failed because the service wasn't reachable.
    failed: Mutex<HashMap<String, Instant>>,
}

struct Away {
    id: String,
    verifier: String,
    back: String,
    who: String,
    until: Instant,
}

/// What a service gave us.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Held {
    token: String,
    /// Gets new tokens. Some services give a new one of these each time as well.
    refresh: String,
    /// When the token runs out. 0 is never.
    until: i64,
    /// How long it lasts.
    lasts: i64,
    scopes: String,
    at: i64,
    who: String,
    /// The settings it was asked for with. Others need a new one.
    made_from: String,
    /// Why it can't be renewed.
    problem: String,
    /// Nobody has to sign in for this one.
    #[serde(skip)]
    alone: bool,
    /// The token before this one, which work that began earlier may still have.
    #[serde(skip)]
    before: String,
    /// When the service refused this token, new as it was. Another one wouldn't help just now.
    #[serde(skip)]
    refused: Option<Instant>,
}

impl Held {
    fn due(&self, now: i64) -> bool {
        if !self.problem.is_empty() {
            // A program may try again by itself, a person has to sign in first.
            return self.alone && now - self.at > 60;
        }
        if self.token.is_empty() {
            return self.alone;
        }
        self.until > 0 && self.until - now < MARGIN.min(self.lasts / 4) && (self.alone || !self.refresh.is_empty())
    }
}

fn place(id: &str) -> String {
    format!("signin {id}")
}

/// Whoever changes these needs a new token.
fn made_from(conn: &Connection) -> String {
    crate::auth::digest(&json!([conn.api, conn.values]).to_string())
}

/// Sign-ins that are switched on, with their definitions.
fn all(app: &App) -> Vec<(Connection, ApiDef)> {
    let s = app.settings();
    s.connections.iter().filter(|c| c.enabled).filter_map(|c| Some((c.clone(), app.api(&c.api).ok().filter(|d| d.kind == "signin")?))).collect()
}

fn find(app: &App, id: &str) -> Result<(Connection, ApiDef)> {
    all(app).into_iter().find(|(c, _)| c.id == id).ok_or_else(|| Error::missing("That sign-in"))
}

/// Takes over what the settings say now, and what was kept in the database.
pub fn sync(app: &App) {
    let mut held = BTreeMap::new();
    for (conn, def) in all(app) {
        let kept = app.db().kv(&place(&conn.id)).ok().flatten().and_then(|t| serde_json::from_str::<Held>(&t).ok()).unwrap_or_default();
        let mut kept = if kept.made_from == made_from(&conn) { kept } else { Held::default() };
        kept.alone = !def.calls.contains_key("open");
        held.insert(conn.id, kept);
    }
    *app.signins.held.write().unwrap() = held;
}

fn keep(app: &App, id: &str, mut held: Held) -> Result<()> {
    app.db().set_kv(&place(id), &serde_json::to_string(&held)?)?;
    {
        let mut all = app.signins.held.write().unwrap();
        if let Some(old) = all.get(id) {
            held.before.clone_from(if old.token == held.token { &old.before } else { &old.token });
        }
        all.insert(id.into(), held);
    }
    app.signins.failed.lock().unwrap().remove(id);
    app.tell(json!({ "t": "settings" }));
    Ok(())
}

/// Forgets what a service gave us, for a sign-in that is removed or signed out.
pub fn forget(app: &App, id: &str) -> Result<()> {
    app.db().get().execute("DELETE FROM kv WHERE k = ?1", [place(id)])?;
    if let Some(h) = app.signins.held.write().unwrap().get_mut(id) {
        *h = Held { alone: h.alone, ..Held::default() };
    }
    Ok(())
}

/// Names that bots may use as `secret.name`.
pub fn names(app: &App) -> Vec<String> {
    let mut all: Vec<String> = app.settings().secrets.keys().cloned().chain(app.signins.held.read().unwrap().keys().cloned()).collect();
    all.sort();
    all.dedup();
    all
}

/// Why a name can't be used right now, for the list of what needs fixing.
pub fn trouble(app: &App, name: &str) -> Option<&'static str> {
    let held = app.signins.held.read().unwrap();
    match held.get(name) {
        Some(h) if !h.problem.is_empty() => Some("has to be signed in to again"),
        Some(h) if h.token.is_empty() && !h.alone => Some("isn't signed in to yet"),
        Some(_) => None,
        None if app.settings().secrets.contains_key(name) => None,
        None => Some("doesn't exist"),
    }
}

/// Passwords and keys, and the access tokens of sign-ins, by the names that bots use.
pub fn keys(app: &App) -> BTreeMap<String, String> {
    let mut all = app.settings().secrets.clone();
    let held = app.signins.held.read().unwrap();
    all.extend(held.iter().filter(|(_, h)| !h.token.is_empty()).map(|(id, h)| (id.clone(), h.token.clone())));
    all
}

/// The same, after renewing those that `used` names and that are about to run out.
pub async fn fresh(app: &App, used: &str) -> BTreeMap<String, String> {
    let at = now();
    let due: Vec<(String, String)> = {
        let held = app.signins.held.read().unwrap();
        held.iter().filter(|(id, h)| h.due(at) && mentions(used, id)).map(|(id, h)| (id.clone(), h.token.clone())).collect()
    };
    for (id, old) in due {
        if app.signins.failed.lock().unwrap().get(&id).is_some_and(|at| at.elapsed() < PAUSE) {
            continue;
        }
        if let Err(e) = renew(app, &id, &old).await {
            tracing::warn!("sign-in {id}: {e}");
        }
    }
    keys(app)
}

/// Whether a bot or a connection uses `secret.name`.
fn mentions(text: &str, name: &str) -> bool {
    text.split("secret.").skip(1).any(|t| t.strip_prefix(name).is_some_and(|rest| !rest.starts_with(openbot_core::expr::is_name_char)))
}

/// The sign-in whose token is in one of these texts, and that token.
fn whose(app: &App, sent: &[String]) -> Option<(String, String, Held)> {
    let held = app.signins.held.read().unwrap();
    held.iter().find_map(|(id, h)| {
        let there = |t: &&String| t.len() > 8 && sent.iter().any(|s| s.contains(t.as_str()));
        let token = [&h.token, &h.before].into_iter().find(there)?.clone();
        Some((id.clone(), token, h.clone()))
    })
}

/// A service didn't accept a token, whatever its time says. Gives the texts with a new one in its place.
pub async fn instead(app: &App, sent: &[String]) -> Option<Vec<String>> {
    let (id, old, held) = whose(app, sent)?;
    if held.token == old {
        if held.refused.is_some_and(|at| at.elapsed() < WAIT) || !held.problem.is_empty() || !(held.alone || !held.refresh.is_empty()) {
            return None;
        }
        renew(app, &id, &old).await.map_err(|e| tracing::warn!("sign-in {id}: {e}")).ok()?;
    }
    let new = app.signins.held.read().unwrap().get(&id).map(|h| h.token.clone()).filter(|t| !t.is_empty() && *t != old)?;
    Some(sent.iter().map(|t| t.replace(&old, &new)).collect())
}

/// The new token wasn't accepted either. The service has another reason, so no more are asked for.
pub fn refused(app: &App, sent: &[String]) {
    if let Some((id, token, _)) = whose(app, sent) {
        if let Some(h) = app.signins.held.write().unwrap().get_mut(&id).filter(|h| h.token == token) {
            h.refused = Some(Instant::now());
        }
    }
}

/// Renews what is about to run out, used or not: some services forget renewal keys that lie idle.
pub async fn watch(app: App) {
    let mut tick = tokio::time::interval(Duration::from_secs(60));
    loop {
        tick.tick().await;
        let due: Vec<(String, String)> = {
            let (held, at) = (app.signins.held.read().unwrap(), now());
            held.iter().filter(|(_, h)| h.due(at)).map(|(id, h)| (id.clone(), h.token.clone())).collect()
        };
        for (id, old) in due {
            if let Err(e) = renew(&app, &id, &old).await {
                tracing::warn!("sign-in {id}: {e}");
            }
        }
        app.signins.away.lock().unwrap().retain(|_, a| a.until > Instant::now());
    }
}

/// What a request for a token came to.
enum Answer {
    Given(Box<Held>),
    /// The service said no, and will say so again.
    Refused(String),
}

async fn renew(app: &App, id: &str, old: &str) -> Result<()> {
    let gate = app.signins.busy.lock().unwrap().entry(id.into()).or_default().clone();
    let _turn = gate.lock().await;
    let held = app.signins.held.read().unwrap().get(id).cloned().unwrap_or_default();
    if held.token != old {
        // Someone else was faster.
        return Ok(());
    }
    let (conn, def) = find(app, id)?;
    let mut vars = api::vars(&def, &conn);
    vars.insert("refresh".into(), held.refresh.clone().into());
    let name = if held.alone { "token" } else { "refresh" };
    let answer = ask(app, &def, name, &vars).await.inspect_err(|_| _ = app.signins.failed.lock().unwrap().insert(id.into(), Instant::now()));
    match answer? {
        Answer::Given(new) => {
            let refresh = if new.refresh.is_empty() { held.refresh } else { new.refresh.clone() };
            let scopes = if new.scopes.is_empty() { held.scopes } else { new.scopes.clone() };
            keep(app, id, Held { refresh, scopes, who: held.who, alone: held.alone, made_from: made_from(&conn), ..*new })
        }
        Answer::Refused(why) => {
            keep(app, id, Held { problem: why.clone(), at: now(), ..held })?;
            Err(Error::bad(why))
        }
    }
}

async fn ask(app: &App, def: &ApiDef, name: &str, vars: &Vars) -> Result<Answer> {
    let call = def.call(name)?;
    let clean = |e: Error| Error { text: api::mask(&e.text, def, vars), ..e };
    let ready = api::prepare(call, vars).map_err(clean)?;
    let url = reqwest::Url::parse(&ready.url).map_err(|_| Error::bad("The address for tokens isn't valid."))?;
    if url.scheme() != "https" && !api::is_local(&url) {
        return Err(Error::bad("The address for tokens has to start with https://."));
    }
    let res = api::send(app, ready, Files::new()).await.map_err(clean)?;
    let status = res.status();
    let bytes = api::limited(res, 1 << 20).await?;
    let reply: Value = serde_json::from_slice(&bytes)
        // Some older services answer the way web forms do.
        .unwrap_or_else(|_| url::form_urlencoded::parse(&bytes).map(|(k, v)| (k.into_owned(), Value::from(v.into_owned()))).collect::<Map<_, _>>().into());
    let get = |k: &str| to_text(&api::pick(call, k, vars, "response", &reply)).trim().to_string();
    let token = get("token");
    if token.is_empty() || !status.is_success() {
        let said = ["error_description", "error", "message", "detail"].iter().map(|k| &reply[*k]).find(|v| v.is_string()).map(to_text);
        let said = said.unwrap_or_else(|| if status.is_success() { "there was no token in the answer".into() } else { format!("it answered {status}") });
        let text = api::mask(&format!("{} said: {}", url.host_str().unwrap_or("The service"), clip(said.trim(), 300)), def, vars);
        // Trouble at the service passes; what it refuses stays refused.
        return if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS {
            Err(Error::new(StatusCode::BAD_GATEWAY, text))
        } else {
            Ok(Answer::Refused(text))
        };
    }
    let lasts = to_num(&api::pick(call, "seconds", vars, "response", &reply)).filter(|s| *s > 0.0).map_or(0, |s| s as i64);
    let at = now();
    let until = if lasts > 0 { at + lasts } else { 0 };
    Ok(Answer::Given(Box::new(Held { token, refresh: get("refresh"), until, lasts, scopes: get("scopes"), at, ..Held::default() })))
}

// ---- Signing in ------------------------------------------------------------------------------------------

/// Where services send people back to. It has to be registered with them.
pub fn back(app: &App) -> String {
    let s = app.settings();
    // "localhost" is accepted without https nearly everywhere, 127.0.0.1 isn't.
    let base = if s.public_url.is_empty() { format!("http://localhost:{}", app.options.studio_port().unwrap_or(app.options.port)) } else { s.public_url.clone() };
    format!("{base}/signin/back")
}

/// How the sign-ins are doing.
pub async fn list(State(app): State<App>, _: Owner) -> Json<Value> {
    let held = app.signins.held.read().unwrap();
    let one = |(id, h): (&String, &Held)| {
        let state = match h {
            h if !h.problem.is_empty() => "again",
            h if !h.token.is_empty() || h.alone => "ok",
            _ => "none",
        };
        (
            id.clone(),
            json!({ "state": state, "alone": h.alone, "until": h.until, "at": h.at, "who": h.who, "scopes": h.scopes, "problem": h.problem, "renews": h.alone || !h.refresh.is_empty() }),
        )
    };
    Json(json!({ "back": back(&app), "list": held.iter().map(one).collect::<Map<_, _>>() }))
}

/// Begins to sign in: gives the address where the person agrees. Where nobody has to, gets a token at once.
pub async fn begin(State(app): State<App>, Owner(me): Owner, Path(id): Path<String>) -> Result<Json<Value>> {
    let (conn, def) = find(&app, &id)?;
    let mut vars = api::vars(&def, &conn);
    let Some(call) = def.calls.get("open") else {
        return match ask(&app, &def, "token", &vars).await? {
            Answer::Given(new) => {
                keep(&app, &id, Held { alone: true, made_from: made_from(&conn), who: me.name.clone(), ..*new })?;
                app.db().log(&me.name, "signed in to", &conn.name);
                Ok(Json(json!({ "done": true })))
            }
            Answer::Refused(why) => Err(Error::bad(why)),
        };
    };
    let (state, verifier, back) = (random_id(), random_id() + &random_id(), back(&app));
    vars.insert("state".into(), state.clone().into());
    vars.insert("back".into(), back.clone().into());
    vars.insert("challenge".into(), BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier)).into());
    let ready = api::prepare(call, &vars)?;
    let mut url = reqwest::Url::parse(&ready.url)
        .ok()
        .filter(|u| u.scheme() == "https" || api::is_local(u))
        .ok_or_else(|| Error::bad("The address to sign in has to start with https://."))?;
    {
        let mut query = url.query_pairs_mut();
        for (k, v) in ready.body.as_object().into_iter().flatten() {
            let v = to_text(v);
            if !v.trim().is_empty() {
                query.append_pair(k, v.trim());
            }
        }
    }
    let mut away = app.signins.away.lock().unwrap();
    away.retain(|_, a| a.until > Instant::now());
    away.insert(state, Away { id, verifier, back, who: me.name, until: Instant::now() + PATIENCE });
    Ok(Json(json!({ "url": url.as_str() })))
}

/// Takes what the service sent the person back with, and gets the token for it.
async fn land(app: &App, given: &HashMap<String, String>) -> Result<String> {
    let get = |k: &str| given.get(k).map_or("", |v| v.trim());
    let away = app.signins.away.lock().unwrap().remove(get("state")).filter(|a| a.until > Instant::now());
    let away = away.ok_or_else(|| Error::bad("This sign-in took too long or was already used. Begin again in OpenBot Studio, under Settings, Passwords and keys."))?;
    let (conn, def) = find(app, &away.id)?;
    if !get("error").is_empty() {
        let said = if get("error_description").is_empty() { get("error") } else { get("error_description") };
        return Err(Error::bad(if get("error") == "access_denied" {
            "Nothing was allowed, so nothing has changed.".into()
        } else {
            format!("{} said: {}", conn.name, clip(said, 300))
        }));
    }
    let mut vars = api::vars(&def, &conn);
    let issuer = to_text(vars.get("issuer").unwrap_or(&Value::Null));
    if !get("iss").is_empty() && !issuer.is_empty() && get("iss").trim_end_matches('/') != issuer.trim_end_matches('/') {
        return Err(Error::bad("Another service answered than the one that was asked."));
    }
    vars.insert("code".into(), get("code").into());
    vars.insert("back".into(), away.back.into());
    vars.insert("verifier".into(), away.verifier.into());
    match ask(app, &def, "token", &vars).await? {
        Answer::Given(new) => {
            keep(app, &away.id, Held { made_from: made_from(&conn), who: away.who.clone(), ..*new })?;
            app.db().log(&away.who, "signed in to", &conn.name);
            Ok(conn.name)
        }
        Answer::Refused(why) => Err(Error::bad(why)),
    }
}

/// The page that people come back to. It opens in whichever browser they signed in with, so only the
/// `state` says that they belong here.
pub async fn come_back(State(app): State<App>, Query(given): Query<HashMap<String, String>>) -> Response {
    let (status, title, text) = match land(&app, &given).await {
        Ok(name) => (StatusCode::OK, format!("Signed in to {name}"), "You can close this page and go back to OpenBot Studio.".to_string()),
        Err(e) => (StatusCode::BAD_REQUEST, "This didn't work".to_string(), e.text),
    };
    let safe = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let page = format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><meta name=\"robots\" content=\"noindex\"><title>{title}</title><link rel=\"icon\" href=\"/favicon.svg\"><style>:root{{color-scheme:dark}}body{{font:16px/1.6 \"JetBrains Mono\",ui-monospace,monospace;background:#0d1117;color:#e6edf3;min-height:100vh;margin:0;display:grid;place-items:center}}main{{max-width:34rem;padding:2rem}}h1{{font-size:1.35rem;margin:0 0 .5rem}}p{{margin:0;color:#9198a1}}</style></head><body><main><h1>{title}</h1><p>{text}</p></main></body></html>\n",
        title = safe(&title),
        text = safe(&text)
    );
    let heads = [
        (header::CACHE_CONTROL, "no-store"),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; img-src 'self'"),
        (header::REFERRER_POLICY, "no-referrer"),
    ];
    (status, heads, Html(page)).into_response()
}

#[derive(Deserialize)]
pub struct Landed {
    address: String,
}

/// For people whose browser can't open the page above, because OpenBot runs on another computer: they paste
/// the address that they were sent to.
pub async fn finish(State(app): State<App>, _: Owner, Path(id): Path<String>, Json(b): Json<Landed>) -> Result<Json<Value>> {
    let url = reqwest::Url::parse(b.address.trim()).map_err(|_| Error::bad("Paste the whole address, beginning with http."))?;
    let given: HashMap<String, String> = url.query_pairs().into_owned().collect();
    if app.signins.away.lock().unwrap().get(given.get("state").map_or("", String::as_str)).is_some_and(|a| a.id != id) {
        return Err(Error::bad("That address belongs to another sign-in."));
    }
    land(&app, &given).await?;
    Ok(Json(json!({ "ok": true })))
}

/// Signs out: tells the service, where that is possible, and forgets the token.
pub async fn leave(State(app): State<App>, Owner(me): Owner, Path(id): Path<String>) -> Result<Json<Value>> {
    let (conn, def) = find(&app, &id)?;
    let held = app.signins.held.read().unwrap().get(&id).cloned().unwrap_or_default();
    if let Some(call) = def.calls.get("revoke").filter(|_| !held.token.is_empty()) {
        let mut vars = api::vars(&def, &conn);
        vars.insert("access".into(), held.token.into());
        vars.insert("refresh".into(), held.refresh.into());
        if let Err(e) = api::call(&app, call, &vars, Files::new()).await {
            tracing::warn!("signing out of {}: {}", conn.name, api::mask(&e.text, &def, &vars));
        }
    }
    forget(&app, &id)?;
    app.db().log(&me.name, "signed out of", &conn.name);
    app.tell(json!({ "t": "settings" }));
    Ok(Json(json!({ "ok": true })))
}

// ---- Finding out how a server wants people to sign in ------------------------------------------------------

#[derive(Deserialize)]
pub struct Wanted {
    /// The address of an MCP server, or of anything else that says where its people sign in.
    url: String,
}

/// Whether an address that a server names may be used. Servers on the web don't send us into our own network.
fn fine(named: &reqwest::Url, by: &reqwest::Url) -> bool {
    if api::is_local(by) {
        ["http", "https"].contains(&named.scheme())
    } else {
        named.scheme() == "https" && !api::is_local(named)
    }
}

async fn get_json(app: &App, url: reqwest::Url) -> Option<Value> {
    let res = app.http.pick(&url).get(url).header(header::ACCEPT, "application/json").timeout(Duration::from_secs(15)).send().await.ok()?;
    let bytes = api::limited(api::ok(res).await.ok()?, 1 << 20).await.ok()?;
    serde_json::from_slice::<Value>(&bytes).ok().filter(Value::is_object)
}

/// `…/.well-known/name`, with the path of the thing it is about behind it.
fn well_known(of: &reqwest::Url, name: &str, with_path: bool) -> reqwest::Url {
    let path = of.path().trim_end_matches('/');
    let mut url = of.clone();
    url.set_query(None);
    url.set_fragment(None);
    url.set_path(&format!("/.well-known/{name}{}", if with_path { path } else { "" }));
    url
}

/// Reads one value out of a `WWW-Authenticate` head.
fn told(head: &str, key: &str) -> Option<String> {
    let at = head.find(&format!("{key}="))? + key.len() + 1;
    let rest = &head[at..];
    let v = match rest.strip_prefix('"') {
        Some(r) => r.split('"').next()?,
        None => rest.split([',', ' ']).next()?,
    };
    (!v.is_empty()).then(|| v.to_string())
}

/// Finds the addresses to sign in at, and registers OpenBot there when that goes without a person.
/// Nothing is saved: the answer fills in the form of a new sign-in.
pub async fn discover(State(app): State<App>, _: Owner, Json(b): Json<Wanted>) -> Result<Json<Value>> {
    let url = reqwest::Url::parse(b.url.trim()).ok().filter(|u| u.scheme() == "https" || (u.scheme() == "http" && api::is_local(u)));
    let url = url.ok_or_else(|| Error::bad("The address has to start with https://."))?;
    let host = url.host_str().unwrap_or("").to_string();
    // A server that wants a sign-in says so, and usually also where.
    let hello = json!({ "jsonrpc": "2.0", "id": 1, "method": "server/discover", "params": {} });
    let asked =
        app.http.pick(&url).post(url.clone()).header(header::ACCEPT, "application/json, text/event-stream").timeout(Duration::from_secs(15)).json(&hello).send().await;
    let res = asked.map_err(|_| Error::new(StatusCode::BAD_GATEWAY, format!("{host} isn't reachable.")))?;
    let open = res.status().is_success();
    let head = res.headers().get(header::WWW_AUTHENTICATE).and_then(|h| h.to_str().ok()).unwrap_or("").to_string();
    let mut about = None;
    let named = told(&head, "resource_metadata").and_then(|u| reqwest::Url::parse(&u).ok()).filter(|u| fine(u, &url));
    for place in named.into_iter().chain([well_known(&url, "oauth-protected-resource", true), well_known(&url, "oauth-protected-resource", false)]) {
        if let Some(v) = get_json(&app, place).await {
            about = Some(v);
            break;
        }
    }
    if about.is_none() && open {
        return Err(Error::bad(format!("{host} doesn't ask anyone to sign in.")));
    }
    let about = about.unwrap_or_default();
    // Older servers look after their people themselves.
    let own = url.join("/").map_err(|_| Error::bad("That address isn't valid."))?;
    let issuer = about["authorization_servers"][0].as_str().and_then(|u| reqwest::Url::parse(u).ok()).filter(|u| fine(u, &url)).unwrap_or(own);
    let mut meta = None;
    for (name, with_path) in
        [("oauth-authorization-server", true), ("openid-configuration", true), ("oauth-authorization-server", false), ("openid-configuration", false)]
    {
        meta = get_json(&app, well_known(&issuer, name, with_path)).await.filter(|m| m["token_endpoint"].is_string());
        if meta.is_some() {
            break;
        }
    }
    if meta.is_none() {
        // The other customary place, behind the issuer's own path.
        let mut other = issuer.clone();
        other.set_path(&format!("{}/.well-known/openid-configuration", issuer.path().trim_end_matches('/')));
        meta = get_json(&app, other).await.filter(|m| m["token_endpoint"].is_string());
    }
    let meta =
        meta.ok_or_else(|| Error::bad(format!("{host} doesn't say where to sign in. Its documentation may name the addresses, or offer an access token instead.")))?;
    let scopes = told(&head, "scope").unwrap_or_else(|| {
        let listed = |v: &Value| v["scopes_supported"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "));
        let mut all = listed(&about).unwrap_or_default();
        // Asked for by itself, it keeps people signed in where the service has it.
        if listed(&meta).is_some_and(|m| m.split(' ').any(|s| s == "offline_access")) && !all.split(' ').any(|s| s == "offline_access") {
            all = format!("{all} offline_access").trim().into();
        }
        all
    });
    let methods: Vec<&str> = meta["token_endpoint_auth_methods_supported"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut values = json!({
        "authorize": meta["authorization_endpoint"], "token": meta["token_endpoint"], "scopes": scopes, "issuer": meta["issuer"],
        "resource": about["resource"].as_str().unwrap_or(url.as_str()), "client": "", "secret": "", "send": "form",
    });
    let mut note = "";
    if let Some(at) = meta["registration_endpoint"].as_str().and_then(|u| reqwest::Url::parse(u).ok()).filter(|u| fine(u, &url)) {
        let open = methods.is_empty() || methods.contains(&"none");
        let wish = json!({
            "client_name": "OpenBot Studio", "redirect_uris": [back(&app)], "grant_types": ["authorization_code", "refresh_token"], "response_types": ["code"],
            "token_endpoint_auth_method": if open { "none" } else { methods[0] }, "application_type": if back(&app).starts_with("https") { "web" } else { "native" },
        });
        let res = app.http.pick(&at).post(at).timeout(Duration::from_secs(20)).json(&wish).send().await;
        let got: Value = match res {
            Ok(r) if r.status().is_success() => serde_json::from_slice(&api::limited(r, 1 << 20).await?).unwrap_or_default(),
            _ => Value::Null,
        };
        if got["client_id"].is_string() {
            values["client"] = got["client_id"].clone();
            values["secret"] = got["client_secret"].as_str().unwrap_or("").into();
            values["send"] = if got["token_endpoint_auth_method"] == "client_secret_basic" { "header" } else { "form" }.into();
        } else {
            note = "The service didn't let OpenBot register by itself. Register it there and enter the client ID.";
        }
    } else {
        note = "This service wants OpenBot to be registered by hand. Do that there and enter the client ID.";
    }
    Ok(Json(json!({ "api": "oauth2", "name": host, "values": values, "note": note })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn when_a_token_is_renewed() {
        let held = Held { token: "t".into(), refresh: "r".into(), until: 10_000, lasts: 3600, ..Default::default() };
        assert!(!held.due(9_000) && held.due(9_200), "a quarter of an hour before");
        let short = Held { lasts: 60, ..held.clone() };
        assert!(!short.due(9_980) && short.due(9_990), "or in the last quarter of its time");
        assert!(!Held { until: 0, ..held.clone() }.due(i64::MAX / 2), "some never run out");
        assert!(!Held { refresh: String::new(), ..held.clone() }.due(9_999), "nothing to renew it with");
        assert!(!Held { problem: "revoked".into(), ..held }.due(9_999), "a person has to sign in again");
        assert!(Held { alone: true, ..Default::default() }.due(0) && !Held::default().due(0), "programs get their first one by themselves");
    }

    #[test]
    fn a_service_account_signs_for_itself() {
        let def = api::builtin().iter().find(|d| d.id == "google-service").unwrap();
        let file =
            json!({ "type": "service_account", "private_key_id": "k1", "private_key": crate::jwt::tests::pem(false), "client_email": "bot@p.iam.gserviceaccount.com" })
                .to_string();
        let conn = Connection { values: BTreeMap::from([("file".into(), file), ("scopes".into(), "a b".into())]), ..Default::default() };
        let ready = api::prepare(def.call("token").unwrap(), &api::vars(def, &conn)).unwrap();
        let token = to_text(&ready.body["assertion"]);
        assert!(crate::jwt::tests::known(&token) && ready.as_form && ready.body["grant_type"].as_str().unwrap().ends_with("jwt-bearer"));
        let claims: Value = serde_json::from_slice(&BASE64_URL_SAFE_NO_PAD.decode(token.split('.').nth(1).unwrap()).unwrap()).unwrap();
        assert_eq!(
            (&claims["iss"], &claims["scope"], &claims["aud"]),
            (&json!("bot@p.iam.gserviceaccount.com"), &json!("a b"), &json!("https://oauth2.googleapis.com/token"))
        );
        assert!(claims["exp"].as_i64().unwrap() - claims["iat"].as_i64().unwrap() == 3600 && claims.get("sub").is_none(), "{claims}");
        // Without a key there is a message that helps, and no key in it.
        let e = api::prepare(def.call("token").unwrap(), &api::vars(def, &Connection::default())).unwrap_err();
        assert!(e.text.contains("private key"), "{}", e.text);
    }

    #[test]
    fn names_in_texts() {
        assert!(mentions("Bearer {{secret.google}}", "google") && mentions("=secret.google + 1", "google"));
        assert!(!mentions("{{secret.google_ads}} {{google}}", "google"));
    }

    #[test]
    fn what_a_server_says() {
        let head = r#"Bearer error="invalid_token", resource_metadata="https://x.org/.well-known/oauth-protected-resource/mcp", scope="read write""#;
        assert_eq!(told(head, "resource_metadata").as_deref(), Some("https://x.org/.well-known/oauth-protected-resource/mcp"));
        assert_eq!((told(head, "scope").as_deref(), told("Bearer scope=read, x=1", "scope").as_deref(), told(head, "realm")), (Some("read write"), Some("read"), None));
        let at = |u: &str| reqwest::Url::parse(u).unwrap();
        let web = at("https://mcp.example.org/mcp");
        assert!(
            fine(&at("https://login.example.com/x"), &web)
                && !fine(&at("http://192.168.1.1/x"), &web)
                && !fine(&at("https://localhost/x"), &web)
                && !fine(&at("http://login.example.com/x"), &web)
        );
        assert!(fine(&at("http://127.0.0.1:9/x"), &at("http://127.0.0.1:8/mcp")));
        let url = at("https://x.org/a/mcp/?q=1");
        assert_eq!(well_known(&url, "oauth-protected-resource", true).as_str(), "https://x.org/.well-known/oauth-protected-resource/a/mcp");
        assert_eq!(well_known(&url, "openid-configuration", false).as_str(), "https://x.org/.well-known/openid-configuration");
    }
}
