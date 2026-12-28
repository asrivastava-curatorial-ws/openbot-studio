//! Accounts, roles and sign-in.
//!
//! The desktop window signs in with the owner key kept in the projects folder. Everyone else gets an
//! invite link, sets their own password, and signs in with a cookie.

use crate::app::App;
use crate::db::now;
use crate::error::{Error, Result};
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::extract::{ConnectInfo, FromRequestParts, Path, State};
use axum::http::{header, request::Parts, HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use rand::Rng;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;

const LOGIN_DAYS: i64 = 30;
const INVITE_DAYS: i64 = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Answers visitors who asked for a person.
    Operator,
    /// Also builds and publishes bots.
    Editor,
    /// Also manages accounts, connections, voices, sharing and storage.
    Owner,
}

impl Role {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "operator" => Role::Operator,
            "editor" => Role::Editor,
            "owner" => Role::Owner,
            _ => return None,
        })
    }
    fn name(self) -> &'static str {
        match self {
            Role::Operator => "operator",
            Role::Editor => "editor",
            Role::Owner => "owner",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct User {
    pub id: String,
    pub name: String,
    pub role: Role,
    /// What an API key was made for; accounts have no such limits.
    #[serde(skip)]
    limits: Option<Limits>,
}

#[derive(Clone, Debug)]
struct Limits {
    readonly: bool,
    /// Only these bots. Empty means all.
    bots: Vec<String>,
}

impl User {
    fn owner() -> Self {
        User { id: "owner".into(), name: "This computer".into(), role: Role::Owner, limits: None }
    }

    /// Whether an API key reaches this far.
    pub fn may(&self, method: &Method, path: &str) -> bool {
        let Some(l) = &self.limits else { return true };
        if l.readonly && !method.is_safe() {
            return false;
        }
        if l.bots.is_empty() {
            return true;
        }
        let bot = ["/api/bots/", "/api/v1/bots/", "/mcp/"].iter().find_map(|p| path.strip_prefix(p)).and_then(|p| p.split('/').next());
        // Conversations carry no bot in their address, so a key for one bot can't open them.
        bot.is_some_and(|b| l.bots.iter().any(|x| x == b))
    }
}

pub fn random_id() -> String {
    let bytes: [u8; 16] = rand::rng().random();
    hex(&bytes)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Tokens are stored hashed, so a copy of the database can't be used to sign in.
pub fn digest(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

pub fn same(a: &str, b: &str) -> bool {
    !a.is_empty() && bool::from(digest(a).as_bytes().ct_eq(digest(b).as_bytes()))
}

fn hash_password(password: &str) -> Result<String> {
    let salt = SaltString::encode_b64(&rand::rng().random::<[u8; 16]>()).map_err(|e| Error::bad(e.to_string()))?;
    let hash = Argon2::default().hash_password(password.as_bytes(), &salt);
    Ok(hash.map_err(|e| Error::bad(e.to_string()))?.to_string())
}

fn check_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
}

/// Slows down guessing. After five misses on an account, or twenty from one address (which a whole
/// office may share), each further miss doubles the wait, up to 15 minutes.
#[derive(Default)]
pub struct Guard(Mutex<HashMap<String, (u32, Instant)>>);

impl Guard {
    fn check(&self, key: &str) -> Result<()> {
        let map = self.0.lock().unwrap();
        match map.get(key) {
            Some((_, until)) if *until > Instant::now() => {
                let wait = until.duration_since(Instant::now()).as_secs() + 1;
                Err(Error::new(StatusCode::TOO_MANY_REQUESTS, format!("Too many attempts. Try again in {wait} seconds.")))
            }
            _ => Ok(()),
        }
    }
    fn miss(&self, key: &str) {
        let mut map = self.0.lock().unwrap();
        if map.len() > 10_000 {
            map.retain(|_, (_, until)| *until > Instant::now());
        }
        let entry = map.entry(key.into()).or_insert((0, Instant::now()));
        entry.0 += 1;
        let limit = if key.starts_with("ip ") { 20 } else { 5 };
        if entry.0 >= limit {
            entry.1 = Instant::now() + Duration::from_secs((15 << (entry.0 - limit).min(6)).min(900));
        }
    }
    /// True the first time only, so a code that was looked over someone's shoulder is worth nothing.
    fn once(&self, key: &str) -> bool {
        let mut map = self.0.lock().unwrap();
        map.insert(format!("used {key}"), (0, Instant::now() + Duration::from_secs(120))).is_none()
    }
    fn clear(&self, key: &str) {
        self.0.lock().unwrap().remove(key);
    }
}

// ---- Who is asking -----------------------------------------------------------------------------

/// The caller's address, taken from the proxy only when the server was told to trust one.
pub struct ClientIp(pub IpAddr);

impl FromRequestParts<App> for ClientIp {
    type Rejection = Error;
    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self> {
        let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip());
        let forwarded = || {
            let list = parts.headers.get("x-forwarded-for")?.to_str().ok()?;
            list.rsplit(',').next()?.trim().parse().ok()
        };
        let ip = if app.options.trust_proxy { forwarded().or(peer) } else { peer };
        Ok(Self(ip.unwrap_or(IpAddr::from([127, 0, 0, 1]))))
    }
}

/// A page on another site or port must not be able to act with someone's cookie.
pub fn same_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else { return true };
    let host = headers.get("x-forwarded-host").or_else(|| headers.get(header::HOST)).and_then(|v| v.to_str().ok());
    origin.split_once("://").map(|(_, h)| h) == host
}

fn cookie_name(app: &App) -> String {
    format!("openbot_{}", app.options.port)
}

pub fn identify(app: &App, headers: &HeaderMap) -> Option<User> {
    if let Some(token) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()?.strip_prefix("Bearer ")) {
        return if same(token, &app.owner_key) { Some(User::owner()) } else { by_key(app, token) };
    }
    let name = cookie_name(app);
    let cookies = headers.get(header::COOKIE)?.to_str().ok()?;
    let token = cookies.split(';').filter_map(|c| c.trim().split_once('=')).find(|(k, _)| *k == name)?.1;
    let db = app.db();
    let db = db.get();
    let user: String = db.query_row("SELECT user FROM logins WHERE token = ?1 AND until > ?2", params![digest(token), now()], |r| r.get(0)).optional().ok()??;
    if user == "owner" {
        return Some(User::owner());
    }
    db.query_row("SELECT id, name, role FROM users WHERE id = ?1 AND disabled = 0", [user], |r| {
        Ok(User { id: r.get(0)?, name: r.get(1)?, role: Role::parse(&r.get::<_, String>(2)?).unwrap_or(Role::Operator), limits: None })
    })
    .ok()
}

/// An API key, which other programs send as a bearer token.
fn by_key(app: &App, token: &str) -> Option<User> {
    if !token.starts_with(KEY) {
        return None;
    }
    let db = app.db();
    let db = db.get();
    let hash = digest(token);
    let user = db
        .query_row("SELECT id, name, role, readonly, bots FROM keys WHERE hash = ?1 AND (until = 0 OR until > ?2)", params![hash, now()], |r| {
            let bots: String = r.get(4)?;
            let limits = Limits { readonly: r.get(3)?, bots: bots.split(',').filter(|b| !b.is_empty()).map(String::from).collect() };
            Ok(User {
                id: format!("key:{}", r.get::<_, String>(0)?),
                name: r.get(1)?,
                role: Role::parse(&r.get::<_, String>(2)?).unwrap_or(Role::Operator),
                limits: Some(limits),
            })
        })
        .ok()?;
    let _ = db.execute("UPDATE keys SET seen = ?1 WHERE hash = ?2 AND seen < ?1 - 60", params![now(), hash]);
    Some(user)
}

/// Extractors: a handler that takes `Editor(user)` can only be reached by an editor or owner.
macro_rules! role_extractor {
    ($name:ident) => {
        pub struct $name(pub User);
        impl FromRequestParts<App> for $name {
            type Rejection = Error;
            async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self> {
                let user = identify(app, &parts.headers).ok_or_else(|| Error::new(StatusCode::UNAUTHORIZED, "Please sign in."))?;
                if user.role < Role::$name || !user.may(&parts.method, parts.uri.path()) {
                    return Err(Error::denied());
                }
                if !parts.method.is_safe() && !same_origin(&parts.headers) {
                    return Err(Error::new(StatusCode::FORBIDDEN, "This request came from another website."));
                }
                Ok(Self(user))
            }
        }
    };
}
role_extractor!(Operator);
role_extractor!(Editor);
role_extractor!(Owner);

fn sign_in(app: &App, user: &str, headers: &HeaderMap) -> Result<Response> {
    let token = random_id() + &random_id();
    app.db().get().execute("INSERT INTO logins VALUES (?1, ?2, ?3)", params![digest(&token), user, now() + LOGIN_DAYS * 86_400])?;
    let https = headers.get(header::ORIGIN).is_some_and(|o| o.as_bytes().starts_with(b"https"));
    let cookie = format!("{}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}{}", cookie_name(app), LOGIN_DAYS * 86_400, if https { "; Secure" } else { "" });
    Ok(([(header::SET_COOKIE, cookie)], Json(json!({ "ok": true }))).into_response())
}

// ---- Handlers ----------------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(untagged)]
pub enum SignIn {
    Key {
        key: String,
    },
    Password {
        name: String,
        password: String,
        /// From the phone, for accounts that ask for one.
        #[serde(default)]
        code: String,
    },
}

pub async fn login(State(app): State<App>, ClientIp(ip): ClientIp, headers: HeaderMap, Json(body): Json<SignIn>) -> Result<Response> {
    if !same_origin(&headers) {
        return Err(Error::denied());
    }
    let from = format!("ip {ip}");
    app.guard.check(&from)?;
    match body {
        SignIn::Key { key } => {
            if !same(&key, &app.owner_key) {
                app.guard.miss(&from);
                return Err(Error::new(StatusCode::UNAUTHORIZED, "That key isn't right."));
            }
            sign_in(&app, "owner", &headers)
        }
        SignIn::Password { name, password, code } => {
            let account = format!("name {}", name.to_lowercase());
            app.guard.check(&account)?;
            let found: Option<(String, String, String)> = app
                .db()
                .get()
                .query_row("SELECT id, hash, totp FROM users WHERE name = ?1 AND disabled = 0", [&name], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .optional()?;
            // Hash either way, so response time doesn't reveal which names exist.
            let hash = found.as_ref().map(|f| f.1.clone()).filter(|h| !h.is_empty()).unwrap_or_else(|| app.dummy_hash.clone());
            let ok = tokio::task::spawn_blocking(move || check_password(&password, &hash)).await?;
            match found {
                Some((id, _, secret)) if ok => {
                    if !secret.is_empty() && !second(&app, &id, &secret, &code)? {
                        if code.trim().is_empty() {
                            return Ok((StatusCode::UNAUTHORIZED, Json(json!({ "error": "Enter the code from your authenticator app.", "code": true }))).into_response());
                        }
                        app.guard.miss(&from);
                        app.guard.miss(&account);
                        return Ok((StatusCode::UNAUTHORIZED, Json(json!({ "error": "That code isn't right, or it has run out.", "code": true }))).into_response());
                    }
                    app.guard.clear(&account);
                    app.db().get().execute("UPDATE users SET seen = ?1 WHERE id = ?2", params![now(), id])?;
                    app.db().log(&name, "signed in", &ip.to_string());
                    sign_in(&app, &id, &headers)
                }
                _ => {
                    app.guard.miss(&from);
                    app.guard.miss(&account);
                    app.db().log(&name, "failed to sign in", &ip.to_string());
                    Err(Error::new(StatusCode::UNAUTHORIZED, "The name or password isn't right."))
                }
            }
        }
    }
}

pub async fn logout(State(app): State<App>, headers: HeaderMap, Operator(user): Operator) -> Result<Json<Value>> {
    let name = cookie_name(&app);
    let cookies = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()).unwrap_or("");
    if let Some((_, token)) = cookies.split(';').filter_map(|c| c.trim().split_once('=')).find(|(k, _)| *k == name) {
        app.db().get().execute("DELETE FROM logins WHERE token = ?1", [digest(token)])?;
    }
    app.db().log(&user.name, "signed out", "");
    Ok(Json(json!({ "ok": true })))
}

// ---- A second step at sign-in -------------------------------------------------------------------

const ABC32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

fn base32(bytes: &[u8]) -> String {
    let bits: String = bytes.iter().map(|b| format!("{b:08b}")).collect();
    bits.as_bytes().chunks(5).map(|c| ABC32[usize::from_str_radix(&format!("{:0<5}", String::from_utf8_lossy(c)), 2).unwrap_or(0)] as char).collect()
}

fn unbase32(text: &str) -> Vec<u8> {
    let bits: String = text.bytes().filter_map(|c| ABC32.iter().position(|a| *a == c)).map(|i| format!("{i:05b}")).collect();
    bits.as_bytes().as_chunks::<8>().0.iter().filter_map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 2).ok()).collect()
}

/// The six digits an authenticator app shows during a half-minute (RFC 6238).
fn code_at(secret: &[u8], step: i64) -> String {
    use hmac::{Hmac, Mac};
    let mut mac = Hmac::<sha1::Sha1>::new_from_slice(secret).expect("any key length works");
    mac.update(&step.to_be_bytes());
    let h = mac.finalize().into_bytes();
    let at = (h[19] & 15) as usize;
    let n = u32::from_be_bytes([h[at] & 0x7F, h[at + 1], h[at + 2], h[at + 3]]);
    format!("{:06}", n % 1_000_000)
}

/// Checks a code from the app, or one of the codes kept for a lost phone. Each works once.
fn second(app: &App, user: &str, secret: &str, code: &str) -> Result<bool> {
    let code: String = code.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase();
    if code.is_empty() {
        return Ok(false);
    }
    let bytes = unbase32(secret);
    let step = now() / 30;
    for s in [step, step - 1, step + 1] {
        if same(&code, &code_at(&bytes, s)) {
            return Ok(app.guard.once(&format!("{user} {s}")));
        }
    }
    let kept: String = app.db().get().query_row("SELECT codes FROM users WHERE id = ?1", [user], |r| r.get(0))?;
    let mut list: Vec<&str> = kept.split(',').filter(|c| !c.is_empty()).collect();
    let hash = digest(&code);
    let before = list.len();
    list.retain(|c| *c != hash);
    if list.len() < before {
        app.db().get().execute("UPDATE users SET codes = ?1 WHERE id = ?2", [&list.join(","), user])?;
        return Ok(true);
    }
    Ok(false)
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Second {
    secret: String,
    code: String,
    /// The current password, to switch it off.
    password: String,
}

fn account_of(user: &User) -> Result<&str> {
    if user.id == "owner" || user.id.starts_with("key:") {
        return Err(Error::bad("This only works for accounts with a password."));
    }
    Ok(&user.id)
}

/// Sets up codes from an authenticator app: first a secret to scan, then a code to prove it works.
pub async fn second_on(State(app): State<App>, Operator(me): Operator, Json(body): Json<Second>) -> Result<Json<Value>> {
    let id = account_of(&me)?;
    if body.secret.is_empty() {
        let secret = base32(&rand::rng().random::<[u8; 20]>());
        let label: String = url::form_urlencoded::byte_serialize(me.name.as_bytes()).collect::<String>().replace('+', "%20");
        return Ok(Json(json!({ "secret": secret, "url": format!("otpauth://totp/OpenBot%20Studio:{label}?secret={secret}&issuer=OpenBot%20Studio") })));
    }
    let code: String = body.code.chars().filter(char::is_ascii_digit).collect();
    let bytes = unbase32(&body.secret);
    if bytes.len() < 16 || ![-1, 0, 1].iter().any(|d| same(&code, &code_at(&bytes, now() / 30 + d))) {
        return Err(Error::bad("That code isn't right. Check that your phone's clock is correct."));
    }
    let spare: Vec<String> = (0..8).map(|_| random_id()[..10].to_string()).collect();
    let hashes: Vec<String> = spare.iter().map(|c| digest(c)).collect();
    app.db().get().execute("UPDATE users SET totp = ?1, codes = ?2 WHERE id = ?3", params![body.secret, hashes.join(","), id])?;
    app.db().log(&me.name, "switched on sign-in codes", "");
    Ok(Json(json!({ "codes": spare })))
}

async fn confirm(app: &App, id: &str, password: &str) -> Result<()> {
    let guard = format!("confirm {id}");
    app.guard.check(&guard)?;
    let hash: String = app.db().get().query_row("SELECT hash FROM users WHERE id = ?1", [id], |r| r.get(0))?;
    let password = password.to_string();
    if !tokio::task::spawn_blocking(move || check_password(&password, &hash)).await? {
        app.guard.miss(&guard);
        return Err(Error::bad("The current password isn't right."));
    }
    app.guard.clear(&guard);
    Ok(())
}

pub async fn second_off(State(app): State<App>, Operator(me): Operator, Json(body): Json<Second>) -> Result<Json<Value>> {
    let id = account_of(&me)?;
    confirm(&app, id, &body.password).await?;
    app.db().get().execute("UPDATE users SET totp = '', codes = '' WHERE id = ?1", [id])?;
    app.db().log(&me.name, "switched off sign-in codes", "");
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct NewPassword {
    old: String,
    new: String,
}

pub async fn set_password(State(app): State<App>, headers: HeaderMap, Operator(me): Operator, Json(body): Json<NewPassword>) -> Result<Response> {
    let id = account_of(&me)?;
    confirm(&app, id, &body.old).await?;
    if body.new.chars().count() < 10 {
        return Err(Error::bad("Use at least 10 characters for the password."));
    }
    let hash = tokio::task::spawn_blocking(move || hash_password(&body.new)).await??;
    app.db().get().execute("UPDATE users SET hash = ?1 WHERE id = ?2", params![hash, id])?;
    // Everywhere else has to sign in again.
    app.db().get().execute("DELETE FROM logins WHERE user = ?1", [id])?;
    app.db().log(&me.name, "changed their password", "");
    sign_in(&app, id, &headers)
}

// ---- Keys for other programs --------------------------------------------------------------------

/// How every key begins, so that leaked ones are easy to recognise.
const KEY: &str = "obk_";

pub async fn keys(State(app): State<App>, Owner(_): Owner) -> Result<Json<Value>> {
    let db = app.db();
    let db = db.get();
    let mut q = db.prepare("SELECT id, name, tail, role, readonly, bots, created, until, seen FROM keys ORDER BY created DESC")?;
    let rows = q.query_map([], |r| {
        Ok(json!({
            "id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "tail": r.get::<_, String>(2)?, "role": r.get::<_, String>(3)?, "readonly": r.get::<_, bool>(4)?,
            "bots": r.get::<_, String>(5)?, "created": r.get::<_, i64>(6)?, "until": r.get::<_, i64>(7)?, "seen": r.get::<_, i64>(8)?,
        }))
    })?;
    Ok(Json(rows.collect::<rusqlite::Result<Vec<_>>>()?.into()))
}

#[derive(Deserialize)]
pub struct NewKey {
    name: String,
    role: Role,
    #[serde(default)]
    readonly: bool,
    #[serde(default)]
    bots: Vec<String>,
    /// Days it works for. 0 is until it is removed.
    #[serde(default)]
    days: i64,
}

/// Makes a key. It is shown this once; only its hash is kept.
pub async fn add_key(State(app): State<App>, Owner(me): Owner, Json(body): Json<NewKey>) -> Result<Json<Value>> {
    let name: String = body.name.trim().chars().take(60).collect();
    if name.is_empty() {
        return Err(Error::bad("Give the key a name, so you know later what uses it."));
    }
    let key = format!("{KEY}{}{}", random_id(), random_id());
    let until = if body.days > 0 { now() + body.days * 86_400 } else { 0 };
    app.db().get().execute(
        "INSERT INTO keys (id, name, hash, tail, role, readonly, bots, created, until) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![random_id(), name, digest(&key), &key[key.len() - 4..], body.role.name(), body.readonly, body.bots.join(","), now(), until],
    )?;
    app.db().log(&me.name, "made an API key", &name);
    Ok(Json(json!({ "key": key })))
}

pub async fn remove_key(State(app): State<App>, Owner(me): Owner, Path(id): Path<String>) -> Result<Json<Value>> {
    let name: Option<String> = app.db().get().query_row("DELETE FROM keys WHERE id = ?1 RETURNING name", [&id], |r| r.get(0)).optional()?;
    app.db().log(&me.name, "removed an API key", &name.ok_or_else(|| Error::missing("That key"))?);
    Ok(Json(json!({ "ok": true })))
}

fn valid_name(name: &str) -> Result<String> {
    let name = name.trim();
    let ok = (2..=40).contains(&name.chars().count()) && name.chars().all(|c| c.is_alphanumeric() || " ._-@".contains(c));
    ok.then(|| name.to_string()).ok_or_else(|| Error::bad("Use 2 to 40 letters, digits, spaces or . _ - @ for the name."))
}

pub async fn users(State(app): State<App>, Owner(_): Owner) -> Result<Json<Value>> {
    let db = app.db();
    let db = db.get();
    let mut q = db.prepare("SELECT id, name, role, hash != '', invite_until, disabled, created, seen, totp != '' FROM users ORDER BY name")?;
    let rows = q.query_map([], |r| {
        Ok(json!({
            "id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "role": r.get::<_, String>(2)?,
            "active": r.get::<_, bool>(3)?, "invited": r.get::<_, i64>(4)? > now(), "disabled": r.get::<_, bool>(5)?,
            "created": r.get::<_, i64>(6)?, "seen": r.get::<_, i64>(7)?, "codes": r.get::<_, bool>(8)?,
        }))
    })?;
    Ok(Json(rows.collect::<rusqlite::Result<Vec<_>>>()?.into()))
}

/// The people there are, for giving someone a conversation.
pub async fn colleagues(State(app): State<App>, Operator(_): Operator) -> Result<Json<Value>> {
    let db = app.db();
    let db = db.get();
    let mut q = db.prepare("SELECT name FROM users WHERE disabled = 0 ORDER BY name")?;
    let rows = q.query_map([], |r| r.get::<_, String>(0))?;
    Ok(Json(rows.collect::<rusqlite::Result<Vec<_>>>()?.into()))
}

#[derive(Deserialize)]
pub struct NewUser {
    name: String,
    role: Role,
}

/// Creates an account and returns a one-time link for its owner to set a password.
pub async fn add_user(State(app): State<App>, Owner(me): Owner, Json(body): Json<NewUser>) -> Result<Json<Value>> {
    let name = valid_name(&body.name)?;
    let (id, invite) = (random_id(), random_id());
    let added = app.db().get().execute(
        "INSERT OR IGNORE INTO users (id, name, role, invite, invite_until, created) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![id, name, body.role.name(), digest(&invite), now() + INVITE_DAYS * 86_400, now()],
    )?;
    if added == 0 {
        return Err(Error::bad("Someone already uses that name."));
    }
    app.db().log(&me.name, "added account", &format!("{name} ({})", body.role.name()));
    Ok(Json(json!({ "id": id, "invite": invite })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditUser {
    role: Option<Role>,
    disabled: Option<bool>,
    /// Make a new link; the old password stops working once it is used.
    #[serde(default)]
    invite: bool,
    /// Switch off sign-in codes for someone who lost their phone.
    #[serde(default)]
    codes_off: bool,
}

pub async fn edit_user(State(app): State<App>, Owner(me): Owner, Path(id): Path<String>, Json(body): Json<EditUser>) -> Result<Json<Value>> {
    let db = app.db();
    let name: String = db.get().query_row("SELECT name FROM users WHERE id = ?1", [&id], |r| r.get(0)).optional()?.ok_or_else(|| Error::missing("That account"))?;
    if let Some(role) = body.role {
        db.get().execute("UPDATE users SET role = ?1 WHERE id = ?2", params![role.name(), id])?;
        db.log(&me.name, "changed role", &format!("{name}: {}", role.name()));
    }
    if let Some(disabled) = body.disabled {
        db.get().execute("UPDATE users SET disabled = ?1 WHERE id = ?2", params![disabled, id])?;
        db.get().execute("DELETE FROM logins WHERE user = ?1", [&id])?;
        db.log(&me.name, if disabled { "disabled account" } else { "enabled account" }, &name);
    }
    if body.codes_off {
        db.get().execute("UPDATE users SET totp = '', codes = '' WHERE id = ?1", [&id])?;
        db.log(&me.name, "switched off sign-in codes", &name);
    }
    if body.invite {
        let invite = random_id();
        db.get().execute("UPDATE users SET invite = ?1, invite_until = ?2 WHERE id = ?3", params![digest(&invite), now() + INVITE_DAYS * 86_400, id])?;
        db.log(&me.name, "made a new invite link", &name);
        return Ok(Json(json!({ "invite": invite })));
    }
    Ok(Json(json!({ "ok": true })))
}

pub async fn remove_user(State(app): State<App>, Owner(me): Owner, Path(id): Path<String>) -> Result<Json<Value>> {
    let db = app.db();
    let name: Option<String> = db.get().query_row("DELETE FROM users WHERE id = ?1 RETURNING name", [&id], |r| r.get(0)).optional()?;
    db.get().execute("DELETE FROM logins WHERE user = ?1", [&id])?;
    db.log(&me.name, "removed account", &name.ok_or_else(|| Error::missing("That account"))?);
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct Accept {
    invite: String,
    #[serde(default)]
    password: String,
}

/// Opens an invite link: without a password it says whose it is; with one, it sets it and signs in.
pub async fn accept(State(app): State<App>, ClientIp(ip): ClientIp, headers: HeaderMap, Json(body): Json<Accept>) -> Result<Response> {
    let from = format!("ip {ip}");
    app.guard.check(&from)?;
    let found: Option<(String, String)> = app
        .db()
        .get()
        .query_row("SELECT id, name FROM users WHERE invite = ?1 AND invite != '' AND invite_until > ?2 AND disabled = 0", params![digest(&body.invite), now()], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?;
    let Some((id, name)) = found else {
        app.guard.miss(&from);
        return Err(Error::bad("This link has expired or was already used. Ask for a new one."));
    };
    if body.password.is_empty() {
        return Ok(Json(json!({ "name": name })).into_response());
    }
    if body.password.chars().count() < 10 {
        return Err(Error::bad("Use at least 10 characters for the password."));
    }
    let password = body.password;
    let hash = tokio::task::spawn_blocking(move || hash_password(&password)).await??;
    app.db().get().execute("UPDATE users SET hash = ?1, invite = '', invite_until = 0, seen = ?2 WHERE id = ?3", params![hash, now(), id])?;
    app.db().get().execute("DELETE FROM logins WHERE user = ?1", [&id])?;
    app.db().log(&name, "set a password", &ip.to_string());
    sign_in(&app, &id, &headers)
}

pub async fn activity(State(app): State<App>, Owner(_): Owner) -> Result<Json<Value>> {
    let db = app.db();
    let db = db.get();
    let mut q = db.prepare("SELECT at, who, what, detail FROM audit ORDER BY at DESC, rowid DESC LIMIT 500")?;
    let rows =
        q.query_map([], |r| Ok(json!({ "at": r.get::<_, i64>(0)?, "who": r.get::<_, String>(1)?, "what": r.get::<_, String>(2)?, "detail": r.get::<_, String>(3)? })))?;
    Ok(Json(rows.collect::<rusqlite::Result<Vec<_>>>()?.into()))
}

/// A placeholder hash for names that don't exist.
pub fn dummy_hash() -> String {
    hash_password(&random_id()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_in_codes() {
        // From RFC 6238, appendix B, cut to six digits.
        let secret = b"12345678901234567890";
        assert_eq!(code_at(secret, 59 / 30), "287082");
        assert_eq!(code_at(secret, 1_111_111_109 / 30), "081804");
        assert_eq!(base32(secret), "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
        assert_eq!(unbase32(&base32(secret)), secret);
    }

    #[test]
    fn keys_reach_no_further_than_they_should() {
        let user = |readonly, bots: &[&str]| User {
            id: "key:1".into(),
            name: "k".into(),
            role: Role::Editor,
            limits: Some(Limits { readonly, bots: bots.iter().map(|b| b.to_string()).collect() }),
        };
        assert!(user(false, &[]).may(&Method::POST, "/api/bots"));
        assert!(!user(true, &[]).may(&Method::POST, "/api/bots") && user(true, &[]).may(&Method::GET, "/api/bots"));
        let one = user(false, &["guide"]);
        assert!(one.may(&Method::POST, "/api/bots/guide/tables") && !one.may(&Method::GET, "/api/bots/guide2") && !one.may(&Method::GET, "/api/conversations"));
        assert!(User::owner().may(&Method::DELETE, "/anything"));
    }
}
