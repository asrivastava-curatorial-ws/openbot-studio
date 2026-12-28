//! Conversations: running the engine for each visitor and keeping what happened.

use crate::api;
use crate::app::App;
use crate::auth::random_id;
use crate::db::{now, SessionRow};
use crate::error::{Error, Result};
use crate::improve::Trouble;
use crate::publish::{self, Bundle};
use crate::stats::Tally;
use crate::{bots, channels, effects, hooks, improve, knowledge, runs, signin, stats, tables, translate};
use axum::http::StatusCode;
use openbot_core::engine::{clip, variables, Outcome};
use openbot_core::expr::to_text;
use openbot_core::model::Kind;
use openbot_core::search::Index;
use openbot_core::text::{speakable, split_sentences};
use openbot_core::{Bot, Effect, Engine, Event, Input, Mode, Packs, Session};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::IpAddr;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, Notify};

/// A bot ready to talk: its flows and its searchable documents.
pub struct Loaded {
    pub bot: Bot,
    pub index: Arc<Index>,
    pub rev: i64,
    /// The flow stores things about people, so visitors have to be recognised.
    pub remembers: bool,
    /// Some step gives out the address at which another program lets the flow go on.
    pub resumes: bool,
    /// What worked out the meanings of the documents. Empty when they can't be compared.
    pub embedder: String,
    /// The kept keys and sign-ins it uses, written as in formulas.
    pub keys: String,
    /// Files that belong to the bot, when it isn't in the database: for tests from a file.
    pub assets: Arc<BTreeMap<String, publish::Asset>>,
}

impl Loaded {
    fn new(bot: Bot, index: Index, rev: i64, embedders: Vec<String>) -> Self {
        let text = json!([bot.nodes, bot.tools, bot.routines]).to_string();
        let remembers = text.contains("contact.") || bot.agents.values().any(|a| a.uses.iter().any(|u| u.id == "memory"));
        let resumes = text.contains("resume_url");
        let keys: std::collections::BTreeSet<&str> =
            text.split("secret.").skip(1).map(|t| t.split(|c| !openbot_core::expr::is_name_char(c)).next().unwrap_or("")).collect();
        let keys = keys.into_iter().map(|k| format!("secret.{k} ")).collect();
        let embedder = embedders.first().filter(|e| embedders.iter().all(|x| x == *e)).cloned().unwrap_or_default();
        Self { bot, index: Arc::new(index), rev, remembers, resumes, keys, embedder, assets: Arc::default() }
    }
}

/// What the engine needs to know from the server for one turn.
pub struct Gear {
    packs: Arc<Packs>,
    model: bool,
    meaning: Option<Arc<crate::meaning::View>>,
    pub secrets: Value,
    tables: Vec<tables::Table>,
}

impl Gear {
    pub async fn of(app: &App, loaded: &Loaded) -> Self {
        let bot = &loaded.bot;
        let own = bot.agents.values().any(|a| !a.server.is_empty()) || bot.nodes.values().any(|n| matches!(&n.kind, Kind::Ai(a) if !a.server.is_empty()));
        let uses_tables = bot.agents.values().any(|a| a.uses.iter().any(|u| u.id.starts_with("table:")));
        Self {
            packs: app.packs(),
            model: uses_model(bot) && (own || app.chat_connection().await.is_some()),
            meaning: app.meaning.view(app, bot),
            secrets: json!(signin::fresh(app, &loaded.keys).await),
            tables: if uses_tables { tables::all(app, &bot.id, false).unwrap_or_default() } else { vec![] },
        }
    }

    /// For tests, which bring their own tables, and sometimes what the model says.
    pub fn with(self, tables: Vec<tables::Table>, model: bool) -> Self {
        Self { tables, model: self.model || model, ..self }
    }

    pub fn engine<'a>(&'a self, bot: &'a Bot) -> Engine<'a> {
        Engine {
            model: self.model,
            meaning: self.meaning.as_deref().map(|m| m as _),
            secrets: Some(&self.secrets),
            tables: &self.tables,
            js: Some(&crate::code::eval),
            ..Engine::new(bot, &self.packs, clock(bot))
        }
    }
}

/// Only one agent of a bot, when that is what a run or a test is about.
fn alone(loaded: Arc<Loaded>, state: &Session) -> Arc<Loaded> {
    let Some(only) = state.vars.get(runs::ALONE) else { return loaded };
    let bot = loaded.bot.alone(only["agent"].as_str().unwrap_or(""), only["task"].as_str().unwrap_or(""));
    Arc::new(Loaded { bot, index: loaded.index.clone(), keys: loaded.keys.clone(), embedder: loaded.embedder.clone(), assets: loaded.assets.clone(), ..*loaded })
}

/// One conversation in progress.
pub struct Live {
    pub id: String,
    pub bot: String,
    pub draft: bool,
    pub channel: String,
    pub peer: String,
    /// The person, when they can be recognised next time.
    pub contact: String,
    loaded: RwLock<Arc<Loaded>>,
    pub state: tokio::sync::Mutex<Session>,
    out: broadcast::Sender<Arc<str>>,
    stop: Notify,
    seen: AtomicI64,
    /// When a visitor started waiting for a person, and for how long at most.
    waiting: Mutex<Option<(Instant, u64)>>,
    /// When silence counts as such, and how long it has to last.
    quiet: Mutex<Option<(Instant, Duration)>>,
    pub debug: Debug,
    /// The choices were last shown as a numbered list, so a number is an answer.
    pub numbered: std::sync::atomic::AtomicBool,
    /// What a run has done so far.
    pub log: Mutex<runs::Log>,
    /// Somebody stopped this run.
    pub cancelled: std::sync::atomic::AtomicBool,
}

/// For authors: stopping a test conversation at a step.
#[derive(Default)]
pub struct Debug {
    pub stops: Mutex<HashSet<String>>,
    /// Stop before every step.
    pub stepping: std::sync::atomic::AtomicBool,
    pub go: Notify,
    /// Changes to variables made while stopped.
    pub sets: Mutex<Vec<(String, Value)>>,
    pub quit: std::sync::atomic::AtomicBool,
}

impl Debug {
    fn stops_at(&self, node: &str) -> bool {
        self.stepping.load(Ordering::Relaxed) || self.stops.lock().unwrap().contains(node)
    }
}

/// How many requests an address may still make, and when that was worked out.
type Allowance = (f64, Instant);

#[derive(Default)]
pub struct Hub {
    live: Mutex<HashMap<String, Arc<Loaded>>>,
    drafts: Mutex<HashMap<String, Arc<Loaded>>>,
    sessions: Mutex<HashMap<String, Arc<Live>>>,
    limits: Mutex<HashMap<(IpAddr, &'static str), Allowance>>,
    /// Emails of the last hour, by conversation, address and bot.
    mails: Mutex<HashMap<String, Vec<i64>>>,
    /// Some bot was published, or taken back.
    pub changed: std::sync::atomic::AtomicBool,
}

/// What clients see besides the engine's own events.
#[derive(Serialize)]
#[serde(tag = "t", rename_all = "camelCase")]
pub enum Note<'a> {
    User {
        id: String,
        text: &'a str,
        #[serde(skip_serializing_if = "str::is_empty")]
        image: &'a str,
    },
    Delta {
        id: &'a str,
        text: &'a str,
    },
    /// A sentence that is ready to be spoken.
    Say {
        id: &'a str,
        text: &'a str,
    },
    /// The bot is about to say something.
    Typing,
    Heard {
        text: &'a str,
    },
    Error {
        text: &'a str,
    },
    /// For authors: the state after a turn, or while stopped at a step.
    Vars {
        vars: Value,
        #[serde(skip_serializing_if = "str::is_empty")]
        held: &'a str,
    },
    /// For authors: what a step sent to the outside, and what came back.
    Data {
        node: &'a str,
        sent: &'a Value,
        got: &'a Value,
        ms: u64,
        tries: u32,
    },
    /// For authors: what a colleague has to decide now, or nothing.
    Asks {
        asks: Option<Value>,
    },
    /// For authors: what a code step printed.
    Log {
        node: &'a str,
        text: &'a str,
    },
    /// The bot has finished; it is the visitor's turn.
    Idle,
}

impl Live {
    /// One that nobody listens to, for work that belongs to something else.
    pub fn quiet(id: String, bot: &str, draft: bool, loaded: Arc<Loaded>) -> Self {
        Self::make(id, bot, draft, runs::RUN, loaded, Session::default())
    }

    fn make(id: String, bot: &str, draft: bool, channel: &str, loaded: Arc<Loaded>, state: Session) -> Self {
        Self {
            id,
            bot: bot.into(),
            draft,
            channel: channel.into(),
            peer: String::new(),
            contact: String::new(),
            loaded: RwLock::new(loaded),
            state: tokio::sync::Mutex::new(state),
            out: broadcast::channel(512).0,
            stop: Notify::new(),
            seen: AtomicI64::new(now()),
            waiting: Mutex::default(),
            quiet: Mutex::default(),
            debug: Debug::default(),
            numbered: Default::default(),
            log: Mutex::default(),
            cancelled: Default::default(),
        }
    }

    pub fn send(&self, item: &impl Serialize) {
        if let Ok(text) = serde_json::to_string(item) {
            let _ = self.out.send(text.into());
        }
    }
    pub fn listen(&self) -> broadcast::Receiver<Arc<str>> {
        self.out.subscribe()
    }
    pub fn stop(&self) {
        self.stop.notify_waiters();
        self.debug.quit.store(true, Ordering::Relaxed);
        self.debug.go.notify_one();
    }
    pub async fn stopped(&self) {
        self.stop.notified().await;
    }
    pub fn loaded(&self) -> Arc<Loaded> {
        self.loaded.read().unwrap().clone()
    }
    /// The language the visitor speaks.
    pub async fn lang(&self) -> String {
        let s = self.state.lock().await;
        if s.speaks.is_empty() {
            s.lang.clone()
        } else {
            s.speaks.clone()
        }
    }
    /// Whether the bot is listening for whatever someone may want, rather than for one answer.
    pub async fn takes_anything(&self) -> bool {
        let s = self.state.lock().await;
        let loaded = self.loaded();
        let here = s.at.as_ref().and_then(|n| loaded.bot.nodes.get(n)).map(|n| &n.kind);
        s.mode != Mode::Bot || matches!(here, Some(Kind::Route(_) | Kind::Ai(_) | Kind::Agent(_) | Kind::Knowledge(_)))
    }
    pub fn stop_waiting(&self) {
        *self.waiting.lock().unwrap() = None;
    }
    /// The visitor is typing, speaking, or still listening to the bot, which isn't silence.
    pub fn here(&self) {
        if let Some((at, long)) = self.quiet.lock().unwrap().as_mut() {
            *at = Instant::now() + *long;
        }
    }
    /// How long until the bot does something about the silence.
    pub fn patience(&self) -> Option<Duration> {
        self.quiet.lock().unwrap().map(|(at, _)| at.saturating_duration_since(Instant::now()))
    }
}

impl Hub {
    pub fn forget_live(&self, bot: &str) {
        self.live.lock().unwrap().remove(bot);
        self.changed.store(true, Ordering::Relaxed);
    }
    pub fn forget_draft(&self, bot: &str) {
        self.drafts.lock().unwrap().remove(bot);
    }
    pub fn forget(&self, bot: &str) {
        self.forget_live(bot);
        self.forget_draft(bot);
        self.sessions.lock().unwrap().retain(|_, s| s.bot != bot);
    }
    pub fn forget_session(&self, id: &str) {
        self.sessions.lock().unwrap().remove(id);
    }
    /// Frees the memory of conversations and runs that rest. They come back from the database when someone
    /// needs them.
    pub fn tidy(&self) {
        let mut map = self.sessions.lock().unwrap();
        // A crowd has to make room sooner.
        let rest = if map.len() > 5000 { 120 } else { 1800 };
        map.retain(|_, live| {
            let used = Arc::strong_count(live) > 1 || live.out.receiver_count() > 0;
            let timed = || live.waiting.lock().unwrap().is_some() || live.quiet.lock().unwrap().is_some();
            let over = || live.state.try_lock().is_ok_and(|s| s.mode == Mode::Ended);
            let idle = now() - live.seen.load(Ordering::Relaxed);
            used || timed() || idle < 60 || idle < rest && !over()
        });
    }
    /// After another database has taken this one's place.
    pub fn forget_all(&self) {
        self.changed.store(true, Ordering::Relaxed);
        self.live.lock().unwrap().clear();
        self.drafts.lock().unwrap().clear();
        self.sessions.lock().unwrap().clear();
    }
    /// Conversations in memory, and those someone is watching.
    pub fn count(&self) -> (usize, usize) {
        let map = self.sessions.lock().unwrap();
        (map.len(), map.values().filter(|s| s.out.receiver_count() > 0).count())
    }

    /// Lets an email go out unless one of these has had its share for this hour.
    pub fn allow_mail(&self, limits: &[(String, usize)]) -> Result<()> {
        let mut map = self.mails.lock().unwrap();
        let hour_ago = now() - 3600;
        map.retain(|_, sent| {
            sent.retain(|t| *t > hour_ago);
            !sent.is_empty()
        });
        if limits.iter().any(|(name, most)| map.get(name).is_some_and(|sent| sent.len() >= *most)) {
            return Err(Error::new(StatusCode::TOO_MANY_REQUESTS, "Too many emails in one hour."));
        }
        limits.iter().for_each(|(name, _)| map.entry(name.clone()).or_default().push(now()));
        Ok(())
    }

    /// Allows `per_minute` actions a minute per address, with a short burst.
    pub fn allow(&self, app: &App, ip: IpAddr, what: &'static str, per_minute: u32) -> Result<()> {
        // Kiosks and tools on this computer are trusted, unless everyone arrives through a local proxy.
        if ip.is_loopback() && !app.options.trust_proxy {
            return Ok(());
        }
        let mut map = self.limits.lock().unwrap();
        if map.len() > 50_000 {
            map.retain(|_, (_, at)| at.elapsed() < Duration::from_secs(120));
        }
        let rate = f64::from(per_minute) / 60.0;
        let burst = f64::from(per_minute) / 2.0;
        let slot = map.entry((ip, what)).or_insert((burst, Instant::now()));
        slot.0 = (slot.0 + slot.1.elapsed().as_secs_f64() * rate).min(burst);
        slot.1 = Instant::now();
        if slot.0 < 1.0 {
            return Err(Error::new(StatusCode::TOO_MANY_REQUESTS, "Too many messages. Please wait a moment."));
        }
        slot.0 -= 1.0;
        Ok(())
    }
}

pub fn load_live(app: &App, id: &str) -> Result<Arc<Loaded>> {
    if let Some(l) = app.hub.live.lock().unwrap().get(id) {
        return Ok(l.clone());
    }
    let (rev, bundle) = publish::live(app, id)?.ok_or_else(|| Error::new(StatusCode::NOT_FOUND, "This bot isn't available."))?;
    let loaded = Arc::new(Loaded { rev, ..from_bundle(bundle) });
    app.hub.live.lock().unwrap().insert(id.into(), loaded.clone());
    Ok(loaded)
}

pub fn load_draft(app: &App, id: &str) -> Result<Arc<Loaded>> {
    let (rev, doc) = bots::load(app, id)?;
    let cached = app.hub.drafts.lock().unwrap().get(id).cloned();
    if let Some(l) = &cached {
        if l.rev == rev {
            return Ok(l.clone());
        }
    }
    let index = Index::new(knowledge::chunks(app, id)?);
    let loaded = Arc::new(Loaded::new(serde_json::from_value(doc)?, index, rev, knowledge::embedders(app, id)?));
    app.hub.drafts.lock().unwrap().insert(id.into(), loaded.clone());
    Ok(loaded)
}

pub fn load(app: &App, id: &str, draft: bool) -> Result<Arc<Loaded>> {
    if draft {
        load_draft(app, id)
    } else {
        load_live(app, id)
    }
}

pub fn from_bundle(bundle: Bundle) -> Loaded {
    let embedders = bundle.docs.iter().map(|d| d.embedder.clone()).collect();
    Loaded::new(bundle.bot, Index::new(bundle.chunks), 0, embedders)
}

pub struct New<'a> {
    pub bot: &'a str,
    pub draft: bool,
    pub lang: &'a str,
    pub channel: &'a str,
    pub peer: &'a str,
    pub name: &'a str,
    pub vars: Map<String, Value>,
}

/// Starts a conversation, without saying anything yet.
pub fn create(app: &App, mut new: New) -> Result<Arc<Live>> {
    let loaded = load(app, new.bot, new.draft)?;
    let packs = app.packs();
    let id = random_id();
    let run = new.channel == runs::RUN;
    let engine = Engine::new(&loaded.bot, &packs, clock(&loaded.bot));
    let mut state = engine.session(&id, new.lang, rand::random());
    if packs.choose(new.lang, &loaded.bot.languages).is_none() {
        if let Some(p) = packs.find(new.lang).filter(|p| loaded.bot.translates(&p.code)) {
            state.speaks = p.code.clone();
        }
    }
    state.vars.extend(std::mem::take(&mut new.vars));
    state.vars.insert("channel".into(), channels::kind_of(app, new.channel).into());
    if loaded.resumes {
        state.vars.insert("resume_url".into(), format!("{}/go/{id}/{}", home(app), runs::token(app, "go", &id)).into());
    }
    if !new.name.is_empty() && !run {
        state.vars.entry("visitor").or_insert_with(|| new.name.into());
    }
    let contact = if new.draft || new.peer.is_empty() { String::new() } else { meet(app, &new, &mut state)? };
    app.db().get().execute(
        "INSERT INTO sessions (id, bot, draft, channel, peer, name, mode, state, started, seen, lang, contact) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'bot', ?7, ?8, ?8, ?9, ?10)",
        params![id, new.bot, new.draft, new.channel, new.peer, new.name, serde_json::to_string(&state)?, now(), spoken_lang(&state), contact],
    )?;
    if !new.draft && !run {
        let mut tally = Tally::default();
        tally.add("start", "");
        tally.add("channel", &channels::kind_of(app, new.channel));
        tally.add("lang", spoken_lang(&state));
        tally.add("hour", &stats::hour().to_string());
        stats::save(app, new.bot, &tally);
        app.metrics.add("conversations", 1);
        hooks::tell(app, "started", new.bot, json!({ "session": id, "channel": new.channel, "lang": spoken_lang(&state), "contact": contact, "name": new.name }));
    }
    let row = SessionRow {
        id,
        bot: new.bot.into(),
        draft: new.draft,
        channel: new.channel.into(),
        peer: new.peer.into(),
        name: new.name.into(),
        mode: "bot".into(),
        started: now(),
        seen: now(),
        preview: String::new(),
        lang: String::new(),
        contact,
        team: String::new(),
        staff: String::new(),
        tags: String::new(),
    };
    Ok(keep(app, row, loaded, state, Default::default()))
}

fn spoken_lang(s: &Session) -> &str {
    if s.speaks.is_empty() {
        &s.lang
    } else {
        &s.speaks
    }
}

/// Finds or adds the person behind a conversation, and gives the flow what is known about them.
fn meet(app: &App, new: &New, state: &mut Session) -> Result<String> {
    let db = app.db();
    let db = db.get();
    let known: Option<(String, String, String)> = db
        .query_row("SELECT id, name, data FROM contacts WHERE bot = ?1 AND channel = ?2 AND peer = ?3", params![new.bot, new.channel, new.peer], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    let (id, name, data) = match known {
        Some((id, name, data)) => (id, name, serde_json::from_str::<Map<String, Value>>(&data).unwrap_or_default()),
        None => {
            let id = random_id();
            db.execute(
                "INSERT INTO contacts (id, bot, channel, peer, name, lang, created, seen) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                params![id, new.bot, new.channel, new.peer, new.name, state.lang, now()],
            )?;
            (id, new.name.to_string(), Map::new())
        }
    };
    let mut contact = data;
    if !name.is_empty() {
        contact.entry("name").or_insert_with(|| name.into());
    }
    // Whatever a flow stores in `contact` is there the next time this person writes.
    state.vars.insert("contact".into(), contact.into());
    Ok(id)
}

fn remember_contact(app: &App, id: &str, state: &Session, before: &Value) {
    let data = state.vars.get("contact").cloned().unwrap_or(Value::Null);
    let db = app.db();
    let db = db.get();
    let saved = if data == *before {
        db.execute("UPDATE contacts SET seen = ?1, lang = ?2 WHERE id = ?3", params![now(), spoken_lang(state), id])
    } else {
        let name = data.get("name").map(to_text).unwrap_or_default();
        // The inbox shows who it is as soon as they have said so.
        let _ = db.execute("UPDATE sessions SET name = ?1 WHERE contact = ?2 AND name = '' AND ?1 != ''", params![clip(&name, 80), id]);
        db.execute(
            "UPDATE contacts SET seen = ?1, lang = ?2, data = ?3, name = CASE WHEN ?4 != '' THEN ?4 ELSE name END WHERE id = ?5",
            params![now(), spoken_lang(state), clip(&data.to_string(), 100_000), name, id],
        )
    };
    if let Err(e) = saved {
        tracing::warn!("saving a contact: {e}");
    }
}

fn keep(app: &App, row: SessionRow, loaded: Arc<Loaded>, state: Session, log: runs::Log) -> Arc<Live> {
    let live = Live::make(row.id.clone(), &row.bot, row.draft, &row.channel, loaded, state);
    let live = Arc::new(Live { peer: row.peer, contact: row.contact, log: Mutex::new(log), ..live });
    // Somebody else may have woken it in the meantime, and there must be only one.
    app.hub.sessions.lock().unwrap().entry(row.id).or_insert(live).clone()
}

/// Finds a conversation, waking it from the database if need be.
pub fn find(app: &App, id: &str) -> Result<Arc<Live>> {
    if let Some(l) = app.hub.sessions.lock().unwrap().get(id) {
        return Ok(l.clone());
    }
    let gone = || Error::new(StatusCode::NOT_FOUND, "This conversation is over.");
    let row: Option<(SessionRow, String)> =
        app.db().get().query_row("SELECT * FROM sessions WHERE id = ?1", [id], |r| Ok((crate::db::Db::session_row(r)?, r.get("state")?))).optional()?;
    let (row, state) = row.ok_or_else(gone)?;
    let loaded = load(app, &row.bot, row.draft).map_err(|_| gone())?;
    let state = serde_json::from_str(&state).map_err(|_| gone())?;
    let log = if row.channel == runs::RUN { runs::Log::so_far(app, id) } else { Default::default() };
    Ok(keep(app, row, loaded, state, log))
}

/// The conversation with someone on a messaging channel, or a new one.
pub fn for_peer(app: &App, channel: &str, bot: &str, peer: &str, name: &str, lang: &str) -> Result<Arc<Live>> {
    let id: Option<String> = app
        .db()
        .get()
        .query_row(
            "SELECT id FROM sessions WHERE channel = ?1 AND peer = ?2 AND bot = ?3 AND seen > ?4 ORDER BY seen DESC LIMIT 1",
            params![channel, peer, bot, now() - 12 * 3600],
            |r| r.get(0),
        )
        .optional()?;
    match id {
        Some(id) => find(app, &id),
        None => create(app, New { bot, draft: false, lang, channel, peer, name, vars: Default::default() }),
    }
}

/// The address others reach us at, as far as we know.
pub fn home(app: &App) -> String {
    let s = app.settings();
    if !s.public_url.is_empty() {
        return s.public_url.clone();
    }
    // Colleagues on the network can follow such a link as well, once the studio is shared there.
    match crate::web::addresses().first().filter(|_| s.lan) {
        Some(ip) => format!("https://{ip}:{}", s.lan_port),
        None => format!("http://127.0.0.1:{}", app.options.port),
    }
}

/// The time where the bot is: its own time zone, or this computer's.
pub fn clock(bot: &Bot) -> openbot_core::expr::Clock {
    let mut clock = api::clock();
    if let Ok(zone) = bot.hours.zone.trim().parse::<chrono_tz::Tz>() {
        use chrono::Offset;
        clock.offset_min = chrono::Utc::now().with_timezone(&zone).offset().fix().local_minus_utc() / 60;
    }
    clock
}

/// Runs one input to rest: every event goes to connected clients as it happens, and is returned.
pub async fn turn(app: &App, live: &Arc<Live>, input: Input) -> Result<Vec<Event>> {
    let mut state = live.state.lock().await;
    let began = Instant::now();
    live.seen.store(now(), Ordering::Relaxed);
    *live.quiet.lock().unwrap() = None;
    live.debug.quit.store(false, Ordering::Relaxed);
    if live.draft {
        // Authors edit while they test.
        if let Ok(fresh) = load_draft(app, &live.bot) {
            *live.loaded.write().unwrap() = fresh;
        }
    } else if matches!(input, Input::Start) || state.mode == Mode::Ended {
        if let Ok(fresh) = load_live(app, &live.bot) {
            *live.loaded.write().unwrap() = fresh;
        }
    }
    let run = live.channel == runs::RUN;
    let loaded = alone(live.loaded(), &state);
    let gear = Gear::of(app, &loaded).await;
    let secrets = &gear.secrets;
    let hold = |node: &str| live.debug.stops_at(node);
    let translated = !loaded.bot.translate.is_empty();
    let engine = || Engine { hold: live.draft.then_some(&hold), ..gear.engine(&loaded.bot) };
    // Authors and runs want to know what each step did.
    let logs = run || live.draft;
    let mut took = 0;
    let mut sleeps = false;
    if state.vars.remove("#wait").is_some() {
        app.db().get().execute("DELETE FROM timers WHERE session = ?1 AND flow = '#wake'", [&live.id])?;
    }

    let mut all = Vec::new();
    let mut spoken = String::new();
    let mut tally = Tally::default();
    let before = state.mode;
    let contact = state.vars.get("contact").cloned().unwrap_or(Value::Null);
    let spoke = matches!(input, Input::Spoken { .. });
    let mut input = input;
    if let Input::Text { text } | Input::Spoken { text } = &input {
        let shown = text.trim().to_string();
        if !shown.is_empty() {
            live.send(&Note::User { id: format!("u{}", state.seq + 1), text: &shown, image: "" });
            let mut extra = json!({});
            if translated && engine().notice(&mut state, &shown) {
                let event = Event::Lang { lang: spoken_lang(&state).into() };
                live.send(&event);
                all.push(event);
            }
            if !state.speaks.is_empty() {
                extra["lang"] = state.speaks.clone().into();
                // The flow understands its own languages; staff see both.
                match translate::one(app, &state.speaks, &state.lang, &shown).await {
                    Ok(meant) => {
                        extra["meant"] = meant.clone().into();
                        input = Input::Text { text: meant };
                    }
                    Err(e) => tracing::warn!("translating a message: {e}"),
                }
            }
            record(app, live, "user", "", &shown, extra);
            tally.add("message", if spoke { "voice" } else { "text" });
        }
    }
    if let Input::File { name, url, mime, .. } = &input {
        let image = if mime.starts_with("image/") { url.clone() } else { format!("file:{url}") };
        live.send(&Note::User { id: format!("u{}", state.seq + 1), text: name, image: &image });
        record(app, live, "user", "", name, json!({ "image": image }));
        tally.add("message", "file");
    }
    if let Input::Place { lat, lon } = &input {
        record(app, live, "user", "", &format!("📍 {lat:.5}, {lon:.5}"), json!({}));
        tally.add("message", "place");
    }
    loop {
        let chosen = matches!(input, Input::Choice { .. });
        let mut step = engine().advance(&mut state, input);
        if live.cancelled.load(Ordering::Relaxed) && state.mode != Mode::Ended {
            state.mode = Mode::Ended;
            state.failed = "it was stopped".into();
            step.effect = None;
        }
        for e in &mut step.events {
            if let Event::Work(w) = e {
                w.ms = took;
            }
        }
        if logs {
            live.log.lock().unwrap().events(secrets, &step.events);
        }
        if chosen && !state.last.is_empty() {
            let shown = if state.speaks.is_empty() { state.last.clone() } else { translate::back(app, &state, &state.last).await };
            live.send(&Note::User { id: format!("u{}", state.seq), text: &shown, image: "" });
            record(app, live, "user", "", &shown, json!({}));
            tally.add("message", "choice");
        }
        for mut event in step.events {
            let original = if state.speaks.is_empty() { None } else { translate::event(app, &state, &mut event).await };
            if live.draft || event.public() {
                live.send(&event);
            }
            match &event {
                Event::Message(m) => {
                    let mut extra = serde_json::to_value(m)?;
                    for k in ["id", "role", "text"] {
                        extra.as_object_mut().map(|o| o.remove(k));
                    }
                    if let Some(meant) = original {
                        extra["meant"] = meant.into();
                    }
                    record(app, live, &m.role, &m.id, &m.text, extra);
                    if m.id != spoken {
                        split_sentences(&speakable(&m.text)).iter().for_each(|s| live.send(&Note::Say { id: &m.id, text: s }));
                    }
                }
                Event::Step { node, from, port } => {
                    tally.add("step", node);
                    if !from.is_empty() {
                        tally.add("wire", &format!("{from}.{port}"));
                        if matches!(loaded.bot.nodes.get(from).map(|n| &n.kind), Some(Kind::Split(_))) {
                            // Remembered, so that goals can be compared by the way taken.
                            let ways = state.vars.entry("#ways").or_insert_with(|| json!([]));
                            if let Some(ways) = ways.as_array_mut() {
                                ways.retain(|w| !w.as_str().is_some_and(|w| w.starts_with(&format!("{from}."))));
                                ways.push(format!("{from}.{port}").into());
                            }
                        }
                    }
                }
                Event::Goal { name, data } => {
                    tally.add("goal", name);
                    for way in state.vars.get("#ways").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                        tally.add("won", &format!("{way}|{name}"));
                    }
                    if !live.draft {
                        hooks::tell(app, "goal", &live.bot, json!({ "session": live.id, "goal": name, "data": data }));
                    }
                }
                Event::Work(w) if w.what == "tool" => {
                    tally.add(if w.ok { "tool" } else { "toolfail" }, &w.name);
                    if !live.draft && !run {
                        let short = |v: &Value| clip(&v.to_string(), 4000);
                        record(
                            app,
                            live,
                            "work",
                            "",
                            &w.name,
                            json!({ "ok": w.ok, "agent": loaded.bot.agent_name(&w.agent), "input": short(&w.input), "result": clip(&w.result, 4000), "ms": w.ms }),
                        );
                    }
                }
                Event::Answer { status, headers, body } if run => {
                    let headers = headers.iter().map(|h| (h.name.clone(), h.value.clone())).collect();
                    runs::answer(app, &live.id, runs::Answer { status: *status, headers, body: body.clone() });
                }
                _ => {}
            }
            all.push(event);
        }
        let Some(effect) = step.effect else { break };
        if let Effect::Model { id, .. } = &effect {
            spoken.clone_from(id);
            tally.add("ai", "");
        }
        if let Effect::Wait { until, call } = &effect {
            // It may take days, so nothing stays in memory for it.
            let sql = "INSERT OR REPLACE INTO timers (session, flow, at) VALUES (?1, '#wake', ?2)";
            // One that only waits for a call still ends some day.
            app.db().get().execute(sql, params![live.id, (*until).max(now() + if *call && *until <= now() { 30 * 86_400 } else { 0 })])?;
            state.vars.insert("#wait".into(), (*call).into());
            sleeps = true;
            break;
        }
        if let Effect::Hold { node } = &effect {
            let going = held(live, &state, node).await;
            for (name, value) in live.debug.sets.lock().unwrap().drain(..) {
                state.vars.insert(name, value);
            }
            input = Input::Done { outcome: if going { Outcome::Text(String::new()) } else { Outcome::Failed("stopped".into()) } };
            continue;
        }
        if logs {
            live.log.lock().unwrap().sent(secrets, &effect);
        }
        let started = Instant::now();
        let (outcome, tries) = effects::attempt(app, live, &loaded, &state, effect).await;
        took = started.elapsed().as_millis() as u64;
        if let Outcome::Reply(r) = &outcome {
            tally.more("tokens", &format!("{}|in", r.model), r.tokens[0]);
            tally.more("tokens", &format!("{}|out", r.model), r.tokens[1]);
        }
        if logs {
            let mut log = live.log.lock().unwrap();
            log.got(secrets, &outcome, tries);
            if live.draft && !run {
                // The inspector beside a test conversation shows what went out and came in.
                if let Some(last) = log.steps.last() {
                    live.send(&Note::Data { node: &last.node, sent: &last.sent, got: &last.got, ms: took, tries });
                }
            }
        }
        input = Input::Done { outcome };
    }
    // Not understood counts once, and only when no later step had an answer after all.
    let answered = all.iter().any(|e| matches!(e, Event::Message(m) if m.answer));
    let missed = all.iter().find_map(|e| match e {
        Event::Miss { node, text, best, score } => Some((node, text, best, *score)),
        _ => None,
    });
    if let Some((node, text, best, score)) = missed.filter(|_| !answered) {
        tally.add("miss", node);
        if !live.draft {
            improve::miss(app, &live.bot, Trouble { kind: "miss", node, text, lang: &state.lang, best, score, answer: "", session: &live.id });
            hooks::tell(app, "miss", &live.bot, json!({ "session": live.id, "text": text, "closest": best }));
        }
    }
    let node = state.at.as_ref().and_then(|n| loaded.bot.nodes.get(n)).map(|n| &n.kind);
    let asks = engine().asks(&state);
    if before == Mode::Human && state.mode != Mode::Human {
        app.db().get().execute("DELETE FROM timers WHERE session = ?1 AND flow = '#late'", [&live.id])?;
    }
    if state.mode == Mode::Human && before != Mode::Human {
        let team = match node {
            Some(Kind::Handoff(h)) if state.stage.is_none() => h.team.clone(),
            Some(Kind::Approve(a)) if asks.is_some() => a.team.clone(),
            _ => String::new(),
        };
        let patience = engine().deadline(&state).filter(|_| state.stage.is_none()).unwrap_or(0);
        if asks.is_some() {
            // Colleagues may take days, and OpenBot may be started anew meanwhile.
            app.db().get().execute("INSERT OR REPLACE INTO timers (session, flow, at) VALUES (?1, '#late', ?2)", params![live.id, now() + patience as i64])?;
        } else {
            *live.waiting.lock().unwrap() = (patience > 0).then(|| (Instant::now(), patience));
        }
        app.db().get().execute("UPDATE sessions SET team = ?1 WHERE id = ?2", params![team, live.id])?;
        if let Some(a) = &asks {
            // The inbox shows what it is about.
            let title = ["title", "tool"].iter().find_map(|k| a[*k].as_str().filter(|t| !t.trim().is_empty())).unwrap_or("Something to decide");
            app.db().get().execute("UPDATE sessions SET preview = ?1 WHERE id = ?2", params![clip(title, 120), live.id])?;
            runs::ask_by_mail(app, live, a);
        }
        if !run {
            tally.add("handoff", &team);
        }
        if !live.draft {
            hooks::tell(
                app,
                "handoff",
                &live.bot,
                json!({ "session": live.id, "team": team, "channel": live.channel, "message": state.last, "vars": public_vars(&state), "asks": asks }),
            );
        }
    } else if state.mode != Mode::Human {
        live.stop_waiting();
    }
    if state.mode == Mode::Ended && before != Mode::Ended && !run {
        tally.add("end", "");
        if !live.draft {
            hooks::tell(app, "ended", &live.bot, json!({ "session": live.id, "vars": public_vars(&state) }));
        }
    }
    if !run && !live.draft {
        runs::talked(app, live, &loaded.bot, &mut state, tally.has("message"))?;
    }
    *live.quiet.lock().unwrap() = engine().patience(&state).filter(|_| !sleeps).map(|s| Duration::from_secs(s.into())).map(|long| (Instant::now() + long, long));
    if live.draft {
        live.send(&Note::Vars { vars: variables(&state), held: "" });
        live.send(&Note::Asks { asks });
    }
    live.send(&Note::Idle);
    let mode = serde_json::to_value(state.mode)?;
    // What a run found out is in its record. Once it is over, nobody needs its variables again.
    let vars = if run && state.mode == Mode::Ended { std::mem::take(&mut state.vars) } else { Default::default() };
    let saved = serde_json::to_string(&*state)?;
    if !vars.is_empty() {
        state.vars = vars;
    }
    app.db()
        .get()
        .execute("UPDATE sessions SET state = ?1, mode = ?2, seen = ?3, lang = ?4 WHERE id = ?5", params![saved, mode.as_str(), now(), spoken_lang(&state), live.id])?;
    if !live.contact.is_empty() {
        remember_contact(app, &live.contact, &state, &contact);
    }
    if run {
        runs::settle(app, live, &loaded, &state);
        if !live.draft {
            stats::save(app, &live.bot, &tally);
        }
        // The inbox lists runs while they wait for a colleague, and no longer.
        if state.mode == Mode::Human || before == Mode::Human {
            app.tell(json!({ "t": "conversation", "id": live.id, "bot": live.bot, "mode": mode, "was": before }));
        }
        return Ok(all);
    }
    if !live.draft {
        let wrote = tally.has("message");
        let replies: Vec<&str> = all.iter().filter_map(|e| if let Event::Message(m) = e { Some(m.text.as_str()) } else { None }).filter(|t| !t.is_empty()).collect();
        if wrote || !replies.is_empty() {
            let text = if wrote { state.last.as_str() } else { "" };
            hooks::tell(app, "message", &live.bot, json!({ "session": live.id, "channel": live.channel, "text": text, "reply": replies }));
        }
        stats::save(app, &live.bot, &tally);
        app.metrics.turn(began.elapsed());
        app.tell(json!({ "t": "conversation", "id": live.id, "bot": live.bot, "mode": mode, "was": before }));
    }
    Ok(all)
}

/// The visitor has gone for good. What a colleague still has to decide goes on without them.
pub async fn leave(app: &App, live: &Arc<Live>, note: &str) -> Result<()> {
    let state = live.state.lock().await;
    let (mode, waits) = (state.mode, asks(app, live, &state).await.is_some());
    drop(state);
    if mode == Mode::Ended || waits {
        return Ok(());
    }
    if mode == Mode::Human {
        // Whoever was about to answer sees why it is too late.
        record(app, live, "note", "", note, Value::Null);
    }
    turn(app, live, Input::Leave).await.map(|_| ())
}

/// What a colleague has to decide in a conversation or run, if anything.
pub async fn asks(app: &App, live: &Live, state: &Session) -> Option<Value> {
    let loaded = alone(live.loaded(), state);
    let gear = Gear::of(app, &loaded).await;
    let engine = gear.engine(&loaded.bot);
    engine.asks(state)
}

/// Passes on what a colleague has decided. Says what is wrong when it can't be taken.
pub async fn decide(app: &App, live: &Arc<Live>, way: &str, by: &str, note: &str, values: Value) -> Result<()> {
    if asks(app, live, &*live.state.lock().await).await.is_none() {
        return Err(Error::new(StatusCode::CONFLICT, "This has been decided already."));
    }
    let input = Input::Decide { way: way.into(), by: by.into(), note: note.into(), values };
    let (app, live) = (app.clone(), live.clone());
    let work = tokio::spawn(async move { turn_and_push(&app, &live, input).await });
    // What comes after the decision may take long, and whoever decided doesn't have to wait for it.
    let Ok(done) = tokio::time::timeout(Duration::from_secs(3), work).await else { return Ok(()) };
    // Nothing but a remark means that something is missing.
    match &done??[..] {
        [Event::Trace { note, .. }] => Err(Error::bad(format!("{}.", note.trim_end_matches('.')))),
        _ => Ok(()),
    }
}

/// Variables without the ones that only we use.
pub fn public_vars(s: &Session) -> Value {
    s.vars.iter().filter(|(k, _)| !k.starts_with('#')).map(|(k, v)| (k.clone(), v.clone())).collect::<Map<_, _>>().into()
}

/// Waits for the author to go on. False when they gave up on this conversation.
async fn held(live: &Live, state: &Session, node: &str) -> bool {
    live.send(&Note::Vars { vars: variables(state), held: node });
    // Nobody is left waiting for ever when the editor is closed.
    let went = tokio::time::timeout(Duration::from_secs(900), live.debug.go.notified()).await.is_ok();
    went && !live.debug.quit.load(Ordering::Relaxed)
}

fn uses_model(bot: &Bot) -> bool {
    bot.nodes.values().any(|n| match &n.kind {
        Kind::Ai(_) | Kind::Agent(_) => true,
        Kind::Route(r) => r.use_ai,
        Kind::Form(f) => f.use_ai,
        _ => false,
    })
}

pub fn record(app: &App, live: &Live, role: &str, mid: &str, text: &str, extra: Value) {
    let extra = if extra.as_object().is_none_or(Map::is_empty) { String::new() } else { extra.to_string() };
    let db = app.db();
    let db = db.get();
    let saved = db
        .execute("INSERT INTO messages (session, at, role, text, event, mid) VALUES (?1, ?2, ?3, ?4, ?5, ?6)", params![live.id, now(), role, text, extra, mid])
        .and_then(
            |_| if role == "note" || role == "work" { Ok(0) } else { db.execute("UPDATE sessions SET preview = ?1 WHERE id = ?2", params![clip(text, 120), live.id]) },
        );
    if let Err(e) = saved {
        tracing::warn!("saving a message: {e}");
    }
}

/// Runs an input and passes the replies on to whichever channel the visitor is on.
pub async fn turn_and_push(app: &App, live: &Arc<Live>, input: Input) -> Result<Vec<Event>> {
    let events = turn(app, live, input).await?;
    if let Err(e) = channels::push(app, live, &events).await {
        tracing::warn!("sending a reply: {e}");
    }
    Ok(events)
}

/// Every second: visitors nobody answered go back to the bot, silence is noticed, and planned
/// messages go out.
pub async fn watch(app: App) {
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let mut rounds = 0u64;
    loop {
        tick.tick().await;
        if app.moving.load(Ordering::Relaxed) {
            continue;
        }
        let mut due: Vec<(Arc<Live>, Input)> = Vec::new();
        {
            let map = app.hub.sessions.lock().unwrap();
            for live in map.values() {
                let overdue = live.waiting.lock().unwrap().is_some_and(|(at, max)| at.elapsed().as_secs() >= max);
                if overdue {
                    live.stop_waiting();
                    due.push((live.clone(), Input::Resume { replied: false }));
                    continue;
                }
                let mut quiet = live.quiet.lock().unwrap();
                if quiet.is_some_and(|(at, _)| at <= Instant::now()) {
                    *quiet = None;
                    due.push((live.clone(), Input::Idle));
                }
            }
        }
        for (session, flow) in due_timers(&app).unwrap_or_default() {
            if let Ok(live) = find(&app, &session) {
                if let Some(routine) = flow.strip_prefix(runs::OVER) {
                    let (app, routine) = (app.clone(), routine.to_string());
                    tokio::spawn(async move { runs::talk_rests(&app, &live, &routine).await });
                    continue;
                }
                let input = match flow.as_str() {
                    "#wake" => Input::Done { outcome: Outcome::Text(String::new()) },
                    "#late" => Input::Resume { replied: false },
                    _ => Input::Event { name: flow, data: Value::Null },
                };
                due.push((live, input));
            }
        }
        if app.hub.changed.swap(false, Ordering::Relaxed) {
            app.runs.replan();
        }
        runs::tick(&app).await;
        for (live, input) in due {
            let app = app.clone();
            tokio::spawn(async move {
                if let Err(e) = turn_and_push(&app, &live, input).await {
                    tracing::warn!("{e}");
                }
            });
        }
        hooks::send_due(&app).await;
        rounds += 1;
        if rounds.is_multiple_of(60) {
            app.hub.tidy();
        }
        if rounds.is_multiple_of(3600) {
            let keep = app.settings().keep_days;
            if let Err(e) = app.db().tidy(keep).and_then(|()| runs::tidy(&app, keep)) {
                tracing::warn!("tidying: {e}");
            }
            crate::backup::when_due(&app).await;
        }
    }
}

fn due_timers(app: &App) -> Result<Vec<(String, String)>> {
    let db = app.db();
    let db = db.get();
    let mut q = db.prepare_cached("DELETE FROM timers WHERE at <= ?1 RETURNING session, flow")?;
    let rows = q.query_map([now()], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Every language a bot can be used in: its own, then those it is translated into.
pub fn tongues<'a>(bot: &'a Bot, packs: &'a Packs) -> Vec<&'a str> {
    let mut out: Vec<&str> = bot.languages.iter().map(String::as_str).collect();
    if !bot.translate.is_empty() {
        out.extend(packs.all().map(|p| p.code.as_str()).filter(|c| bot.translates(c) && !bot.languages.iter().any(|l| l == c)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_so_many_emails_an_hour() {
        let hub = Hub::default();
        let to = |who: &str| vec![("bot".to_string(), 5), (format!("to {who}"), 2)];
        assert!(hub.allow_mail(&to("a")).is_ok() && hub.allow_mail(&to("a")).is_ok());
        assert!(hub.allow_mail(&to("a")).is_err(), "one address has had its share");
        assert!(hub.allow_mail(&to("b")).is_ok() && hub.allow_mail(&to("b")).is_ok());
        assert!(hub.allow_mail(&to("c")).is_ok());
        assert!(hub.allow_mail(&to("d")).is_err(), "and now the bot as a whole");
    }

    #[test]
    fn what_rests_leaves_the_memory() {
        let hub = Hub::default();
        let loaded = Arc::new(Loaded::new(openbot_core::engine::blank("b", "B", "en"), Index::default(), 1, vec![]));
        let add = |id: &str, idle: i64, mode: Mode| {
            let live = Arc::new(Live::make(id.into(), "b", false, "page", loaded.clone(), Session { mode, ..Default::default() }));
            live.seen.store(now() - idle, Ordering::Relaxed);
            hub.sessions.lock().unwrap().insert(id.into(), live.clone());
            live
        };
        add("talking", 100, Mode::Bot);
        add("just over", 10, Mode::Ended);
        add("over", 100, Mode::Ended);
        add("asleep", 2000, Mode::Bot);
        let watched = add("watched", 2000, Mode::Bot).listen();
        let held = add("held", 2000, Mode::Ended);
        *add("silent", 2000, Mode::Bot).quiet.lock().unwrap() = Some((Instant::now(), Duration::ZERO));
        *add("waits for a person", 2000, Mode::Human).waiting.lock().unwrap() = Some((Instant::now(), 9000));
        hub.tidy();
        let mut left: Vec<String> = hub.sessions.lock().unwrap().keys().cloned().collect();
        left.sort();
        assert_eq!(left, ["held", "just over", "silent", "talking", "waits for a person", "watched"]);
        drop((watched, held));
        hub.tidy();
        assert_eq!(hub.count().0, 4);
    }
}
