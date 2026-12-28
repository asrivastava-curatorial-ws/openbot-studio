//! Flows and agents at work without a visitor: started by the clock, by another program, by a web form, an
//! email, a new row, a feed or a file. Every run keeps what each step was given and what came of it.

use crate::app::App;
use crate::auth::{identify, ClientIp, Editor, Operator, Role};
use crate::db::now;
use crate::error::{Error, Result};
use crate::runtime::{self, find, turn, Live, Loaded, New};
use crate::{api, files, mail, mailbox, signin, tables};
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::TimeZone;
use openbot_core::engine::{clip, Deed, Job, Outcome};
use openbot_core::expr::{list, to_text};
use openbot_core::model::{Bot, Routine};
use openbot_core::{Effect, Event, Input, Mode, Session};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{oneshot, Semaphore};

/// The channel that runs go through.
pub const RUN: &str = "run";
/// In a session's variables: only this agent, and what it has to do.
pub const ALONE: &str = "#alone";
/// How often work may start other work.
const MAX_DEEP: u64 = 5;
/// Steps that a run's log holds.
const MAX_STEPS: usize = 500;
/// Runs that wait for their turn, for each thing that starts them.
const MAX_WAITING: usize = 1000;
/// How long a caller waits for a result.
pub const PATIENCE: Duration = Duration::from_secs(300);

pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Value,
}

/// When something is due.
#[derive(Clone, Debug)]
struct Due {
    bot: String,
    routine: String,
    at: i64,
}

#[derive(Default)]
pub struct Runs {
    plan: Mutex<Option<Vec<Due>>>,
    turns: Mutex<HashMap<String, (Arc<Semaphore>, u32)>>,
    waiting: Mutex<HashMap<String, usize>>,
    answers: Mutex<HashMap<String, Caller>>,
    /// Feeds, folders and mailboxes that are being looked at right now.
    looking: Mutex<std::collections::HashSet<String>>,
}

/// Who waits for what comes of a run.
struct Caller {
    tx: oneshot::Sender<Answer>,
    /// Wants the end of it, not what a step answers on the way.
    patient: bool,
    said: Value,
}

impl Runs {
    /// Something about bots or settings has changed, so the plan is made anew.
    pub fn replan(&self) {
        *self.plan.lock().unwrap() = None;
    }
}

// ---- What happened ---------------------------------------------------------------------------------

/// One step of a run.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Passed {
    pub node: String,
    /// In milliseconds since 1970.
    pub at: i64,
    pub ms: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub from: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub port: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// Variables it changed.
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub sets: Map<String, Value>,
    /// What it asked the outside for, and what it got.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub sent: Value,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub got: Value,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub work: Vec<Deed>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub said: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(skip_serializing_if = "once")]
    pub tries: u32,
}

fn once(n: &u32) -> bool {
    *n < 2
}

/// Writes down what a run does.
#[derive(Default)]
pub struct Log {
    pub steps: Vec<Passed>,
    pub tokens: [u64; 2],
    began: Option<Instant>,
}

fn millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Large values are cut, and passwords never written down.
fn short(app_secrets: &Value, v: &Value) -> Value {
    fn cut(v: &Value, deep: usize) -> Value {
        match v {
            Value::String(s) if s.len() > 4000 => clip(s, 4000).into(),
            Value::Array(a) if a.len() > 50 => {
                let mut few: Vec<Value> = a.iter().take(50).map(|v| cut(v, deep + 1)).collect();
                few.push(format!("… and {} more", a.len() - 50).into());
                few.into()
            }
            Value::Array(a) if deep < 8 => a.iter().map(|v| cut(v, deep + 1)).collect(),
            Value::Object(m) if deep < 8 => m.iter().filter(|(k, _)| !k.starts_with('#')).map(|(k, v)| (k.clone(), cut(v, deep + 1))).collect::<Map<_, _>>().into(),
            v if deep >= 8 => clip(&v.to_string(), 200).into(),
            v => v.clone(),
        }
    }
    let v = cut(v, 0);
    let mut text = v.to_string();
    let mut changed = false;
    for secret in app_secrets.as_object().into_iter().flatten().filter_map(|(_, s)| s.as_str()).filter(|s| s.len() > 3) {
        let inside = json!(secret).to_string();
        let inside = inside.trim_matches('"');
        if text.contains(inside) {
            text = text.replace(inside, "•••");
            changed = true;
        }
    }
    if text.len() > 60_000 {
        return clip(&text, 20_000).into();
    }
    if changed {
        serde_json::from_str(&text).unwrap_or(Value::Null)
    } else {
        v
    }
}

impl Log {
    /// What a run did before it came to rest.
    pub fn so_far(app: &App, id: &str) -> Self {
        let sql = "SELECT steps, tokens_in, tokens_out FROM runs WHERE id = ?1";
        let found = app.db().get().query_row(sql, [id], |r| Ok((r.get::<_, String>(0)?, [r.get::<_, i64>(1)?, r.get(2)?])));
        let (steps, tokens) = found.unwrap_or_default();
        Self { steps: serde_json::from_str(&steps).unwrap_or_default(), tokens: tokens.map(|n| n.max(0) as u64), began: None }
    }

    fn last(&mut self) -> &mut Passed {
        if self.steps.is_empty() {
            self.steps.push(Passed { at: millis(), ..Default::default() });
        }
        self.steps.last_mut().expect("there is one")
    }

    pub fn events(&mut self, secrets: &Value, events: &[Event]) {
        for e in events {
            match e {
                Event::Step { node, from, port } => {
                    if let (Some(began), Some(last)) = (self.began.take(), self.steps.last_mut()) {
                        last.ms = began.elapsed().as_millis() as u64;
                    }
                    if self.steps.len() < MAX_STEPS {
                        self.steps.push(Passed { node: node.clone(), at: millis(), from: from.clone(), port: port.clone(), ..Default::default() });
                    }
                    self.began = Some(Instant::now());
                }
                Event::Trace { note, .. } => {
                    let last = self.last();
                    if last.notes.len() < 40 {
                        last.notes.push(clip(note, 500));
                    }
                }
                Event::Set { var, value } => {
                    let value = short(secrets, value);
                    self.last().sets.insert(var.clone(), value);
                }
                Event::Work(w) => {
                    let last = self.last();
                    if last.work.len() < 200 {
                        last.work.push(Deed { result: clip(&w.result, 4000), input: short(secrets, &w.input), detail: short(secrets, &w.detail), ..(**w).clone() });
                    }
                }
                Event::Message(m) => {
                    let last = self.last();
                    let more = if m.text.is_empty() { &m.image } else { &m.text };
                    last.said = clip(format!("{}\n{more}", last.said).trim(), 8000);
                }
                Event::Failed { why, .. } => self.last().error.clone_from(why),
                _ => {}
            }
        }
    }

    pub fn sent(&mut self, secrets: &Value, effect: &Effect) {
        let v = match effect {
            // The whole conversation with a model is long and is mostly the same from round to round.
            Effect::Model { model, messages, tools, .. } => json!({
                "model": model, "tools": tools.iter().map(|t| &t.name).collect::<Vec<_>>(),
                "messages": messages.iter().map(|t| json!({ "role": t.role, "text": clip(&t.text, 3000) })).collect::<Vec<_>>(),
            }),
            Effect::Flows { jobs, at_once } => json!({ "flows": jobs.len(), "atOnce": at_once }),
            Effect::Code { input, .. } => json!({ "input": input["input"] }),
            Effect::Pause { .. } | Effect::Hold { .. } => return,
            e => {
                let mut v = json!(e);
                v.as_object_mut().map(|o| o.remove("t"));
                v
            }
        };
        self.last().sent = short(secrets, &v);
    }

    pub fn got(&mut self, secrets: &Value, outcome: &Outcome, tries: u32) {
        let v = match outcome {
            Outcome::Text(t) if t.is_empty() => Value::Null,
            Outcome::Failed(e) => json!({ "failed": e }),
            Outcome::Many(all) => json!({ "answers": all.len() }),
            Outcome::Reply(r) => json!({ "text": r.text, "calls": r.calls.iter().map(|c| &c.name).collect::<Vec<_>>(), "tokens": r.tokens, "model": r.model }),
            o => json!(o).as_object().and_then(|m| m.values().next().cloned()).unwrap_or_default(),
        };
        if let Outcome::Reply(r) = outcome {
            self.count(r.tokens);
        }
        let v = short(secrets, &v);
        let last = self.last();
        last.got = v;
        last.tries = tries;
    }

    /// What a code step printed.
    pub fn printed(&mut self, lines: &[String]) {
        let last = self.last();
        last.notes.extend(lines.iter().take(50).map(|l| format!("› {}", clip(l, 500))));
    }

    pub fn count(&mut self, tokens: [u64; 2]) {
        for (sum, n) in self.tokens.iter_mut().zip(tokens) {
            *sum += n;
        }
    }

    fn close(&mut self) {
        if let (Some(began), Some(last)) = (self.began.take(), self.steps.last_mut()) {
            last.ms = last.ms.max(began.elapsed().as_millis() as u64);
        }
    }
}

// ---- Starting --------------------------------------------------------------------------------------

/// What has to be run, and why.
#[derive(Clone, Default)]
pub struct Order {
    pub bot: String,
    pub draft: bool,
    pub routine: String,
    pub flow: String,
    pub agent: String,
    pub task: String,
    /// time, call, form, mail, row, feed, folder, ended, failed, api or test
    pub by: String,
    pub event: Value,
    pub values: Map<String, Value>,
    pub deep: u64,
    /// Who gets the result by email.
    pub mail: String,
    /// The language of whoever is waiting for the result. Empty is the bot's own.
    pub lang: String,
}

impl Order {
    /// What a routine wants done when something has happened.
    pub fn of(bot: &str, id: &str, r: &Routine, event: Value) -> Self {
        Self {
            bot: bot.into(),
            routine: id.into(),
            flow: r.flow.clone(),
            agent: r.agent.clone(),
            task: r.task.clone(),
            by: r.when.clone(),
            event,
            mail: r.mail.clone(),
            ..Default::default()
        }
    }
}

pub struct Started {
    pub id: String,
    pub live: Arc<Live>,
    pub answer: oneshot::Receiver<Answer>,
}

fn key(bot: &str, routine: &str) -> String {
    format!("{bot}/{routine}")
}

/// What a flow gets to know at its start.
///
/// The automation's author says what the flow is told; otherwise what happened has parts of the same names.
pub fn told(app: &App, engine: &openbot_core::Engine, r: Option<&Routine>, flow: &str, event: &Value, values: &Map<String, Value>) -> Result<Map<String, Value>> {
    let mut given = event.as_object().cloned().unwrap_or_default();
    for part in ["query", "body"] {
        // `?name=x` is as good as `{"name": "x"}`.
        given.extend(event[part].as_object().cloned().into_iter().flatten());
    }
    given.extend(values.clone());
    if let Some(r) = r {
        let vars = Map::from_iter([("event".to_string(), event.clone())]);
        let secrets = json!(signin::keys(app));
        let scope = openbot_core::expr::Scope { vars: &vars, extra: vec![("secret", secrets)], clock: engine.clock };
        for v in r.values.iter().filter(|v| !v.var.trim().is_empty()) {
            given.insert(v.var.trim().into(), openbot_core::template::value(&v.value, &scope).map_err(|e| Error::bad(format!("{}: {e}", v.var)))?);
        }
    }
    engine.inputs(flow, &given.into()).map_err(Error::bad)
}

/// Puts a run into the queue. It begins at once when nothing is in its way.
pub fn start(app: &App, order: Order) -> Result<Started> {
    let loaded = runtime::load(app, &order.bot, order.draft)?;
    let r = loaded.bot.routines.get(&order.routine).cloned();
    let agent = !order.agent.is_empty();
    let flow = if agent { openbot_core::model::MAIN.to_string() } else { order.flow.clone() };
    if agent && !loaded.bot.agents.contains_key(&order.agent) || !agent && loaded.bot.start_of(&flow).is_none() {
        return Err(Error::missing(if agent { "That agent" } else { "That flow" }));
    }
    if order.deep > MAX_DEEP {
        return Err(Error::bad("Too many runs start each other."));
    }
    let packs = app.packs();
    let engine = openbot_core::Engine::new(&loaded.bot, &packs, runtime::clock(&loaded.bot));
    let mut inputs = if agent { Map::new() } else { told(app, &engine, r.as_ref(), &flow, &order.event, &order.values)? };
    // What a caller sets beyond that is there as well.
    order.values.iter().filter(|(k, _)| !k.starts_with('#')).for_each(|(k, v)| {
        inputs.entry(k.clone()).or_insert_with(|| v.clone());
    });
    let mut vars = Map::from_iter([("#deep".to_string(), order.deep.into())]);
    if agent {
        vars.insert(ALONE.into(), json!({ "agent": order.agent, "task": if order.task.trim().is_empty() { "{{event}}" } else { &order.task } }));
    }
    // What colleagues see in the inbox when it waits for them.
    let name = match &r {
        Some(r) if !r.name.trim().is_empty() => r.name.trim(),
        _ if agent => loaded.bot.agent_name(&order.agent),
        _ => loaded.bot.flow_name(&flow),
    };
    let live = runtime::create(app, New { bot: &order.bot, draft: order.draft, lang: &order.lang, channel: RUN, peer: "", name, vars })?;
    let id = live.id.clone();
    app.db().get().execute(
        "INSERT INTO runs (id, bot, draft, routine, flow, agent, started_by, state, started, input, mail) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'waiting', ?8, ?9, ?10)",
        params![
            id,
            order.bot,
            order.draft,
            order.routine,
            order.flow,
            order.agent,
            order.by,
            now(),
            kept(&json!({ "event": order.event, "values": order.values }), 1 << 20),
            order.mail
        ],
    )?;
    let (tx, answer) = oneshot::channel();
    app.runs.answers.lock().unwrap().insert(id.clone(), Caller { tx, patient: order.by == "api", said: Value::Null });
    let queue = key(&order.bot, if order.routine.is_empty() { &flow } else { &order.routine });
    let at_once = r.map_or(8, |r| r.at_once.clamp(1, 100));
    let slots = {
        let mut turns = app.runs.turns.lock().unwrap();
        let slot = turns.entry(queue.clone()).or_insert_with(|| (Arc::new(Semaphore::new(at_once as usize)), at_once));
        if slot.1 != at_once {
            *slot = (Arc::new(Semaphore::new(at_once as usize)), at_once);
        }
        slot.0.clone()
    };
    {
        let mut waiting = app.runs.waiting.lock().unwrap();
        let n = waiting.entry(queue.clone()).or_default();
        if *n >= MAX_WAITING {
            drop(waiting);
            finish(app, &live.id, "failed", "too many runs are waiting for their turn", Value::Null);
            return Err(Error::new(StatusCode::TOO_MANY_REQUESTS, "Too many runs are waiting for their turn."));
        }
        *n += 1;
    }
    let (app2, live2) = (app.clone(), live.clone());
    tokio::spawn(async move {
        let _turn = slots.acquire_owned().await;
        if let Some(n) = app2.runs.waiting.lock().unwrap().get_mut(&queue) {
            *n = n.saturating_sub(1);
        }
        if live2.cancelled.load(Ordering::Relaxed) {
            return finish(&app2, &live2.id, "stopped", "stopped before it began", Value::Null);
        }
        let _ = app2.db().get().execute("UPDATE runs SET state = 'running', started = ?1 WHERE id = ?2", params![now(), live2.id]);
        tell(&app2, &live2);
        let done = turn(&app2, &live2, Input::Run { flow, data: order.event, values: inputs }).await;
        if let Err(e) = done {
            finish(&app2, &live2.id, "failed", &e.text, Value::Null);
        }
        // Whoever wants to look at it reads what was saved.
        if live2.state.lock().await.mode == Mode::Ended {
            app2.hub.forget_session(&live2.id);
        }
    });
    Ok(Started { id, live, answer })
}

fn tell(app: &App, live: &Live) {
    app.tell(json!({ "t": "run", "id": live.id, "bot": live.bot, "draft": live.draft }));
}

/// A step answers the program that started a run.
pub fn answer(app: &App, id: &str, a: Answer) {
    let mut all = app.runs.answers.lock().unwrap();
    if let Some(c) = all.get_mut(id).filter(|c| c.patient) {
        c.said = a.body;
    } else if let Some(c) = all.remove(id) {
        let _ = c.tx.send(a);
    }
}

/// How something large is kept: in full, or only how much it was.
fn kept(v: &Value, most: usize) -> String {
    let text = v.to_string();
    if text.len() <= most {
        text
    } else {
        json!({ "#size": text.len() }).to_string()
    }
}

fn finish(app: &App, id: &str, state: &str, error: &str, output: Value) {
    let saved =
        app.db().get().execute("UPDATE runs SET state = ?1, error = ?2, output = ?3, ended = ?4 WHERE id = ?5", params![state, error, kept(&output, 1 << 20), now(), id]);
    if let Err(e) = saved {
        tracing::warn!("saving a run: {e}");
    }
    let Some(c) = app.runs.answers.lock().unwrap().remove(id) else { return };
    let _ = c.tx.send(if state == "done" {
        Answer { status: 200, headers: vec![], body: if output.is_null() { c.said } else { output } }
    } else {
        Answer { status: 500, headers: vec![], body: json!({ "error": error, "run": id }) }
    });
}

/// After every turn of a run: saves where it stands, and deals with its end.
pub fn settle(app: &App, live: &Live, loaded: &Loaded, state: &Session) {
    let packs = app.packs();
    let engine = openbot_core::Engine::new(&loaded.bot, &packs, runtime::clock(&loaded.bot));
    let ended = state.mode == Mode::Ended;
    let now_is = match state.mode {
        Mode::Ended if live.cancelled.load(Ordering::Relaxed) => "stopped",
        Mode::Ended if !state.failed.is_empty() => "failed",
        Mode::Ended => "done",
        Mode::Human => "deciding",
        Mode::Bot => "waiting",
    };
    let output = if ended && state.failed.is_empty() { engine.output(state) } else { Value::Null };
    let (steps, tokens, ms) = {
        let mut log = live.log.lock().unwrap();
        log.close();
        // A long log of one run shouldn't fill the disk.
        let mut steps = serde_json::to_string(&log.steps).unwrap_or_default();
        if steps.len() > 4 << 20 {
            log.steps.iter_mut().for_each(|s| (s.sent, s.got) = (Value::Null, Value::Null));
            steps = serde_json::to_string(&log.steps).unwrap_or_default();
        }
        (steps, log.tokens, log.steps.iter().map(|s| s.ms).sum::<u64>())
    };
    // A run is only over once its result is there, for whoever keeps asking. `finish` saves both at once.
    let so_far = if ended { "running" } else { now_is };
    // A run is only over once its result is there, for whoever keeps asking. `finish` saves both at once.
    let so_far = if ended { "running" } else { now_is };
    let saved = app.db().get().execute(
        "UPDATE runs SET state = ?1, steps = ?2, tokens_in = ?3, tokens_out = ?4, ms = ?5 WHERE id = ?6",
        params![so_far, steps, tokens[0] as i64, tokens[1] as i64, ms as i64, live.id],
    );
    if let Err(e) = saved {
        tracing::warn!("saving a run: {e}");
    }
    if ended {
        finish(app, &live.id, now_is, &state.failed, output.clone());
        after(app, live, state, now_is, &output);
    } else {
        // Whoever called isn't kept waiting for a person, or for days.
        let wakes: Option<i64> =
            app.db().get().query_row("SELECT at FROM timers WHERE session = ?1 AND flow = '#wake'", [&live.id], |r| r.get(0)).optional().unwrap_or_default();
        if state.mode == Mode::Human || wakes.is_none_or(|at| at > now() + PATIENCE.as_secs() as i64) {
            app.runs.answers.lock().unwrap().remove(&live.id);
        }
    }
    tell(app, live);
}

/// Emails the result to whoever wants it, and starts what waits for failures.
fn after(app: &App, live: &Live, state: &Session, how: &str, output: &Value) {
    let row: Option<(String, String, String, String)> = app
        .db()
        .get()
        .query_row("SELECT routine, flow, agent, mail FROM runs WHERE id = ?1", [&live.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .optional()
        .unwrap_or_default();
    let Some((routine, flow, agent, to)) = row else { return };
    let loaded = live.loaded();
    let bot = &loaded.bot;
    let named = bot.routines.get(&routine).map(|r| r.name.trim()).filter(|n| !n.is_empty());
    let name = named.unwrap_or(if agent.is_empty() { bot.flow_name(&flow) } else { bot.agent_name(&agent) }).to_string();
    if !live.draft {
        let mut tally = crate::stats::Tally::default();
        tally.add("run", how);
        crate::stats::save(app, &live.bot, &tally);
        crate::hooks::tell(app, "run", &live.bot, json!({ "run": live.id, "name": name, "state": how, "error": state.failed, "output": output }));
    }
    if how == "failed" && !live.draft {
        let event = json!({ "run": live.id, "name": name, "routine": routine, "flow": flow, "agent": agent, "error": state.failed, "step": state.at, "bot": live.bot });
        let deep = state.vars.get("#deep").and_then(Value::as_u64).unwrap_or(0) + 1;
        for (id, r) in bot.routines.iter().filter(|(id, r)| r.on && r.when == "failed" && **id != routine) {
            if let Err(e) = start(app, Order { deep, ..Order::of(&live.bot, id, r, event.clone()) }) {
                tracing::warn!("after a failed run: {e}");
            }
        }
    }
    if !to.trim().is_empty() && !live.draft {
        let (app, bot) = (app.clone(), bot.name.clone());
        let text = if how == "done" { shown(output) } else { format!("It didn't work: {}", state.failed) };
        let subject = format!("{bot}: {name}{}", if how == "done" { "" } else { " (failed)" });
        tokio::spawn(async move {
            if let Err(e) = mail::send(&app, mail::Mail { to: &to, reply_to: "", subject: &subject, text: &text, rich: true, files: vec![] }).await {
                tracing::warn!("mailing a result: {e}");
            }
        });
    }
}

/// Writes to colleagues that something waits for their decision, with an address where they can decide.
pub fn ask_by_mail(app: &App, live: &Live, asks: &Value) {
    let to = to_text(&asks["mail"]);
    if to.trim().is_empty() || live.draft {
        return;
    }
    let (app, id, title, text) = (app.clone(), live.id.clone(), to_text(&asks["title"]), to_text(&asks["text"]));
    tokio::spawn(async move {
        let address = format!("{}/decide/{id}/{}", runtime::home(&app), token(&app, "decide", &id));
        let text = format!("{text}\n\n[Decide here]({address})\n\nWhoever has this address can decide, so don't pass it on.");
        let subject = if title.trim().is_empty() { "Something to decide".to_string() } else { title };
        if let Err(e) = mail::send(&app, mail::Mail { to: &to, reply_to: "", subject: &subject, text: &text, rich: true, files: vec![] }).await {
            tracing::warn!("asking for a decision: {e}");
        }
    });
}

/// A result as people read it.
pub fn shown(v: &Value) -> String {
    match v {
        Value::Null => "Done.".into(),
        Value::Array(rows) if rows.iter().all(Value::is_object) && !rows.is_empty() => {
            let lines = openbot_core::convert::lines(v);
            let row = |l: &Vec<String>| format!("| {} |", l.iter().map(|c| c.replace('|', "/").replace('\n', " ")).collect::<Vec<_>>().join(" | "));
            let mut out: Vec<String> = lines.iter().take(200).map(row).collect();
            out.insert(1, format!("|{}", "---|".repeat(lines[0].len())));
            out.join("\n")
        }
        Value::Object(m) => m.iter().map(|(k, v)| format!("- **{k}**: {}", to_text(v))).collect::<Vec<_>>().join("\n"),
        v => to_text(v),
    }
}

/// Runs several flows beside each other for one step, without keeping them as runs of their own.
pub async fn many(app: &App, parent: &Live, loaded: &Loaded, jobs: Vec<Job>, at_once: u32) -> Value {
    use futures_util::StreamExt;
    let tokens = Mutex::new([0u64; 2]);
    let work = jobs.into_iter().map(|job| {
        let tokens = &tokens;
        async move {
            let gear = runtime::Gear::of(app, loaded).await;
            let mut state = gear.engine(&loaded.bot).session(&parent.id, "", rand::random());
            state.vars = job.vars;
            state.vars.insert("channel".into(), RUN.into());
            let mut input = Input::Run { flow: job.flow, data: Value::Null, values: Map::new() };
            loop {
                if parent.cancelled.load(Ordering::Relaxed) {
                    return json!({ "ok": false, "error": "stopped" });
                }
                let step = gear.engine(&loaded.bot).advance(&mut state, input);
                let outcome = match step.effect {
                    None => break,
                    Some(Effect::Wait { .. }) => Outcome::Failed("a flow can't wait that long while others run beside it".into()),
                    // The plan would belong to the conversation or run they are all part of, and not know which of them made it.
                    Some(Effect::Later { at: Some(_), .. }) => {
                        return json!({ "ok": false, "error": "nothing can be planned for later while several flows run beside each other" });
                    }
                    Some(e) => Box::pin(crate::effects::attempt(app, parent, loaded, &state, e)).await.0,
                };
                if let Outcome::Reply(r) = &outcome {
                    let mut sum = tokens.lock().unwrap();
                    (sum[0], sum[1]) = (sum[0] + r.tokens[0], sum[1] + r.tokens[1]);
                }
                input = Input::Done { outcome };
            }
            if state.mode == Mode::Human {
                return json!({ "ok": false, "error": "a colleague can't be asked while several flows run beside each other" });
            }
            if state.failed.is_empty() {
                json!({ "ok": true, "value": gear.engine(&loaded.bot).output(&state) })
            } else {
                json!({ "ok": false, "error": state.failed })
            }
        }
    });
    let done: Vec<Value> = futures_util::stream::iter(work).buffered(at_once.clamp(1, 32) as usize).collect().await;
    let used = *tokens.lock().unwrap();
    parent.log.lock().unwrap().count(used);
    done.into()
}

// ---- The clock -------------------------------------------------------------------------------------

/// Local seconds at a bot's place, and back.
fn local_now(bot: &openbot_core::Bot) -> i64 {
    let c = runtime::clock(bot);
    c.unix + i64::from(c.offset_min) * 60
}

fn to_unix(bot: &openbot_core::Bot, local: i64) -> i64 {
    let Some(naive) = chrono::DateTime::from_timestamp(local, 0).map(|d| d.naive_utc()) else { return local };
    fn pick<Z: TimeZone>(zone: &Z, naive: chrono::NaiveDateTime) -> i64 {
        match zone.from_local_datetime(&naive) {
            chrono::LocalResult::Single(t) | chrono::LocalResult::Ambiguous(t, _) => t.timestamp(),
            // An hour that doesn't exist, because clocks were put forward.
            chrono::LocalResult::None => {
                zone.from_local_datetime(&(naive + chrono::Duration::hours(1))).earliest().map_or(naive.and_utc().timestamp(), |t| t.timestamp())
            }
        }
    }
    match bot.hours.zone.trim().parse::<chrono_tz::Tz>() {
        Ok(zone) => pick(&zone, naive),
        Err(_) => pick(&chrono::Local, naive),
    }
}

/// When a routine is due next, in Unix seconds.
pub fn due_at(bot: &openbot_core::Bot, r: &Routine, after_local: i64) -> Option<i64> {
    r.next(after_local).ok().flatten().map(|local| to_unix(bot, local))
}

fn last_key(bot: &str, routine: &str) -> String {
    format!("routine:{bot}/{routine}")
}

/// Looks at the plan each second, and starts what is due.
pub async fn tick(app: &App) {
    let due: Vec<Due> = {
        let mut slot = app.runs.plan.lock().unwrap();
        if slot.is_none() {
            *slot = Some(plan(app));
        }
        let plan = slot.as_mut().expect("just made");
        let t = now();
        let due: Vec<Due> = plan.iter().filter(|d| d.at <= t).cloned().collect();
        plan.retain(|d| d.at > t);
        due
    };
    for d in due {
        let Ok(loaded) = runtime::load_live(app, &d.bot) else { continue };
        let Some(r) = loaded.bot.routines.get(&d.routine).filter(|r| r.on).cloned() else { continue };
        // The next time comes first, so that nothing that goes wrong here can stop the clock.
        if let Some(at) = due_at(&loaded.bot, &r, local_now(&loaded.bot)) {
            if let Some(plan) = app.runs.plan.lock().unwrap().as_mut() {
                plan.push(Due { at, ..d.clone() });
            }
        }
        if r.looks() {
            let (app, bot) = (app.clone(), d.bot.clone());
            tokio::spawn(async move { look(&app, &bot, &d.routine, &r).await });
            continue;
        }
        let _ = app.db().set_kv(&last_key(&d.bot, &d.routine), &now().to_string());
        let c = runtime::clock(&loaded.bot);
        let event = json!({ "time": openbot_core::funcs::stamp(d.at, c.offset_min), "date": &openbot_core::funcs::stamp(d.at, c.offset_min)[..10] });
        if let Err(e) = start(app, Order::of(&d.bot, &d.routine, &r, event)) {
            tracing::warn!("{} {}: {e}", d.bot, d.routine);
        }
    }
}

fn plan(app: &App) -> Vec<Due> {
    let mut out = Vec::new();
    for bot in app.live_bots() {
        let Ok(loaded) = runtime::load_live(app, &bot) else { continue };
        let here = local_now(&loaded.bot);
        for (id, r) in loaded.bot.routines.iter().filter(|(_, r)| r.on && (r.timed() || r.looks())) {
            let last = if r.late && r.when != "every" { app.db().kv(&last_key(&bot, id)).ok().flatten().and_then(|t| t.parse::<i64>().ok()) } else { None };
            // OpenBot wasn't running when this was due, and the author wants it made up for.
            let missed = last.and_then(|last| due_at(&loaded.bot, r, last + here - now())).filter(|at| *at <= now());
            if r.timed() && last.is_none() {
                let _ = app.db().set_kv(&last_key(&bot, id), &now().to_string());
            }
            if let Some(at) = missed.or_else(|| due_at(&loaded.bot, r, here)) {
                out.push(Due { bot: bot.clone(), routine: id.clone(), at });
            }
        }
    }
    out
}

/// What was seen before, so that nothing starts a flow twice. Gives what is new, and remembers it.
fn fresh(app: &App, bot: &str, routine: &str, ids: Vec<String>) -> Result<Vec<String>> {
    let db = app.db();
    let mut db = db.get();
    let tx = db.transaction()?;
    let first: bool = tx.query_row("SELECT count(*) = 0 FROM seen WHERE bot = ?1 AND routine = ?2", [bot, routine], |r| r.get(0))?;
    let mut out = Vec::new();
    for id in ids {
        let id = clip(&id, 500);
        let old = tx.query_row("SELECT 1 FROM seen WHERE bot = ?1 AND routine = ?2 AND id = ?3", params![bot, routine, id], |_| Ok(())).optional()?.is_some();
        // The time is renewed, so that what stays there for long isn't forgotten and taken for new.
        tx.execute("INSERT INTO seen VALUES (?1, ?2, ?3, ?4) ON CONFLICT DO UPDATE SET at = excluded.at", params![bot, routine, id, now()])?;
        if !old && !first {
            out.push(id);
        }
    }
    // The mark that this has been looked at, even when there was nothing.
    tx.execute("INSERT INTO seen VALUES (?1, ?2, '', ?3) ON CONFLICT DO UPDATE SET at = excluded.at", params![bot, routine, now()])?;
    tx.commit()?;
    Ok(out)
}

fn known(app: &App, bot: &str, routine: &str, id: &str) -> bool {
    app.db().get().query_row("SELECT 1 FROM seen WHERE bot = ?1 AND routine = ?2 AND id = ?3", params![bot, routine, clip(id, 500)], |_| Ok(())).is_ok()
}

/// Whether a feed, folder or mailbox has something new, and starts the flow for it.
pub async fn look(app: &App, bot: &str, id: &str, r: &Routine) {
    let name = key(bot, id);
    if !app.runs.looking.lock().unwrap().insert(name.clone()) {
        return;
    }
    let done = news(app, bot, id, r).await;
    app.runs.looking.lock().unwrap().remove(&name);
    let problem = done.as_ref().err().map(|e| e.text.clone()).unwrap_or_default();
    if !problem.is_empty() {
        tracing::warn!("{name}: {problem}");
    }
    let _ = app.db().set_kv(&format!("looked:{name}"), &json!({ "at": now(), "problem": problem }).to_string());
}

async fn news(app: &App, bot: &str, id: &str, r: &Routine) -> Result<()> {
    let begin = |event: Value| start(app, Order::of(bot, id, r, event));
    match r.when.as_str() {
        "feed" => {
            let items = feed(app, &r.source).await?;
            let new = fresh(app, bot, id, items.iter().map(|i| to_text(&i["id"])).collect())?;
            let items: Vec<Value> = items.into_iter().filter(|i| new.contains(&to_text(&i["id"])) && about(i, &r.only)).take(100).collect();
            if !items.is_empty() {
                begin(json!({ "items": items, "item": items[0], "feed": r.source }))?;
            }
        }
        "folder" => {
            let folder = files::allowed(app, &r.source)?;
            let only = r.only.clone();
            let all = tokio::task::spawn_blocking(move || files::entries(&folder, &only)).await??;
            let mark = |f: &Value| format!("{} {} {}", to_text(&f["path"]), f["size"], f["changed"]);
            // What was written just now may still be growing.
            let ready: Vec<&Value> = all.iter().filter(|f| f["changed"].as_i64().unwrap_or(0) < now() - 3).collect();
            let new = fresh(app, bot, id, ready.iter().map(|f| mark(f)).collect())?;
            for f in ready.into_iter().filter(|f| new.contains(&mark(f))).take(100) {
                begin(json!({ "file": f }))?;
            }
        }
        _ => {
            let conn = app.settings().connection(&r.source).filter(|c| c.enabled).cloned().ok_or_else(|| Error::bad("the mailbox is gone or switched off"))?;
            // What was in the mailbox before is left alone, or switching this on could start thousands of runs.
            let first = !known(app, bot, id, "");
            let (marks, letters) = mailbox::unread(app, &conn, first, |mark| known(app, bot, id, mark)).await?;
            fresh(app, bot, id, marks)?;
            let mut done = Vec::new();
            for l in letters {
                fresh(app, bot, id, vec![l.mark.clone()])?;
                if !about(&l.about, &r.only) {
                    continue;
                }
                done.push(l.uid);
                let started = begin_letter(app, bot, id, r, l)?;
                tracing::debug!("{bot} {id}: run {started} for an email");
            }
            mailbox::seen(app, &conn, &done).await?;
        }
    }
    Ok(())
}

/// Files of an email belong to its run, which has to be there first.
fn begin_letter(app: &App, bot: &str, id: &str, r: &Routine, l: mailbox::Letter) -> Result<String> {
    let mut event = l.about;
    event["files"] = json!([]);
    // The run doesn't begin before this function is left, so its files are there in time.
    let keeper = keeper(app, bot)?;
    let kept: Vec<Value> = l.files.iter().filter_map(|f| files::keep(app, &keeper, &files::safe_name(&f.name), &f.mime, &f.bytes).ok()).collect();
    event["files"] = kept.into();
    Ok(start(app, Order::of(bot, id, r, event))?.id)
}

/// A quiet conversation for files that came before their run, or from work that isn't kept as one.
pub fn keeper(app: &App, bot: &str) -> Result<String> {
    let id = crate::auth::random_id();
    app.db().get().execute(
        "INSERT INTO sessions (id, bot, draft, channel, mode, state, started, seen) VALUES (?1, ?2, 0, 'files', 'ended', '{}', ?3, ?3)",
        params![id, bot, now()],
    )?;
    Ok(id)
}

/// Whether something has one of the words that were asked for. Nothing asked for lets everything through.
fn about(v: &Value, only: &str) -> bool {
    let words: Vec<String> = only.split(',').map(|w| openbot_core::text::fold(w.trim())).filter(|w| !w.is_empty()).collect();
    let text = openbot_core::text::fold(&["from", "name", "subject", "title", "text"].map(|k| to_text(&v[k])).join(" "));
    words.is_empty() || words.iter().any(|w| text.contains(w.as_str()))
}

pub async fn feed(app: &App, url: &str) -> Result<Vec<Value>> {
    let blob = files::fetch(app, url).await?;
    let items = openbot_core::convert::feed(&crate::knowledge::decode(&blob.bytes)?);
    if items.is_empty() {
        return Err(Error::bad("There is no feed at that address, or nothing in it."));
    }
    Ok(items)
}

/// A table has changed. Whoever waits for that hears of it.
pub fn rows_changed(app: &App, bot: &str, table: &str, how: &str, rows: &[Value], deep: u64) {
    if rows.is_empty() || deep > MAX_DEEP {
        return;
    }
    let Ok(loaded) = runtime::load_live(app, bot) else { return };
    let fits = |r: &&Routine| r.on && r.when == "row" && r.table == table && (r.may.is_empty() || r.may.iter().any(|m| m == how));
    for (id, r) in loaded.bot.routines.iter().filter(|(_, r)| fits(r)) {
        for row in rows.iter().take(200) {
            if let Err(e) = start(app, Order { deep, ..Order::of(bot, id, r, json!({ "row": row, "change": how, "table": table })) }) {
                tracing::warn!("{bot} {id}: {e}");
                break;
            }
        }
    }
}

/// The name of the timer that tells an automation when a conversation has rested long enough to be over.
pub const OVER: &str = "#over ";

/// After each turn of a conversation: starts the automations that wait for its end, or sets the moment from
/// which it counts as over because nobody says anything any more.
pub fn talked(app: &App, live: &Live, bot: &Bot, state: &mut Session, said: bool) -> Result<()> {
    for (id, r) in bot.routines.iter().filter(|(_, r)| r.on && r.when == "ended") {
        let timer = format!("{OVER}{id}");
        if state.mode == Mode::Ended {
            app.db().get().execute("DELETE FROM timers WHERE session = ?1 AND flow = ?2", params![live.id, timer])?;
            talk_over(app, live, bot, state, id, r)?;
        } else if r.every > 0 {
            let at = now() + i64::from(r.every) * 60;
            if said {
                app.db().get().execute("INSERT OR REPLACE INTO timers (session, flow, at) VALUES (?1, ?2, ?3)", params![live.id, timer, at])?;
            } else {
                app.db().get().execute("UPDATE timers SET at = ?3 WHERE session = ?1 AND flow = ?2", params![live.id, timer, at])?;
            }
        }
    }
    Ok(())
}

/// Nobody has said anything in a conversation for as long as an automation waits. It can still go on later.
pub async fn talk_rests(app: &App, live: &Live, id: &str) {
    let mut state = live.state.lock().await;
    let loaded = live.loaded();
    let Some(r) = loaded.bot.routines.get(id).filter(|r| r.on && r.when == "ended" && state.mode != Mode::Ended) else { return };
    let done = talk_over(app, live, &loaded.bot, &mut state, id, r).and_then(|()| {
        app.db().get().execute("UPDATE sessions SET state = ?1 WHERE id = ?2", params![serde_json::to_string(&*state)?, live.id])?;
        Ok(())
    });
    if let Err(e) = done {
        tracing::warn!("{} {id}: {e}", live.bot);
    }
}

/// Starts an automation with what has been said since it was last started for this conversation.
fn talk_over(app: &App, live: &Live, bot: &Bot, state: &mut Session, id: &str, r: &Routine) -> Result<()> {
    let mark = format!("#told {id}");
    let since = state.vars.get(&mark).and_then(Value::as_i64).unwrap_or(0);
    let mut said: Vec<(i64, i64, String, String)> = {
        let db = app.db();
        let db = db.get();
        let sql =
            "SELECT n, at, role, text FROM messages WHERE session = ?1 AND n > ?2 AND role IN ('user', 'bot', 'operator') AND text != '' ORDER BY n DESC LIMIT 1000";
        let mut q = db.prepare_cached(sql)?;
        let rows = q.query_map(params![live.id, since], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    said.reverse();
    // Somebody who only looked in hasn't talked to anyone.
    if !said.iter().any(|m| m.2 == "user") {
        return Ok(());
    }
    let (first, last) = (said[0].1, &said[said.len() - 1]);
    let (seconds, upto) = (last.1 - first, last.0);
    let who = |role: &str| match role {
        "user" => "visitor",
        "operator" => "staff",
        _ => "bot",
    };
    let text: String = said.iter().map(|m| format!("{}: {}\n", who(&m.2), m.3)).collect();
    let messages: Vec<Value> = said.iter().map(|m| json!({ "role": who(&m.2), "text": m.3 })).collect();
    let started = openbot_core::funcs::stamp(first, runtime::clock(bot).offset_min);
    let event = json!({
        "session": live.id, "channel": crate::channels::kind_of(app, &live.channel), "lang": state.lang, "vars": runtime::public_vars(state),
        "started": started, "seconds": seconds, "messages": messages, "text": text,
    });
    state.vars.insert(mark, upto.into());
    if let Err(e) = start(app, Order::of(&live.bot, id, r, event)) {
        tracing::warn!("{} {id}: {e}", live.bot);
    }
    Ok(())
}

// ---- Addresses that others call --------------------------------------------------------------------

/// The part of an address that only those know who were given it.
pub fn token(app: &App, what: &str, id: &str) -> String {
    // Asking for a new address changes what is mixed in here, which ends the old one.
    let salt = app.db().kv(&format!("salt:{what}:{id}")).ok().flatten().unwrap_or_default();
    crate::auth::hex(&api::hmac256(app.owner_key.as_bytes(), format!("{what}:{id}{salt}").as_bytes()))[..32].to_string()
}

#[derive(Deserialize)]
pub struct Renew {
    /// `mcp`, or the id of an automation.
    what: String,
}

/// Makes a new secret address, for when the old one has got into the wrong hands.
pub async fn renew(State(app): State<App>, Editor(me): Editor, Path(bot): Path<String>, Json(body): Json<Renew>) -> Result<Json<Value>> {
    let loaded = runtime::load_draft(&app, &bot)?;
    let (what, id) = if body.what == "mcp" { ("mcp", bot.clone()) } else { ("call", key(&bot, &body.what)) };
    if what == "call" && !loaded.bot.routines.contains_key(&body.what) {
        return Err(Error::missing("That automation"));
    }
    app.db().set_kv(&format!("salt:{what}:{id}"), &crate::auth::random_id())?;
    app.db().log(&me.name, "made a new address", &format!("{bot} {}", body.what));
    Ok(Json(json!({ "token": token(&app, what, &id) })))
}

pub fn routine_of(app: &App, bot: &str, id: &str, when: &str) -> Result<(Arc<Loaded>, Routine)> {
    let gone = || Error::new(StatusCode::NOT_FOUND, "There is nothing here, or it is switched off.");
    let loaded = runtime::load_live(app, bot).map_err(|_| gone())?;
    let r = loaded.bot.routines.get(id).filter(|r| r.on && r.when == when).cloned().ok_or_else(gone)?;
    Ok((loaded, r))
}

#[derive(Deserialize)]
pub struct Called {
    bot: String,
    routine: String,
    #[serde(default)]
    token: String,
}

/// Another program calls a routine's address.
pub async fn called(
    State(app): State<App>,
    ClientIp(ip): ClientIp,
    method: Method,
    headers: HeaderMap,
    Path(at): Path<Called>,
    Query(query): Query<HashMap<String, String>>,
    body: Bytes,
) -> Result<Response> {
    app.hub.allow(&app, ip, "call", 600)?;
    let (_, r) = routine_of(&app, &at.bot, &at.routine, "call")?;
    let known = r.open && crate::auth::same(&at.token, &token(&app, "call", &key(&at.bot, &at.routine)));
    // Cookies don't count here: any page that is open on this computer could send them along.
    let by_key =
        || headers.contains_key(header::AUTHORIZATION) && identify(&app, &headers).is_some_and(|u| u.may(&Method::POST, &format!("/api/v1/bots/{}/run", at.bot)));
    if !known && !by_key() {
        return Err(Error::new(StatusCode::UNAUTHORIZED, "Send an API key as \"Authorization: Bearer …\", or use the address with its secret part."));
    }
    let kind = headers.get(header::CONTENT_TYPE).and_then(|h| h.to_str().ok()).unwrap_or("").to_string();
    let raw = String::from_utf8_lossy(&body).into_owned();
    let read = if kind.contains("x-www-form-urlencoded") {
        Value::Object(url::form_urlencoded::parse(&body).map(|(k, v)| (k.into_owned(), v.into_owned().into())).collect())
    } else {
        serde_json::from_slice(&body).unwrap_or_else(|_| raw.clone().into())
    };
    let secret = [header::AUTHORIZATION, header::COOKIE];
    let heads: Map<String, Value> =
        headers.iter().filter(|(k, _)| !secret.contains(k)).map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned().into())).collect();
    let event = json!({ "method": method.as_str(), "query": query, "headers": heads, "body": read, "raw": raw });
    let started = start(&app, Order::of(&at.bot, &at.routine, &r, event))?;
    if !r.reply {
        return Ok((StatusCode::ACCEPTED, Json(json!({ "run": started.id }))).into_response());
    }
    match tokio::time::timeout(PATIENCE, started.answer).await {
        Ok(Ok(a)) => Ok(respond(a)),
        // It goes on by itself, for instance when a colleague has decided.
        _ => Ok((StatusCode::ACCEPTED, Json(json!({ "run": started.id, "state": how_far(&app, &started.id) }))).into_response()),
    }
}

/// What a run is doing: waiting, running, deciding, done, failed or stopped.
pub fn how_far(app: &App, id: &str) -> String {
    app.db().get().query_row("SELECT state FROM runs WHERE id = ?1", [id], |r| r.get(0)).unwrap_or_else(|_| "running".into())
}

pub fn respond(a: Answer) -> Response {
    let status = StatusCode::from_u16(a.status).unwrap_or(StatusCode::OK);
    let mut res = match a.body {
        Value::String(text) => (status, text).into_response(),
        Value::Null => status.into_response(),
        v => (status, Json(v)).into_response(),
    };
    for (k, v) in a.headers {
        if let (Ok(k), Ok(v)) = (HeaderName::try_from(k), HeaderValue::try_from(v)) {
            // Pages from here never count as our own.
            if k != header::SET_COOKIE {
                res.headers_mut().insert(k, v);
            }
        }
    }
    res.headers_mut().insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox allow-scripts allow-forms allow-popups"));
    res
}

/// Another program says that a waiting run may go on.
pub async fn go_on(
    State(app): State<App>,
    ClientIp(ip): ClientIp,
    Path((id, token_)): Path<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
    body: Bytes,
) -> Result<Response> {
    app.hub.allow(&app, ip, "call", 600)?;
    if !crate::auth::same(&token_, &token(&app, "go", &id)) {
        return Err(Error::new(StatusCode::NOT_FOUND, "There is nothing here."));
    }
    let live = find(&app, &id)?;
    let waits = live.state.lock().await.vars.get("#wait") == Some(&Value::Bool(true));
    if !waits {
        return Err(Error::new(StatusCode::CONFLICT, "This has gone on already."));
    }
    // As for a flow that is called: `event.body` and `event.query`.
    let sent: Value = if body.is_empty() { Value::Null } else { serde_json::from_slice(&body).unwrap_or_else(|_| String::from_utf8_lossy(&body).into_owned().into()) };
    let data = json!({ "body": sent, "query": query });
    app.db().get().execute("DELETE FROM timers WHERE session = ?1 AND flow = '#wake'", [&id])?;
    tokio::spawn(async move {
        if let Err(e) = runtime::turn_and_push(&app, &live, Input::Done { outcome: Outcome::Value(data) }).await {
            tracing::warn!("going on: {e}");
        }
    });
    Ok(Json(json!({ "ok": true })).into_response())
}

// ---- For programs with an API key --------------------------------------------------------------------

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct RunFlow {
    inputs: Map<String, Value>,
    event: Value,
    /// Off: answer at once with the run's id.
    wait: Option<bool>,
    draft: bool,
    /// For agents: what to do.
    task: String,
}

fn may(app: &App, headers: &HeaderMap, bot: &str, path: &str, draft: bool) -> Result<()> {
    let user = identify(app, headers).ok_or_else(|| Error::new(StatusCode::UNAUTHORIZED, "Send an API key as \"Authorization: Bearer …\"."))?;
    if !user.may(&Method::POST, path) || (draft && user.role < Role::Editor) || !crate::auth::same_origin(headers) {
        return Err(Error::denied());
    }
    crate::bots::must_exist(app, bot)
}

async fn finished(app: &App, s: Started, wait: bool) -> Result<Json<Value>> {
    let told = if wait { tokio::time::timeout(PATIENCE, s.answer).await.ok().and_then(std::result::Result::ok) } else { None };
    let mut r = row(app, &s.id, false)?.unwrap_or_else(|| json!({ "run": s.id }));
    if let Some(a) = told.filter(|a| a.status == 200) {
        // In full, also when it is too much to keep.
        r["output"] = a.body;
        r.as_object_mut().and_then(|r| r.remove("outputSize"));
    }
    Ok(Json(r))
}

pub async fn api_flow(State(app): State<App>, headers: HeaderMap, Path((bot, flow)): Path<(String, String)>, body: Option<Json<RunFlow>>) -> Result<Json<Value>> {
    let b = body.map(|b| b.0).unwrap_or_default();
    may(&app, &headers, &bot, &format!("/api/v1/bots/{bot}/flows/{flow}/run"), b.draft)?;
    let s = start(&app, Order { bot, draft: b.draft, flow, by: "api".into(), event: b.event, values: b.inputs, ..Default::default() })?;
    finished(&app, s, b.wait.unwrap_or(true)).await
}

pub async fn api_agent(State(app): State<App>, headers: HeaderMap, Path((bot, agent)): Path<(String, String)>, body: Option<Json<RunFlow>>) -> Result<Json<Value>> {
    let b = body.map(|b| b.0).unwrap_or_default();
    may(&app, &headers, &bot, &format!("/api/v1/bots/{bot}/agents/{agent}/run"), b.draft)?;
    if b.task.trim().is_empty() {
        return Err(Error::bad("Say what the agent has to do, as in {\"task\": \"…\"}."));
    }
    let s = start(&app, Order { bot, draft: b.draft, agent, task: b.task, by: "api".into(), event: b.event, values: b.inputs, ..Default::default() })?;
    finished(&app, s, b.wait.unwrap_or(true)).await
}

pub async fn api_run(State(app): State<App>, Operator(_): Operator, Path((bot, id)): Path<(String, String)>) -> Result<Json<Value>> {
    row(&app, &id, true)?.filter(|r| r["bot"] == bot.as_str()).map(Json).ok_or_else(|| Error::missing("That run"))
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Many {
    rows: Vec<Map<String, Value>>,
    csv: String,
    /// A table of the bot instead.
    table: String,
    at_once: u32,
    draft: bool,
    /// Which part of each row is told to which input. Same names need none.
    names: Map<String, Value>,
}

/// Runs a flow once for each row of a list, and gives the rows back with what came of them.
pub async fn api_many(State(app): State<App>, headers: HeaderMap, Path((bot, flow)): Path<(String, String)>, Json(b): Json<Many>) -> Result<Json<Value>> {
    may(&app, &headers, &bot, &format!("/api/v1/bots/{bot}/flows/{flow}/many"), b.draft)?;
    let rows: Vec<Value> = if !b.table.is_empty() {
        let work = tables::Work { op: "find".into(), top: 10_000, ..Default::default() };
        list(&tables::run(&app, &bot, &b.table, &work)?)
    } else if !b.csv.is_empty() {
        list(&openbot_core::convert::rows(openbot_core::convert::read_csv(&b.csv)))
    } else {
        b.rows.into_iter().map(Value::Object).collect()
    };
    if rows.is_empty() || rows.len() > 10_000 {
        return Err(Error::bad("Give between 1 and 10,000 rows."));
    }
    let loaded = runtime::load(&app, &bot, b.draft)?;
    if loaded.bot.start_of(&flow).is_none() {
        return Err(Error::missing("That flow"));
    }
    let packs = app.packs();
    let engine = openbot_core::Engine::new(&loaded.bot, &packs, runtime::clock(&loaded.bot));
    // Files that the flows make need something to belong to.
    let live = Live::quiet(keeper(&app, &bot)?, &bot, b.draft, loaded.clone());
    let mut jobs = Vec::new();
    let mut out: Vec<Value> = Vec::new();
    let mut at = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let mut given = row.as_object().cloned().unwrap_or_default();
        for (input, column) in &b.names {
            given.insert(input.clone(), row[to_text(column)].clone());
        }
        match engine.inputs(&flow, &given.into()) {
            Ok(inputs) => {
                let mut vars: Map<String, Value> = loaded.bot.variables.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                vars.extend(inputs);
                vars.insert("event".into(), row.clone());
                jobs.push(Job { flow: flow.clone(), vars });
                at.push(i);
                out.push(Value::Null);
            }
            Err(e) => out.push(json!({ "ok": false, "error": e })),
        }
    }
    let results = many(&app, &live, &loaded, jobs, if b.at_once == 0 { 4 } else { b.at_once }).await;
    for (i, r) in at.into_iter().zip(list(&results)) {
        out[i] = r;
    }
    let failed = out.iter().filter(|r| r["ok"] != true).count();
    let tokens = live.log.lock().unwrap().tokens;
    // Each row again, with its result beside it.
    let together: Vec<Value> = rows
        .iter()
        .zip(&out)
        .map(|(row, r)| {
            let mut all = row.as_object().cloned().unwrap_or_default();
            match &r["value"] {
                Value::Object(m) => all.extend(m.clone()),
                Value::Null => {}
                v => {
                    all.insert("result".into(), v.clone());
                }
            }
            if let Some(e) = r["error"].as_str() {
                all.insert("error".into(), e.into());
            }
            all.into()
        })
        .collect();
    let csv = openbot_core::convert::write_csv(&openbot_core::convert::lines(&together.clone().into()));
    Ok(Json(json!({ "rows": together, "csv": csv, "failed": failed, "tokens": tokens })))
}

// ---- In the studio -----------------------------------------------------------------------------------

fn row(app: &App, id: &str, all: bool) -> Result<Option<Value>> {
    let v = app
        .db()
        .get()
        .query_row("SELECT * FROM runs WHERE id = ?1", [id], |r| {
            let mut v = brief(r)?;
            for name in if all { &["output", "input", "steps"][..] } else { &["output"] } {
                let mut read: Value = serde_json::from_str(&r.get::<_, String>(*name)?).unwrap_or_default();
                if let Some(size) = read.get_mut("#size").map(Value::take) {
                    (v[format!("{name}Size")], read) = (size, Value::Null);
                }
                v[*name] = read;
            }
            Ok(v)
        })
        .optional()?;
    Ok(v)
}

fn brief(r: &rusqlite::Row) -> rusqlite::Result<Value> {
    Ok(json!({
        "run": r.get::<_, String>("id")?, "bot": r.get::<_, String>("bot")?, "draft": r.get::<_, bool>("draft")?, "routine": r.get::<_, String>("routine")?, "flow": r.get::<_, String>("flow")?,
        "agent": r.get::<_, String>("agent")?, "by": r.get::<_, String>("started_by")?, "state": r.get::<_, String>("state")?, "error": r.get::<_, String>("error")?,
        "started": r.get::<_, i64>("started")?, "ended": r.get::<_, i64>("ended")?, "ms": r.get::<_, i64>("ms")?, "tokens": [r.get::<_, i64>("tokens_in")?, r.get::<_, i64>("tokens_out")?],
    }))
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Which {
    state: String,
    routine: String,
    flow: String,
    agent: String,
    draft: Option<bool>,
    before: i64,
    count: usize,
}

pub async fn runs(State(app): State<App>, Operator(_): Operator, Path(bot): Path<String>, Query(w): Query<Which>) -> Result<Json<Value>> {
    let db = app.db();
    let db = db.get();
    let mut sql = String::from("SELECT * FROM runs WHERE bot = ?1");
    let mut given: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(bot)];
    for (column, value) in [("state", &w.state), ("routine", &w.routine), ("flow", &w.flow), ("agent", &w.agent)] {
        if !value.is_empty() {
            given.push(Box::new(value.clone()));
            sql.push_str(&format!(" AND {column} = ?{}", given.len()));
        }
    }
    if let Some(d) = w.draft {
        sql.push_str(if d { " AND draft = 1" } else { " AND draft = 0" });
    }
    if w.before > 0 {
        given.push(Box::new(w.before));
        sql.push_str(&format!(" AND started < ?{}", given.len()));
    }
    sql.push_str(&format!(" ORDER BY started DESC, rowid DESC LIMIT {}", if w.count == 0 { 100 } else { w.count.min(1000) }));
    let mut q = db.prepare(&sql)?;
    let rows: Vec<Value> = q.query_map(rusqlite::params_from_iter(given.iter()), brief)?.collect::<rusqlite::Result<_>>()?;
    Ok(Json(rows.into()))
}

pub async fn run(State(app): State<App>, Operator(_): Operator, Path((bot, id)): Path<(String, String)>) -> Result<Json<Value>> {
    let mut v = row(&app, &id, true)?.filter(|r| r["bot"] == bot.as_str()).ok_or_else(|| Error::missing("That run"))?;
    // While it goes on, what it has done so far is only in memory.
    if matches!(v["state"].as_str(), Some("running")) {
        if let Ok(live) = find(&app, &id) {
            let log = live.log.lock().unwrap();
            v["steps"] = json!(log.steps);
            v["tokens"] = json!(log.tokens);
        }
    }
    Ok(Json(v))
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct TryOut {
    routine: String,
    flow: String,
    agent: String,
    task: String,
    event: Value,
    values: Map<String, Value>,
    /// The same as an earlier run was given.
    again: String,
    live: bool,
}

/// Runs something now, for the author who is working on it.
pub async fn try_out(State(app): State<App>, Editor(_): Editor, Path(bot): Path<String>, Json(mut b): Json<TryOut>) -> Result<Json<Value>> {
    let mut draft = !b.live;
    if !b.again.is_empty() {
        let old = row(&app, &b.again, true)?.filter(|r| r["bot"] == bot.as_str()).ok_or_else(|| Error::missing("That run"))?;
        if old["inputSize"].is_number() {
            return Err(Error::bad("This run was given more than OpenBot keeps, so it can't be repeated from here."));
        }
        (b.routine, b.flow, b.agent) = (to_text(&old["routine"]), to_text(&old["flow"]), to_text(&old["agent"]));
        b.event = old["input"]["event"].clone();
        b.values = old["input"]["values"].as_object().cloned().unwrap_or_default();
        draft = old["draft"] == true;
    }
    let loaded = runtime::load(&app, &bot, draft)?;
    let mut order =
        Order { bot: bot.clone(), draft, flow: b.flow, agent: b.agent, task: b.task, by: "test".into(), event: b.event, values: b.values, ..Default::default() };
    if let Some(r) = loaded.bot.routines.get(&b.routine) {
        let event = if order.event.is_null() { sample(&app, &bot, r, &loaded).await? } else { order.event.clone() };
        order = Order { draft, by: "test".into(), values: order.values, ..Order::of(&bot, &b.routine, r, event) };
        order.mail.clear();
    }
    Ok(Json(json!({ "run": start(&app, order)?.id })))
}

/// Something like what would start a routine, so that it can be tried before it happens.
async fn sample(app: &App, bot: &str, r: &Routine, loaded: &Loaded) -> Result<Value> {
    if !r.sample.is_null() {
        return Ok(r.sample.clone());
    }
    Ok(match r.when.as_str() {
        "feed" => {
            let items = feed(app, &r.source).await?;
            json!({ "item": items[0], "items": items.into_iter().take(10).collect::<Vec<_>>(), "feed": r.source })
        }
        "folder" => {
            let folder = files::allowed(app, &r.source)?;
            let all = files::entries(&folder, &r.only)?;
            json!({ "file": all.into_iter().next().ok_or_else(|| Error::bad("There is no such file in that folder yet."))? })
        }
        "row" => {
            let work = tables::Work { op: "find".into(), top: 1, descending: true, ..Default::default() };
            let row = list(&tables::run(app, bot, &r.table, &work)?).into_iter().next().ok_or_else(|| Error::bad("That table is still empty."))?;
            json!({ "row": row, "change": "add", "table": r.table })
        }
        "mail" => {
            json!({ "from": "visitor@example.org", "name": "Asha", "subject": "Group visit", "text": "Hello,\nwe are 40 students and would like to come next Friday.\nAsha", "files": [], "date": openbot_core::funcs::stamp(now(), 0) })
        }
        "ended" => {
            json!({ "session": "example", "channel": "page", "lang": loaded.bot.default_language, "vars": {}, "started": openbot_core::funcs::stamp(now() - 40, runtime::clock(&loaded.bot).offset_min), "seconds": 40, "messages": [{ "role": "visitor", "text": "When are you open?" }, { "role": "bot", "text": "From 9:30 to 18:00." }], "text": "visitor: When are you open?\nbot: From 9:30 to 18:00.\n" })
        }
        "failed" => json!({ "run": "example", "name": "Daily report", "error": "HTTP 500", "flow": "", "agent": "" }),
        "call" | "form" => json!({ "method": "POST", "query": {}, "headers": {}, "body": {}, "raw": "" }),
        _ => {
            let c = runtime::clock(&loaded.bot);
            let t = openbot_core::funcs::stamp(now(), c.offset_min);
            json!({ "time": t, "date": &t[..10] })
        }
    })
}

pub async fn stop(State(app): State<App>, Operator(me): Operator, Path((bot, id)): Path<(String, String)>) -> Result<Json<Value>> {
    row(&app, &id, false)?.filter(|r| r["bot"] == bot.as_str() && r["ended"] == 0).ok_or_else(|| Error::bad("This run has ended already."))?;
    let live = find(&app, &id)?;
    live.cancelled.store(true, Ordering::Relaxed);
    live.stop();
    app.db().get().execute("DELETE FROM timers WHERE session = ?1", [&id])?;
    app.db().log(&me.name, "stopped a run", &id);
    // One that is waiting isn't doing anything that could notice.
    let waits = live.state.try_lock().is_ok();
    if waits {
        let _ = app.db().get().execute("UPDATE sessions SET mode = 'ended' WHERE id = ?1", [&id]);
        app.hub.forget_session(&id);
        finish(&app, &id, "stopped", &format!("stopped by {}", me.name), Value::Null);
        tell(&app, &live);
        app.tell(json!({ "t": "conversation", "id": id, "bot": live.bot, "mode": "ended" }));
    }
    Ok(Json(json!({ "ok": true })))
}

/// What starts by itself, when it is due, how it went last, and the addresses that belong to it.
pub async fn routines(State(app): State<App>, Operator(_): Operator, Path(bot): Path<String>) -> Result<Json<Value>> {
    let loaded = runtime::load_draft(&app, &bot)?;
    let live = runtime::load_live(&app, &bot).ok();
    let here = local_now(&loaded.bot);
    let mut out = Map::new();
    for (id, r) in &loaded.bot.routines {
        let on = live.as_ref().and_then(|l| l.bot.routines.get(id)).filter(|r| r.on);
        let last: Option<(String, String, i64, String)> = app
            .db()
            .get()
            .query_row("SELECT id, state, started, error FROM runs WHERE bot = ?1 AND routine = ?2 AND draft = 0 ORDER BY started DESC LIMIT 1", [&bot, id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .optional()?;
        let looked: Value = app.db().kv(&format!("looked:{}", key(&bot, id)))?.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let secret = token(&app, if r.when == "form" { "form" } else { "call" }, &key(&bot, id));
        let path = match r.when.as_str() {
            "call" => format!("/run/{bot}/{id}{}", if r.open { format!("/{secret}") } else { String::new() }),
            "form" => format!("/form/{bot}/{id}"),
            _ => String::new(),
        };
        // The next times by what the author has now, whether it is published or not.
        let mut soon = Vec::new();
        let mut from = here;
        while let Some(local) = Some(r).filter(|r| r.timed() && soon.len() < 3).and_then(|r| r.next(from).ok().flatten()) {
            soon.push(to_unix(&loaded.bot, local));
            from = local;
        }
        out.insert(
            id.clone(),
            json!({
                "soon": soon,
                // The published version is what counts.
                "live": on.is_some(), "next": on.and_then(|r| due_at(&loaded.bot, r, here)), "path": path, "problem": looked["problem"],
                "last": last.map(|(run, state, started, error)| json!({ "run": run, "state": state, "started": started, "error": error })),
            }),
        );
    }
    Ok(Json(out.into()))
}

/// Forgets old runs. Those that still wait stay.
pub fn tidy(app: &App, keep_days: u32) -> Result<()> {
    let db = app.db();
    let db = db.get();
    db.execute("DELETE FROM runs WHERE started < ?1 AND ended > 0", [now() - i64::from(keep_days.max(1)) * 86_400])?;
    db.execute("DELETE FROM runs WHERE draft = 1 AND started < ?1", [now() - 7 * 86_400])?;
    db.execute("DELETE FROM seen WHERE id != '' AND at < ?1", [now() - 120 * 86_400])?;
    Ok(())
}

/// Runs that were at work when OpenBot was last switched off can't go on.
pub fn wake_up(app: &App) -> Result<()> {
    let n = app.db().get().execute(
        "UPDATE runs SET state = 'failed', error = 'OpenBot was switched off meanwhile', ended = ?1 WHERE state = 'running' OR (state = 'waiting' AND steps = '')",
        [now()],
    )?;
    if n > 0 {
        tracing::info!("{n} run(s) had been cut off");
    }
    Ok(())
}
