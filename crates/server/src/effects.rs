//! Carrying out what a flow asks for: searching, model replies, web requests, code, tables, email.

use crate::api;
use crate::app::App;
use crate::db::now;
use crate::error::{Error, Result};
use crate::llm::{self, Ask};
use crate::mail::{self, Mail};
use crate::publish::host_allowed;
use crate::runtime::{Live, Loaded, Note};
use crate::tables::{self, Work};
use crate::{code, files, knowledge, mcp, runs, signin, sql};
use axum::http::header;
use openbot_core::engine::{Cut, Outcome, Reply, Turn};
use openbot_core::expr::to_text;
use openbot_core::model::{Header, Kind};
use openbot_core::text::{speakable, Sentences};
use openbot_core::{Effect, Session};
use rusqlite::params;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Carries something out, and tries again as often as the step says. Gives how often it was tried.
pub async fn attempt(app: &App, live: &Live, loaded: &Loaded, state: &Session, effect: Effect) -> (Outcome, u32) {
    let node = state.at.as_ref().and_then(|n| loaded.bot.nodes.get(n));
    if let Some(n) = node.filter(|n| live.draft && !n.pin.is_null() && !matches!(n.kind, Kind::Agent(_))) {
        return (pinned(&effect, &n.pin), 1);
    }
    let (times, wait) = node.map_or((0, 0.0), |n| (n.retry.times.min(20), n.retry.wait.clamp(0.0, 600.0)));
    let mut tries = 1;
    loop {
        let outcome = carry_out(app, live, loaded, state, effect.clone()).await;
        let again = match &outcome {
            // Only an owner can change what Settings forbid.
            Outcome::Failed(why) => !why.contains("Settings, Safety"),
            // What was wrong with the request itself stays wrong.
            Outcome::Http { status, .. } => *status >= 500 || matches!(status, 408 | 425 | 429),
            _ => false,
        };
        if !again || tries > times || live.cancelled.load(Ordering::Relaxed) {
            return (outcome, tries);
        }
        tries += 1;
        tokio::select! {
            () = tokio::time::sleep(Duration::from_secs_f64(wait)) => {}
            () = live.stopped() => return (outcome, tries - 1),
        }
    }
}

/// What an author said a step gives while they try things out.
fn pinned(effect: &Effect, pin: &Value) -> Outcome {
    match effect {
        Effect::Http { .. } => canned(pin),
        Effect::Model { .. } => Outcome::Text(to_text(pin)),
        Effect::Email { .. } | Effect::Later { .. } | Effect::Pause { .. } => Outcome::Text(String::new()),
        Effect::Code { .. } if pin.get("result").is_none() => Outcome::Value(json!({ "result": pin })),
        Effect::Search { .. } => serde_json::from_value(pin.clone()).map_or_else(|_| Outcome::Hits(vec![]), Outcome::Hits),
        _ => Outcome::Value(pin.clone()),
    }
}

pub async fn carry_out(app: &App, live: &Live, loaded: &Loaded, state: &Session, effect: Effect) -> Outcome {
    let node = state.at.clone().unwrap_or_default();
    let deep = || state.vars.get("#deep").and_then(Value::as_u64).unwrap_or(0) + 1;
    let result = match effect {
        Effect::Search { query, top, labels } => return Outcome::Hits(knowledge::find(app, loaded, &query, &state.lang, &labels, top as usize).await),
        Effect::Model { id, server, model, messages, tools, answer, schema, temperature, max_tokens } => {
            return write(app, live, &id, Ask { server, model, messages, tools, answer, schema, temperature, max_tokens }).await;
        }
        Effect::Http { method, url, headers, body, timeout, plain } => {
            tokio::select! {
                r = http(app, &method, &url, headers, body, timeout, plain) => r,
                () = live.stopped() => Err(Error::bad("stopped")),
            }
        }
        Effect::Mcp { server, tool, input, timeout } => {
            let work = async {
                let conn =
                    app.settings().connection(&server).filter(|c| c.enabled).cloned().ok_or_else(|| Error::bad("the MCP server of this tool is gone or switched off"))?;
                mcp::call(app, &conn, &tool, &input, timeout).await
            };
            tokio::select! {
                r = work => r,
                () = live.stopped() => Err(Error::bad("stopped")),
            }
        }
        Effect::Many { list } => {
            let all = list.into_iter().map(|e| Box::pin(carry_out(app, live, loaded, state, e)));
            return Outcome::Many(futures_util::future::join_all(all).await);
        }
        Effect::Flows { jobs, at_once } => return Outcome::Value(runs::many(app, live, loaded, jobs, at_once).await),
        Effect::File { op, file, form, name, kind, data, folder } => {
            let wish = files::Wish { op: &op, file: &file, form: &form, name: &name, kind: &kind, data: &data, folder: &folder };
            files::work(app, &live.bot, &live.id, wish).await.map(Outcome::Value)
        }
        Effect::Sql { server, query, values, top } => {
            let work = async {
                let conn =
                    app.settings().connection(&server).filter(|c| c.enabled).cloned().ok_or_else(|| Error::bad("the database of this step is gone or switched off"))?;
                sql::ask(app, &conn, &query, &values, top as usize).await
            };
            tokio::select! {
                r = work => r.map(Outcome::Value),
                () = live.stopped() => Err(Error::bad("stopped")),
            }
        }
        Effect::Pause { seconds, typing } => {
            if typing {
                live.send(&Note::Typing);
            }
            tokio::select! {
                () = tokio::time::sleep(Duration::from_secs_f64(seconds)) => {}
                () = live.stopped() => {}
            }
            Ok(Outcome::Text(String::new()))
        }
        Effect::Code { code, input, timeout } => {
            let run = run_code(code, input, timeout).await;
            run.map(|(value, log)| {
                if live.draft {
                    log.iter().for_each(|text| live.send(&Note::Log { node: &node, text }));
                }
                live.log.lock().unwrap().printed(&log);
                Outcome::Value(value)
            })
        }
        Effect::Table { table, op, filters, values, sort, descending, top } => {
            let work = Work { op, filters, values, sort, descending, top: top as usize };
            tables::run_for(app, &live.bot, &table, &work, deep()).map(Outcome::Value)
        }
        Effect::Email { to, reply_to, subject, text, rich, files: wanted } => {
            // Nobody may use a public bot to flood a mailbox: strictest where visitors choose the address.
            let mut limits = vec![(format!("bot {}", live.bot), 500), (format!("talk {}", live.id), if live.channel == runs::RUN { 100 } else { 5 })];
            let own = matches!(loaded.bot.nodes.get(&node).map(|n| &n.kind), Some(Kind::Email(e)) if !e.to.contains("{{"));
            if !own && live.channel != runs::RUN {
                limits.push((format!("to {}", to.trim().to_lowercase()), 5));
            }
            if let Err(e) = app.hub.allow_mail(&limits) {
                return Outcome::Failed(e.text);
            }
            let work = async {
                let mut attached = Vec::new();
                for f in &wanted {
                    attached.push(files::load(app, &live.bot, f).await?);
                }
                mail::send(app, Mail { to: &to, reply_to: &reply_to, subject: &subject, text: &text, rich, files: attached }).await
            };
            work.await.map(|()| Outcome::Text(String::new()))
        }
        Effect::Later { flow, at } => plan(app, &live.id, &flow, at).map(|()| Outcome::Text(String::new())),
        // The conversation itself deals with these.
        Effect::Hold { .. } => Ok(Outcome::Text(String::new())),
        Effect::Wait { .. } => Err(Error::bad("it can't wait that long here")),
    };
    result.unwrap_or_else(|e| {
        if live.draft {
            live.send(&Note::Log { node: &node, text: &e.text });
        } else {
            app.metrics.add("step_errors", 1);
            tracing::warn!("{} step {node}: {e}", live.bot);
        }
        Outcome::Failed(e.text)
    })
}

/// Has the model write a reply, passing it on sentence by sentence.
async fn write(app: &App, live: &Live, id: &str, ask: Ask) -> Outcome {
    #[derive(Default)]
    struct Heard {
        full: String,
        sentences: Sentences,
    }
    let said = Mutex::new(Heard::default());
    if !id.is_empty() {
        live.send(&Note::Typing);
    }
    let began = Instant::now();
    let work = ask_model(app, &live.bot, ask, |text| {
        if id.is_empty() {
            return;
        }
        let mut said = said.lock().unwrap();
        said.full.push_str(text);
        live.send(&Note::Delta { id, text });
        for s in said.sentences.push(text) {
            live.send(&Note::Say { id, text: &speakable(&s) });
        }
    });
    let done = tokio::select! {
        r = work => Some(r),
        () = live.stopped() => None,
    };
    let mut said = said.into_inner().unwrap();
    match done {
        Some(Ok(reply)) => {
            app.metrics.model(began.elapsed(), true);
            if let Some(rest) = said.sentences.finish().filter(|_| !id.is_empty()) {
                live.send(&Note::Say { id, text: &speakable(&rest) });
            }
            Outcome::Reply(reply)
        }
        Some(Err(e)) => {
            app.metrics.model(began.elapsed(), false);
            tracing::warn!("model: {e}");
            // Keep what was already shown rather than replacing it with an apology.
            if said.full.trim().chars().count() > 40 {
                Outcome::Stopped(said.full)
            } else {
                Outcome::Failed(e.text)
            }
        }
        None => Outcome::Stopped(said.full),
    }
}

/// Asks a model, on the server that was chosen or the usual one, with the pictures the conversation has.
pub async fn ask_model(app: &App, bot: &str, ask: Ask, on_text: impl FnMut(&str) + Send) -> Result<Reply> {
    let conn = llm::connection(app, &ask.server).await?;
    let pictures = files::pictures(app, bot, &ask.messages).await;
    let _slot = app.model_slots.acquire().await.map_err(|e| Error::bad(e.to_string()))?;
    llm::chat(app, &conn, ask, &pictures, on_text).await
}

/// Asks a single question and returns the whole answer. Half an answer is an error.
pub async fn ask_once(app: &App, bot: &str, messages: Vec<Turn>, temperature: f64, max_tokens: u32) -> Result<String> {
    let reply = ask_model(app, bot, Ask { messages, temperature, max_tokens, ..Default::default() }, |_| {}).await?;
    match reply.cut {
        Cut::No => {}
        Cut::Long => return Err(Error::bad("The language model's answer got too long and was cut off.")),
        Cut::Circles => return Err(Error::bad("The language model said the same again and again, so it was stopped. Try a larger one.")),
    }
    Ok(reply.text)
}

/// Asks for JSON of a certain form. What doesn't fit may be mended once.
pub async fn ask_form(app: &App, system: &str, text: &str, schema: &Value, max_tokens: u32) -> Result<Value> {
    let system = format!("{system}\n\nReply with one JSON object and nothing else. It has to fit this JSON Schema:\n{schema}");
    let mut messages = vec![Turn::new("system", &system), Turn::new("user", text)];
    let mut problem = String::new();
    for round in 0..3 {
        let ask = Ask { messages: messages.clone(), schema: schema.clone(), temperature: 0.2, max_tokens, ..Default::default() };
        let reply = ask_model(app, "", ask, |_| {}).await?;
        let said = reply.text;
        let start = said.find('{').unwrap_or(said.len());
        let read = serde_json::Deserializer::from_str(&said[start..]).into_iter::<Value>().next().and_then(|v| v.ok());
        match read.ok_or_else(|| "it isn't a JSON object".to_string()).and_then(|v| openbot_core::schema::settle(schema, &v)) {
            Ok(v) => return Ok(v),
            Err(_) if !reply.cut.is_no() => {
                problem = if reply.cut == Cut::Long { "its answer got too long and was cut off" } else { "it said the same again and again" }.into();
                messages.push(Turn::new("assistant", "{}"));
                messages.push(Turn::new("user", "Your answer got too long and was cut off. Write the whole JSON object again, as short as possible."));
                if round > 0 {
                    break;
                }
            }
            Err(e) => {
                messages.push(Turn::new("assistant", if said.is_empty() { "{}" } else { &said }));
                messages.push(Turn::new("user", &format!("That doesn't fit: {e} Write the whole JSON object again, corrected.")));
                problem = e;
            }
        }
    }
    Err(Error::bad(format!("The language model didn't manage to write what was asked for: {problem}")))
}

/// Makes a web request. When a service has had enough of a sign-in's token before its time, a new one is tried.
#[allow(clippy::too_many_arguments)]
pub async fn http(app: &App, method: &str, url: &str, headers: Vec<Header>, body: String, timeout: u32, plain: bool) -> Result<Outcome> {
    let first = request(app, method, url, &headers, &body, timeout, plain).await?;
    if !matches!(first, Outcome::Http { status: 401, .. }) {
        return Ok(first);
    }
    let sent: Vec<String> = headers.iter().map(|h| h.value.clone()).chain([url.to_string(), body]).collect();
    let Some(new) = signin::instead(app, &sent).await else { return Ok(first) };
    let headers: Vec<Header> = headers.into_iter().zip(&new).map(|(h, value)| Header { value: value.clone(), ..h }).collect();
    let (url, body) = (&new[headers.len()], &new[headers.len() + 1]);
    let second = request(app, method, url, &headers, body, timeout, plain).await?;
    if matches!(second, Outcome::Http { status: 401, .. }) {
        signin::refused(app, &new);
    }
    Ok(second)
}

async fn request(app: &App, method: &str, url: &str, headers: &[Header], body: &str, timeout: u32, plain: bool) -> Result<Outcome> {
    let parsed = reqwest::Url::parse(url).map_err(|_| Error::bad("the address isn't valid"))?;
    let host = parsed.host_str().unwrap_or("").to_string();
    if !["http", "https"].contains(&parsed.scheme()) || !host_allowed(&app.settings().api_hosts, &host) {
        return Err(Error::bad(format!("calls to {host} are not allowed in Settings, Safety")));
    }
    let method = reqwest::Method::from_bytes(method.as_bytes()).map_err(|_| Error::bad("the method isn't valid"))?;
    let mut req = app.http.pick(&parsed).request(method, parsed).timeout(Duration::from_secs(timeout.into()));
    if body.trim_start().starts_with(['{', '[']) && !headers.iter().any(|h| h.name.eq_ignore_ascii_case("content-type")) {
        req = req.header(header::CONTENT_TYPE, "application/json");
    }
    for h in headers {
        req = req.header(&h.name, &h.value);
    }
    if !body.is_empty() {
        req = req.body(body.to_string());
    }
    let res = req.send().await.map_err(|e| Error::bad(if e.is_timeout() { "no answer in time" } else { "not reachable" }))?;
    let status = res.status().as_u16();
    let page = res.headers().get(header::CONTENT_TYPE).and_then(|h| h.to_str().ok()).is_some_and(|t| t.contains("html"));
    let bytes = api::limited(res, 8 << 20).await?;
    let body = serde_json::from_slice(&bytes).unwrap_or_else(|_| {
        let text = knowledge::decode(&bytes).unwrap_or_else(|_| String::from_utf8_lossy(&bytes).into_owned());
        // A model wants to read what a page says, not how it is made.
        if plain && page { openbot_core::convert::plain(&text) } else { text }.into()
    });
    Ok(Outcome::Http { status, body })
}

pub async fn run_code(source: String, input: Value, timeout: u32) -> Result<(Value, Vec<String>)> {
    let limit = Duration::from_secs(timeout.into());
    tokio::task::spawn_blocking(move || code::run(&source, &input, limit)).await?.map_err(Error::bad)
}

/// Plans a flow for later in this conversation, moves it, or takes it back.
fn plan(app: &App, session: &str, flow: &str, at: Option<i64>) -> Result<()> {
    let db = app.db();
    let db = db.get();
    match at {
        Some(at) => db.execute("INSERT OR REPLACE INTO timers (session, flow, at) VALUES (?1, ?2, ?3)", params![session, flow, at.max(now())])?,
        None => db.execute("DELETE FROM timers WHERE session = ?1 AND flow = ?2", params![session, flow])?,
    };
    Ok(())
}

/// What an API or email step gets from a saved test instead of the real thing.
pub fn canned(reply: &Value) -> Outcome {
    match reply.get("status").and_then(Value::as_u64) {
        Some(status) => Outcome::Http { status: status as u16, body: reply.get("body").cloned().unwrap_or(Value::Null) },
        None => match reply.get("error") {
            Some(e) => Outcome::Failed(to_text(e)),
            None => Outcome::Http { status: 200, body: reply.clone() },
        },
    }
}
