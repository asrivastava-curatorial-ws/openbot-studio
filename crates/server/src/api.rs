//! Outside APIs described as data.
//!
//! Telegram, WhatsApp, model servers and voices are JSON definitions: addresses, headers, bodies and
//! the expressions that read replies. The built-in ones ship with the app; an edited copy in the
//! settings replaces one, so a changed API can be followed without a new release.

use crate::app::App;
use crate::error::{Error, Result};
use crate::settings::Connection;
use axum::http::StatusCode;
use bytes::Bytes;
use futures_util::StreamExt;
use openbot_core::expr::{eval_str, to_text, truthy, Clock, Scope};
use openbot_core::template::{fill, render};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::sync::LazyLock;
use std::time::Duration;

pub type Vars = Map<String, Value>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ApiDef {
    pub id: String,
    /// chat, stt, tts or channel
    pub kind: String,
    pub name: String,
    pub about: String,
    pub docs: String,
    pub fields: Vec<Field>,
    /// For programs on this computer: the command and its arguments.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub run: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub webhook: Option<Webhook>,
    /// A connection that stays open and brings messages, for services that offer one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub socket: Option<Socket>,
    /// The most characters one message may have; longer ones are divided.
    #[serde(skip_serializing_if = "is_zero")]
    pub limit: usize,
    /// How the service writes bold and links: plain, markdown, html, whatsapp or slack.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub markup: String,
    /// Which database this is, as OpenBot speaks to each in its own way: sqlite, postgres or mysql.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub speaks: String,
    /// How to read an incoming message.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub read: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub calls: BTreeMap<String, Call>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Field {
    pub key: String,
    pub label: String,
    pub value: String,
    pub hint: String,
    pub secret: bool,
    pub required: bool,
    /// Fill in a random value when the connection is made (`true` or `"uuid"`).
    #[serde(skip_serializing_if = "Value::is_null")]
    pub generate: Value,
    /// Offer a list, such as `models`.
    pub pick: String,
    /// The only values there are.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    /// Parts to tick, each with what it means. The value has them one after the other, with spaces.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<(String, String)>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Webhook {
    /// Expression that answers a GET check; null refuses it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub challenge: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<Secret>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<Secret>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jwt: Option<Jwt>,
    /// Expression with an answer to give at once, such as a check inside a POST. Null carries on.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub first: String,
    /// What to answer once a message was taken in. Empty says "ok".
    #[serde(skip_serializing_if = "String::is_empty")]
    pub done: String,
    /// Put the bot's replies into the answer to this very request: a template with `texts` and `choices`.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub answer: Value,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Secret {
    pub header: String,
    /// Where the token is instead, when it isn't in a header: an expression such as `body.token`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub read: String,
    pub secret: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub prefix: String,
    /// sha256 (usual) or sha1
    #[serde(skip_serializing_if = "String::is_empty")]
    pub hash: String,
    /// hex (usual) or base64
    #[serde(skip_serializing_if = "String::is_empty")]
    pub encoding: String,
    /// What is signed, when it isn't just the message: a template with `raw`, `header`, `url` and `body`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub over: String,
}

/// A signed token that the service sends with every message.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Jwt {
    pub issuer: String,
    pub audience: String,
    /// Where the service publishes its keys.
    pub keys: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Socket {
    /// May use `opened`, which the `open` request returns.
    pub url: String,
    /// Values to remember from what arrives, by name. Null keeps the old one.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub keep: BTreeMap<String, String>,
    /// What to send back, and when.
    pub send: Vec<Say>,
    /// Seconds between signs of life; an expression that is looked at until it gives a number.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub every: String,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub beat: Value,
    /// The service asks us to connect again.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub again: String,
    /// Text means something is wrong: show it and connect again.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub fail: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Say {
    /// Empty sends it as soon as the connection is open.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub when: String,
    pub body: Value,
}

/// A signature the service wants on what we send.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Sign {
    pub header: String,
    pub secret: String,
    /// A template; `random` is new each time.
    pub over: String,
    /// The header that carries `random`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub random: String,
}

/// A token of our own (JWT, RS256) that says who we are. The request finds it in `assertion`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Assertion {
    /// The private key, as PEM text.
    pub key: String,
    /// The name of that key, for services that know several.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub claims: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Call {
    pub method: String,
    pub url: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub body: Value,
    /// How the body is written: JSON, `form` for the way web forms do it, or `file` for the file itself.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub encode: String,
    /// Not sent by itself: added to a list that the `send` request takes in one go.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub collect: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sign: Option<Sign>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assert: Option<Assertion>,
    /// Multipart fields; `@audio` and the like attach a file.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub form: BTreeMap<String, String>,
    /// How a streamed reply arrives: `lines` (JSON per line) or `sse`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub stream: String,
    /// Skip the call unless this is true.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub when: String,
    /// The most items it can carry, such as buttons.
    #[serde(skip_serializing_if = "is_zero")]
    pub max: usize,
    pub timeout: u64,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub read: BTreeMap<String, String>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

impl Default for Call {
    fn default() -> Self {
        Self {
            method: "POST".into(),
            url: String::new(),
            headers: BTreeMap::new(),
            body: Value::Null,
            encode: String::new(),
            collect: Value::Null,
            sign: None,
            assert: None,
            form: BTreeMap::new(),
            stream: String::new(),
            when: String::new(),
            max: 0,
            timeout: 20,
            read: BTreeMap::new(),
        }
    }
}

pub const KINDS: [&str; 10] = ["chat", "stt", "tts", "channel", "translate", "email", "mcp", "database", "mailbox", "signin"];

const BUILTIN: [&str; 48] = [
    include_str!("../apis/telegram.json"),
    include_str!("../apis/whatsapp.json"),
    include_str!("../apis/messenger.json"),
    include_str!("../apis/instagram.json"),
    include_str!("../apis/slack.json"),
    include_str!("../apis/discord.json"),
    include_str!("../apis/teams.json"),
    include_str!("../apis/google-chat.json"),
    include_str!("../apis/line.json"),
    include_str!("../apis/viber.json"),
    include_str!("../apis/matrix.json"),
    include_str!("../apis/mattermost.json"),
    include_str!("../apis/rocketchat.json"),
    include_str!("../apis/zulip.json"),
    include_str!("../apis/nextcloud-talk.json"),
    include_str!("../apis/signal.json"),
    include_str!("../apis/twilio.json"),
    include_str!("../apis/android-sms.json"),
    include_str!("../apis/phone.json"),
    include_str!("../apis/webhook.json"),
    include_str!("../apis/ollama.json"),
    include_str!("../apis/openai.json"),
    include_str!("../apis/openai-responses.json"),
    include_str!("../apis/anthropic.json"),
    include_str!("../apis/gemini.json"),
    include_str!("../apis/mcp-http.json"),
    include_str!("../apis/mcp-program.json"),
    include_str!("../apis/postgres.json"),
    include_str!("../apis/mysql.json"),
    include_str!("../apis/sqlite.json"),
    include_str!("../apis/imap.json"),
    include_str!("../apis/whisper.json"),
    include_str!("../apis/openai-stt.json"),
    include_str!("../apis/stt-program.json"),
    include_str!("../apis/espeak.json"),
    include_str!("../apis/piper.json"),
    include_str!("../apis/openai-tts.json"),
    include_str!("../apis/tts-program.json"),
    include_str!("../apis/libretranslate.json"),
    include_str!("../apis/bhashini.json"),
    include_str!("../apis/google-translate.json"),
    include_str!("../apis/smtp.json"),
    include_str!("../apis/mail-api.json"),
    include_str!("../apis/google-signin.json"),
    include_str!("../apis/google-service.json"),
    include_str!("../apis/microsoft-signin.json"),
    include_str!("../apis/oauth2.json"),
    include_str!("../apis/oauth2-program.json"),
];

pub fn builtin() -> &'static [ApiDef] {
    static READ: LazyLock<Vec<ApiDef>> = LazyLock::new(|| BUILTIN.iter().map(|s| serde_json::from_str(s).expect("built-in API definition")).collect());
    &READ
}

impl ApiDef {
    pub fn call(&self, name: &str) -> Result<&Call> {
        self.calls.get(name).ok_or_else(|| Error::bad(format!("{} has no \"{name}\" request.", self.name)))
    }

    /// Finds mistakes in an edited definition.
    pub fn check(&self) -> Result<()> {
        let parse = |what: &str, src: &str| {
            if src.is_empty() {
                return Ok(());
            }
            if let Some(js) = src.trim_start().strip_prefix("js:") {
                return crate::code::check(&format!("return ({js}\n)")).map_err(|e| Error::bad(format!("{what}: {e}")));
            }
            openbot_core::expr::parse(src).map(|_| ()).map_err(|e| Error::bad(format!("{what}: {e}")))
        };
        let template = |what: &str, src: &str| {
            for part in openbot_core::template::parts(src).into_iter().flatten() {
                parse(what, part)?;
            }
            Ok::<_, Error>(())
        };
        fn walk(v: &Value, f: &mut dyn FnMut(&str, bool) -> Result<()>) -> Result<()> {
            match v {
                Value::String(s) => match s.trim().strip_prefix('=') {
                    Some(e) => f(e, true),
                    None => f(s, false),
                },
                Value::Array(a) => a.iter().try_for_each(|v| walk(v, f)),
                Value::Object(m) => m.iter().try_for_each(|(k, v)| match v {
                    Value::String(s) if k == "$each" || k == "$if" => f(s.trim_start_matches('='), true),
                    _ => walk(v, f),
                }),
                _ => Ok(()),
            }
        }
        if !self.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || self.id.is_empty() {
            return Err(Error::bad("The id may only have letters, digits and hyphens."));
        }
        if !KINDS.contains(&self.kind.as_str()) {
            return Err(Error::bad(format!("The kind must be one of: {}.", KINDS.join(", "))));
        }
        for (k, v) in &self.read {
            parse(&format!("Incoming \"{k}\""), v)?;
        }
        for arg in &self.run {
            template("Command", arg)?;
        }
        if let Some(w) = &self.webhook {
            parse("Webhook check", &w.challenge)?;
            parse("Webhook first answer", &w.first)?;
            walk(&w.answer, &mut |s, expr| if expr { parse("Webhook answer", s) } else { template("Webhook answer", s) })?;
        }
        if let Some(s) = &self.socket {
            template("Socket address", &s.url)?;
            s.keep.iter().try_for_each(|(k, v)| parse(&format!("Socket \"{k}\""), v))?;
            parse("Socket: every", &s.every)?;
            parse("Socket: fail", &s.fail)?;
            parse("Socket: again", &s.again)?;
            for x in &s.send {
                parse("Socket: when", &x.when)?;
                walk(&x.body, &mut |s, expr| if expr { parse("Socket: send", s) } else { template("Socket: send", s) })?;
            }
            walk(&s.beat, &mut |s, expr| if expr { parse("Socket: beat", s) } else { template("Socket: beat", s) })?;
        }
        for (name, c) in &self.calls {
            template(&format!("{name}: address"), &c.url)?;
            parse(&format!("{name}: when"), &c.when)?;
            c.headers.values().try_for_each(|v| template(&format!("{name}: header"), v))?;
            c.form.values().try_for_each(|v| template(&format!("{name}: form"), v))?;
            c.read.iter().try_for_each(|(k, v)| parse(&format!("{name}: reply \"{k}\""), v))?;
            if let Some(a) = &c.assert {
                template(&format!("{name}: key"), &a.key)?;
                template(&format!("{name}: name of the key"), &a.id)?;
            }
            for body in [&c.body, &c.collect, c.assert.as_ref().map_or(&Value::Null, |a| &a.claims)] {
                walk(body, &mut |s, expr| if expr { parse(&format!("{name}: body"), s) } else { template(&format!("{name}: body"), s) })?;
            }
        }
        Ok(())
    }
}

/// The values a connection's templates can use: its fields, or their defaults.
pub fn vars(def: &ApiDef, conn: &Connection) -> Vars {
    def.fields
        .iter()
        .map(|f| {
            let v = conn.values.get(&f.key).filter(|v| !v.trim().is_empty()).unwrap_or(&f.value);
            let v = if f.key.to_lowercase().ends_with("url") { v.trim().trim_end_matches('/') } else { v.trim() };
            (f.key.clone(), v.into())
        })
        .collect()
}

/// The same for a request that goes out now. A field may name something that is kept in Settings, such as
/// `{{secret.google}}`, which for a sign-in is an access token that has not run out.
pub async fn values(app: &App, def: &ApiDef, conn: &Connection) -> Vars {
    let mut out = vars(def, conn);
    let named = |v: &Value| v.as_str().is_some_and(|s| s.contains("secret."));
    if !out.values().any(named) {
        return out;
    }
    let text = Value::Object(out.clone()).to_string();
    let keys = Map::from_iter([("secret".to_string(), serde_json::json!(crate::signin::fresh(app, &text).await))]);
    let s = scope(&keys, vec![]);
    for v in out.values_mut().filter(|v| named(v)) {
        *v = render(v.as_str().unwrap_or(""), &s).into();
    }
    out
}

pub struct Blob {
    pub name: String,
    pub mime: String,
    pub bytes: Bytes,
}

pub type Files<'a> = HashMap<&'a str, Blob>;

pub struct Clients {
    /// For this computer and the local network: never through a proxy.
    local: reqwest::Client,
    web: reqwest::Client,
}

impl Default for Clients {
    fn default() -> Self {
        let make = |b: reqwest::ClientBuilder| {
            b.connect_timeout(Duration::from_secs(10))
                .user_agent(concat!("OpenBotStudio/", env!("CARGO_PKG_VERSION")))
                .redirect(reqwest::redirect::Policy::custom(|a| {
                    // Never carry a request, or its credentials, to a different host.
                    let same = a.previous().last().is_some_and(|p| p.host_str() == a.url().host_str());
                    if same && a.previous().len() < 5 {
                        a.follow()
                    } else {
                        a.stop()
                    }
                }))
                .build()
                .expect("HTTP client")
        };
        Self { local: make(reqwest::Client::builder().no_proxy()), web: make(reqwest::Client::builder()) }
    }
}

/// Whether an address is on this computer or a private network.
pub fn is_local(url: &reqwest::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(d)) => d == "localhost" || d.ends_with(".localhost") || d.ends_with(".local") || !d.contains('.'),
        Some(url::Host::Ipv4(ip)) => local_ip(ip.into()),
        Some(url::Host::Ipv6(ip)) => local_ip(ip.into()),
        None => false,
    }
}

fn local_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_loopback() || v.is_private() || v.is_link_local() || v.is_unspecified(),
        IpAddr::V6(v) => v.is_loopback() || (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80,
    }
}

impl Clients {
    pub fn pick(&self, url: &reqwest::Url) -> &reqwest::Client {
        if is_local(url) {
            &self.local
        } else {
            &self.web
        }
    }
}

/// A request with every template filled in.
#[derive(Clone, Debug)]
pub struct Ready {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Value,
    /// Write the body the way web forms do.
    pub as_form: bool,
    /// The body is the file itself.
    pub as_file: bool,
    pub form: Vec<(String, String)>,
    pub timeout: u64,
    /// The answer comes bit by bit, and the time limit is for each bit.
    pub streamed: bool,
}

fn scope<'a>(vars: &'a Vars, extra: Vec<(&'a str, Value)>) -> Scope<'a> {
    Scope { vars, extra, clock: clock() }
}

pub fn clock() -> Clock {
    let now = chrono::Local::now();
    Clock { unix: now.timestamp(), offset_min: now.offset().local_minus_utc() / 60 }
}

pub fn prepare(call: &Call, vars: &Vars) -> Result<Ready> {
    // Something new each time, for services that want to tell repeated requests apart.
    let mut s = scope(vars, vec![("random", crate::auth::random_id().into())]);
    if let Some(a) = &call.assert {
        let claims = fill(&a.claims, &mut s)?;
        let token = crate::jwt::sign(&render(&a.key, &s), &render(&a.id, &s), &claims)?;
        s.extra.push(("assertion", token.into()));
    }
    let mut headers: Vec<(String, String)> = call.headers.iter().map(|(k, v)| (k.clone(), render(v, &s))).filter(|(_, v)| !v.is_empty()).collect();
    if let Some(sign) = &call.sign {
        if !sign.random.is_empty() {
            headers.push((sign.random.clone(), render("{{random}}", &s)));
        }
        headers.push((sign.header.clone(), crate::auth::hex(&hmac256(render(&sign.secret, &s).as_bytes(), render(&sign.over, &s).as_bytes()))));
    }
    Ok(Ready {
        method: call.method.to_uppercase(),
        url: render(&call.url, &s),
        headers,
        as_form: call.encode == "form",
        as_file: call.encode == "file",
        form: call.form.iter().map(|(k, v)| (k.clone(), if v.starts_with('@') { v.clone() } else { render(v, &s) })).filter(|(_, v)| !v.is_empty()).collect(),
        body: fill(&call.body, &mut s)?,
        timeout: call.timeout.clamp(1, 600),
        streamed: !call.stream.is_empty(),
    })
}

pub fn hmac256(key: &[u8], text: &[u8]) -> Vec<u8> {
    use hmac::{Hmac, Mac};
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(key).expect("any key length works");
    mac.update(text);
    mac.finalize().into_bytes().to_vec()
}

/// Fills in a template that isn't part of a request, such as a collected message.
pub fn filled(tpl: &Value, vars: &Vars, extra: Vec<(&'static str, Value)>) -> Result<Value> {
    Ok(fill(tpl, &mut scope(vars, extra))?)
}

/// Whether a call applies right now.
pub fn applies(call: &Call, vars: &Vars) -> bool {
    call.when.is_empty() || truthy(&read(&call.when, vars, vec![]))
}

/// Reads a named value from a reply.
pub fn pick(call: &Call, name: &str, vars: &Vars, key: &'static str, reply: &Value) -> Value {
    call.read.get(name).map(|src| read(src, vars, vec![(key, reply.clone())])).unwrap_or(Value::Null)
}

/// Evaluates an incoming-message expression.
pub fn read(src: &str, vars: &Vars, extra: Vec<(&'static str, Value)>) -> Value {
    if let Some(js) = src.trim_start().strip_prefix("js:") {
        let own = Value::Object(vars.clone());
        let mut names: Vec<(&str, &Value)> = extra.iter().map(|(k, v)| (*k, v)).collect();
        names.push(("fields", &own));
        return crate::code::eval(js, &names).unwrap_or(Value::Null);
    }
    eval_str(src, &scope(vars, extra)).unwrap_or(Value::Null)
}

/// Removes secrets from text that will be shown or logged.
pub fn mask(text: &str, def: &ApiDef, vars: &Vars) -> String {
    let secrets = def.fields.iter().filter(|f| f.secret).filter_map(|f| vars.get(&f.key)?.as_str()).filter(|s| s.len() > 3);
    secrets.fold(text.to_string(), |t, s| t.replace(s, "•••"))
}

pub async fn send(app: &App, ready: Ready, mut files: Files<'_>) -> Result<reqwest::Response> {
    let url = reqwest::Url::parse(&ready.url).map_err(|_| Error::bad("The address isn't valid."))?;
    if !["http", "https"].contains(&url.scheme()) {
        return Err(Error::bad("The address must start with http:// or https://."));
    }
    let host = url.host_str().unwrap_or("").to_string();
    let method = reqwest::Method::from_bytes(ready.method.as_bytes()).map_err(|_| Error::bad("That method isn't valid."))?;
    let limit = Duration::from_secs(ready.timeout);
    let mut req = app.http.pick(&url).request(method, url).timeout(if ready.streamed { Duration::from_secs(6 * 3600) } else { limit });
    for (k, v) in &ready.headers {
        req = req.header(k, v);
    }
    if !ready.form.is_empty() {
        let mut form = reqwest::multipart::Form::new();
        for (k, v) in ready.form {
            form = match v.strip_prefix('@') {
                Some(name) => {
                    let blob = files.remove(name).ok_or_else(|| Error::bad(format!("There is no \"{name}\" file to send.")))?;
                    let part = reqwest::multipart::Part::stream(blob.bytes).file_name(blob.name);
                    form.part(k, part.mime_str(&blob.mime).map_err(|e| Error::bad(e.to_string()))?)
                }
                None => form.text(k, v),
            };
        }
        req = req.multipart(form);
    } else if ready.as_file {
        let blob = files.remove("file").ok_or_else(|| Error::bad("There is no file to send."))?;
        req = req.header(reqwest::header::CONTENT_TYPE, blob.mime).body(blob.bytes);
    } else if ready.as_form {
        let mut pairs = url::form_urlencoded::Serializer::new(String::new());
        for (k, v) in ready.body.as_object().into_iter().flatten() {
            for v in openbot_core::expr::list(v) {
                pairs.append_pair(k, &to_text(&v));
            }
        }
        req = req.header(reqwest::header::CONTENT_TYPE, "application/x-www-form-urlencoded").body(pairs.finish());
    } else if !ready.body.is_null() {
        req = req.json(&ready.body);
    }
    let late = || Error::new(StatusCode::BAD_GATEWAY, format!("{host} took too long to answer."));
    tokio::time::timeout(limit, req.send()).await.map_err(|_| late())?.map_err(|e| {
        let why = if e.is_connect() {
            "isn't reachable"
        } else if e.is_timeout() {
            "took too long to answer"
        } else {
            "couldn't be used"
        };
        Error::new(StatusCode::BAD_GATEWAY, format!("{host} {why}."))
    })
}

/// Goes on to another address when a download was moved there, without carrying any keys along.
pub async fn follow(app: &App, res: reqwest::Response) -> Result<reqwest::Response> {
    if !res.status().is_redirection() {
        return Ok(res);
    }
    let next = res.headers().get(reqwest::header::LOCATION).and_then(|v| v.to_str().ok()).and_then(|l| res.url().join(l).ok());
    let next = next.filter(|u| u.scheme() == "https" || is_local(u)).ok_or_else(|| Error::bad("The download was moved to an address that can't be used."))?;
    app.http
        .pick(&next)
        .get(next.clone())
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .map_err(|_| Error::bad(format!("{} isn't reachable.", next.host_str().unwrap_or(""))))
}

/// Turns an error status into a message that says what the other side said.
pub async fn ok(res: reqwest::Response) -> Result<reqwest::Response> {
    if res.status().is_success() {
        return Ok(res);
    }
    let (status, host) = (res.status().as_u16(), res.url().host_str().unwrap_or("").to_string());
    let text = res.text().await.unwrap_or_default();
    let detail = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| [&v["description"], &v["error"]["message"], &v["error_description"], &v["error"], &v["message"]].into_iter().find(|v| v.is_string()).map(to_text));
    let detail = openbot_core::engine::clip(detail.as_deref().unwrap_or(&text).trim(), 300);
    Err(Error::new(StatusCode::BAD_GATEWAY, format!("{host} answered {status}: {detail}")))
}

/// Makes a call and returns its JSON reply.
pub async fn call(app: &App, call: &Call, vars: &Vars, files: Files<'_>) -> Result<Value> {
    // Files can only be sent once, so only plain requests are repeated when the service asks to slow down.
    let again = files.is_empty();
    let mut res = send(app, prepare(call, vars)?, files).await?;
    if again && res.status() == 429 {
        let wait = res.headers().get("retry-after").and_then(|v| v.to_str().ok()?.trim().parse::<f64>().ok()).unwrap_or(2.0);
        if wait <= 30.0 {
            tokio::time::sleep(Duration::from_secs_f64(wait.max(0.2))).await;
            res = send(app, prepare(call, vars)?, Files::new()).await?;
        }
    }
    let res = ok(res).await?;
    let bytes = limited(res, 32 << 20).await?;
    if bytes.is_empty() {
        return Ok(Value::Null);
    }
    let reply: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| String::from_utf8_lossy(&bytes).into_owned().into());
    // Some services answer "200 OK" and put the problem inside.
    let problem = to_text(&pick(call, "error", vars, "response", &reply));
    if !problem.trim().is_empty() {
        return Err(Error::new(StatusCode::BAD_GATEWAY, openbot_core::engine::clip(problem.trim(), 300)));
    }
    Ok(reply)
}

pub async fn limited(res: reqwest::Response, max: usize) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut body = res.bytes_stream();
    while let Some(part) = body.next().await {
        let part = part.map_err(|e| Error::new(StatusCode::BAD_GATEWAY, format!("The connection broke: {e}")))?;
        if out.len() + part.len() > max {
            return Err(Error::bad("The reply is too large."));
        }
        out.extend_from_slice(&part);
    }
    Ok(out)
}

// ---- Language models ---------------------------------------------------------------------------

pub fn is_embedder(name: &str) -> bool {
    let n = name.to_lowercase();
    ["embed", "bge", "minilm", "rerank", "e5-"].iter().any(|k| n.contains(k))
}

pub async fn models(app: &App, conn: &Connection) -> Result<Vec<String>> {
    let def = app.api(&conn.api)?;
    let v = values(app, &def, conn).await;
    let c = def.call("models")?;
    let reply = call(app, c, &v, Files::new()).await?;
    let list = pick(c, "list", &v, "response", &reply);
    Ok(list.as_array().into_iter().flatten().map(to_text).filter(|s| !s.is_empty()).collect())
}

/// The name of the embedding model that is set up beside the language model, if there is one.
pub async fn embedder(app: &App) -> Option<String> {
    let conn = app.chat_connection().await?;
    let def = app.api(&conn.api).ok()?;
    let model = to_text(vars(&def, &conn).get("embedModel")?);
    (!model.is_empty() && def.calls.contains_key("embed")).then(|| format!("{} {model}", conn.api))
}

/// Embeds texts, or returns None when no embedding model is set up.
pub async fn embed(app: &App, texts: Vec<String>) -> Result<Option<Vec<Vec<f32>>>> {
    let Some(conn) = app.chat_connection().await else { return Ok(None) };
    let def = app.api(&conn.api)?;
    let mut v = values(app, &def, &conn).await;
    if v.get("embedModel").is_none_or(|m| to_text(m).is_empty()) || !def.calls.contains_key("embed") {
        return Ok(None);
    }
    let count = texts.len();
    v.insert("texts".into(), texts.into());
    let c = def.call("embed")?;
    let reply = call(app, c, &v, Files::new()).await?;
    let vectors: Vec<Vec<f32>> = serde_json::from_value(pick(c, "vectors", &v, "response", &reply))?;
    if vectors.len() != count {
        return Err(Error::bad("The embedding model returned the wrong number of results."));
    }
    Ok(Some(vectors))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn builtin_definitions_are_sound() {
        for def in builtin() {
            def.check().unwrap_or_else(|e| panic!("{}: {e}", def.id));
            let again: ApiDef = serde_json::from_value(json!(def)).unwrap();
            assert_eq!(again, *def);
        }
    }

    fn ready(api: &str, call: &str, values: &[(&str, &str)], extra: Value) -> Ready {
        let def = builtin().iter().find(|d| d.id == api).unwrap();
        let conn = Connection { values: values.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), ..Default::default() };
        let mut v = vars(def, &conn);
        v.extend(extra.as_object().unwrap().clone());
        prepare(def.call(call).unwrap(), &v).unwrap()
    }

    #[test]
    fn telegram_requests() {
        let choices = json!([{"id": "a", "label": "Engine Hall"}, {"id": "b", "label": "Dome"}]);
        let r = ready("telegram", "choices", &[("token", "12:AB")], json!({"peer": 77, "text": "Which?", "choices": choices}));
        assert_eq!(r.url, "https://api.telegram.org/bot12:AB/sendMessage");
        assert_eq!(
            r.body,
            json!({"chat_id": 77, "text": "Which?", "parse_mode": "HTML", "reply_markup": {"inline_keyboard": [
            [{"text": "Engine Hall", "callback_data": "a"}], [{"text": "Dome", "callback_data": "b"}]]}})
        );
    }

    #[test]
    fn whatsapp_requests_fit_its_limits_and_both_kinds_of_id() {
        let values = [("phoneId", "555"), ("token", "T"), ("appSecret", "S")];
        let r = ready("whatsapp", "text", &values, json!({"peer": "919876543210", "text": "Hi"}));
        assert_eq!(r.url, "https://graph.facebook.com/v27.0/555/messages");
        assert_eq!((r.body["to"].as_str(), r.body.get("recipient")), (Some("919876543210"), None));
        let r = ready("whatsapp", "text", &values, json!({"peer": "IN.13491208655302741918", "text": "Hi"}));
        assert_eq!((r.body.get("to"), r.body["recipient"].as_str()), (None, Some("IN.13491208655302741918")));
        let many = |n: usize| (0..n).map(|i| json!({"id": format!("c{i}"), "label": "A label that is far too long"})).collect::<Vec<_>>();
        let few = ready("whatsapp", "choices", &values, json!({"peer": "91", "text": "Pick", "choices": many(3), "menu": "Options"}));
        assert_eq!(few.body["interactive"]["type"], "button");
        let title = few.body["interactive"]["action"]["buttons"][0]["reply"]["title"].as_str().unwrap().chars().count();
        assert!(title <= 20);
        let more = ready("whatsapp", "choices", &values, json!({"peer": "91", "text": "Pick", "choices": many(8), "menu": "Options"}));
        assert_eq!(more.body["interactive"]["action"]["sections"][0]["rows"].as_array().unwrap().len(), 8);
    }

    #[test]
    fn optional_parts_disappear() {
        let r = ready("openai", "chat", &[("model", "m")], json!({"messages": [{"role": "user", "text": "hi"}], "temperature": 0.3, "maxTokens": 50}));
        assert!(r.headers.is_empty(), "no key, no header");
        assert_eq!(r.body["messages"][0], json!({"role": "user", "content": "hi"}));
        let r = ready("openai", "chat", &[("key", "k"), ("url", "http://x/v1/")], json!({"messages": []}));
        assert_eq!(r.headers, [("Authorization".to_string(), "Bearer k".to_string())]);
        assert_eq!(r.url, "http://x/v1/chat/completions");
        let r = ready("piper", "speak", &[], json!({"text": "hi", "voice": "", "speed": 1.25}));
        assert_eq!(r.body, json!({"text": "hi", "length_scale": 0.8}));
    }

    #[test]
    fn local_addresses() {
        let local = |u: &str| is_local(&reqwest::Url::parse(u).unwrap());
        assert!(local("http://127.0.0.1:1/") && local("http://192.168.1.5/") && local("http://gpu-box:80/") && local("http://[::1]/"));
        assert!(!local("https://api.telegram.org/") && !local("http://8.8.8.8/"));
    }
}
