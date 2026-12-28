//! Saved test conversations: playing them against a bot and checking what it says.
//!
//! Tests change nothing outside: tables are copies, no email is sent, and API steps only call out when
//! they merely read. A test can say what an API step gets back instead.

use crate::app::App;
use crate::auth::Editor;
use crate::bots;
use crate::effects;
use crate::error::{Error, Result};
use crate::files;
use crate::knowledge;
use crate::llm::Ask;
use crate::runs;
use crate::runtime::{self, Gear, Loaded};
use crate::tables::{self, Row, Table, Work};
use axum::extract::{Path, State};
use axum::Json;
use openbot_core::engine::{Job, Outcome, Reply, Stage, ToolCall, Waiting};
use openbot_core::expr::{list, same, to_text};
use openbot_core::model::{Expect, Kind, Test, TestStep, MAIN};
use openbot_core::text::fold;
use openbot_core::{Effect, Event, Input, Mode, Session};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::time::Instant;

#[derive(Debug, Default, Serialize)]
pub struct Played {
    pub said: String,
    pub got: Vec<String>,
    pub choices: Vec<String>,
    /// What was expected and didn't happen, in words.
    pub failed: Vec<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub id: String,
    pub name: String,
    pub ok: bool,
    pub steps: Vec<Played>,
    pub visited: BTreeSet<String>,
    pub ms: u64,
}

struct Play<'a> {
    app: &'a App,
    loaded: &'a Loaded,
    test: &'a Test,
    tables: Vec<(Table, Vec<Row>)>,
    state: Session,
    waiting: Waiting,
    visited: BTreeSet<String>,
    /// Steps passed since the last message.
    passed: Vec<String>,
    /// Tools that agents used since then, by all the names they go by.
    used: Vec<String>,
    /// How much of the model's part has been read.
    read: usize,
}

async fn equipped(app: &App, loaded: &Loaded, test: &Test, tables: impl Iterator<Item = &Table>) -> Gear {
    let heads = tables.map(|t| Table { id: t.id.clone(), name: t.name.clone(), columns: t.columns.clone(), rows: vec![] }).collect();
    // A model that a test speaks for is there.
    let spoken_for = |id: &String| id == "model" || matches!(loaded.bot.nodes.get(id).map(|n| &n.kind), Some(Kind::Ai(_)));
    Gear::of(app, loaded).await.with(heads, test.replies.keys().any(spoken_for))
}

/// One answer from the part that a test gives the model.
fn spoken(line: &Value, nr: usize) -> Reply {
    let calls = line["calls"].as_array().into_iter().flatten().enumerate();
    let calls = calls
        .map(|(i, c)| ToolCall {
            id: format!("call_{nr}_{i}"),
            name: to_text(&c["name"]),
            input: if c["input"].is_null() { json!({}) } else { c["input"].clone() },
            ..Default::default()
        })
        .collect();
    Reply { text: if line.is_object() { to_text(&line["text"]) } else { to_text(line) }, calls, ..Default::default() }
}

fn with_rows(tables: Vec<Table>) -> Vec<(Table, Vec<Row>)> {
    tables
        .into_iter()
        .map(|mut t| {
            let rows = tables::numbered(std::mem::take(&mut t.rows));
            (t, rows)
        })
        .collect()
}

pub async fn play(app: &App, loaded: &Loaded, id: &str, test: &Test, mut tables: Vec<Table>) -> Report {
    tables.iter_mut().filter(|t| test.empty.contains(&t.id)).for_each(|t| t.rows.clear());
    let began = Instant::now();
    let routine = loaded.bot.routines.get(&test.routine).cloned();
    let event = if test.event.is_null() { routine.as_ref().map(|r| r.sample.clone()).unwrap_or_default() } else { test.event.clone() };
    let (agent, task) = match &routine {
        Some(r) if r.task.trim().is_empty() => (r.agent.clone(), "{{event}}"),
        Some(r) => (r.agent.clone(), r.task.as_str()),
        None => (test.agent.clone(), ""),
    };
    let only = (!agent.is_empty()).then(|| Loaded {
        bot: loaded.bot.alone(&agent, task),
        index: loaded.index.clone(),
        keys: loaded.keys.clone(),
        embedder: loaded.embedder.clone(),
        assets: loaded.assets.clone(),
        ..*loaded
    });
    let loaded = only.as_ref().unwrap_or(loaded);
    let flow = routine.as_ref().map_or(test.flow.as_str(), |r| if agent.is_empty() { &r.flow } else { MAIN }).to_string();
    let lang = if test.lang.is_empty() { &loaded.bot.default_language } else { &test.lang };
    let gear = equipped(app, loaded, test, tables.iter()).await;
    let mut state = gear.engine(&loaded.bot).session("test", lang, 1);
    state.vars.extend(test.vars.iter().map(|(k, v)| (k.clone(), v.clone())));
    let mut p =
        Play { app, loaded, test, tables: with_rows(tables), state, waiting: Waiting::default(), visited: BTreeSet::new(), passed: vec![], used: vec![], read: 0 };
    let mut report = Report { id: id.into(), name: test.name.clone(), ok: true, ..Default::default() };
    let greeting = test.steps.first().filter(|s| s.say.trim().is_empty() && s.choose.trim().is_empty());
    let begin = if !test.routine.is_empty() && routine.is_none() {
        Err("The automation of this test is gone.".to_string())
    } else if flow.is_empty() {
        Ok(Input::Start)
    } else if !agent.is_empty() {
        Ok(Input::Run { flow, data: event, values: Default::default() })
    } else {
        let given = test.vars.clone().into_iter().collect();
        runs::told(app, &gear.engine(&loaded.bot), routine.as_ref(), &flow, &event, &given).map(|values| Input::Run { flow, data: event, values }).map_err(|e| e.text)
    };
    let mut first = match begin {
        Ok(input) => p.step(input, "").await,
        Err(e) => Played { failed: vec![e], ..Default::default() },
    };
    if let Some(s) = greeting.filter(|_| first.failed.is_empty()) {
        first.failed = p.check(s, &first).await;
    }
    report.steps.push(first);
    for s in test.steps.iter().skip(usize::from(greeting.is_some())) {
        let input = if s.choose.trim().is_empty() {
            Ok(Input::Text { text: s.say.clone() })
        } else {
            let want = fold(s.choose.trim());
            let found = p.waiting.choices.iter().find(|c| c.id == s.choose.trim() || fold(&c.label) == want).map(|c| Input::Choice { id: c.id.clone() });
            // Where a colleague decides, their choice is one, too.
            let ways = gear
                .engine(&loaded.bot)
                .asks(&p.state)
                .map(|a| a["ways"].as_array().cloned().unwrap_or_else(|| vec![json!({ "id": "yes" }), json!({ "id": "no" })]))
                .unwrap_or_default();
            let way = ways.iter().find(|w| w["id"] == s.choose.trim() || fold(&to_text(&w["name"])) == want).map(|w| Input::Decide {
                way: to_text(&w["id"]),
                by: "A colleague".into(),
                note: String::new(),
                values: json!(test.vars),
            });
            let found = found.or(way).or_else(|| p.waiting.suggest.iter().find(|t| fold(t) == want).map(|t| Input::Text { text: t.clone() }));
            found.ok_or_else(|| format!("There was no choice \"{}\" to press.", s.choose.trim()))
        };
        let said = if s.choose.trim().is_empty() { s.say.clone() } else { s.choose.clone() };
        match input {
            Ok(input) => {
                let mut played = p.step(input, &said).await;
                played.failed = p.check(s, &played).await;
                report.steps.push(played);
            }
            Err(why) => {
                report.steps.push(Played { said, failed: vec![why], ..Default::default() });
                break;
            }
        }
    }
    report.ok = report.steps.iter().all(|s| s.failed.is_empty());
    report.visited = p.visited;
    report.ms = began.elapsed().as_millis() as u64;
    report
}

impl Play<'_> {
    async fn step(&mut self, input: Input, said: &str) -> Played {
        let bot = &self.loaded.bot;
        if let Some(m) = self.app.meaning.view(self.app, bot) {
            let bot = bot.clone();
            // A test must not depend on whether the phrases happened to be ready.
            let _ = tokio::task::spawn_blocking(move || m.prepare(&bot)).await;
        }
        let gear = equipped(self.app, self.loaded, self.test, self.tables.iter().map(|t| &t.0)).await;
        let mut out = Played { said: said.into(), ..Default::default() };
        self.waiting = Waiting::default();
        self.passed.clear();
        self.used.clear();
        let mut input = input;
        loop {
            let step = gear.engine(bot).advance(&mut self.state, input);
            for e in step.events {
                match e {
                    Event::Message(m) => {
                        let links: String = m.links.iter().map(|l| format!(" [{}]", l.label)).collect();
                        out.got.push(format!("{}{links}", if m.text.is_empty() { &m.image } else { &m.text }));
                    }
                    Event::Wait(w) => {
                        out.choices = w.choices.iter().map(|c| c.label.clone()).chain(w.suggest.iter().cloned()).collect();
                        self.waiting = w;
                    }
                    Event::Step { node, .. } => {
                        self.visited.insert(node.clone());
                        self.passed.push(node);
                    }
                    Event::Work(w) if w.what == "tool" => {
                        out.got.push(format!("⚙ {}({}) → {}{}", w.name, w.input, if w.ok { "" } else { "⚠ " }, openbot_core::engine::clip(&w.result, 300)));
                        self.used.push(w.name);
                    }
                    Event::Work(w) => self.used.extend(w.input.as_array().into_iter().flatten().map(to_text)),
                    Event::Answer { status, body, .. } => out.got.push(format!("↩ {status} {}", to_text(&body))),
                    Event::Failed { why, .. } => out.got.push(format!("⚠ {why}")),
                    _ => {}
                }
            }
            let Some(effect) = step.effect else {
                if self.state.run.is_some() && self.state.mode == Mode::Ended && self.state.failed.is_empty() {
                    let result = gear.engine(bot).output(&self.state);
                    if !result.is_null() {
                        out.got.push(format!("= {}", to_text(&result)));
                    }
                }
                return out;
            };
            // An agent's tools are told apart by their names; everything else by its step.
            let names: Vec<String> = match &self.state.stage {
                Some(Stage::Tools { at, .. }) => at.iter().filter_map(|i| self.state.calls.get(*i)).map(|c| format!("tool:{}", c.call.name)).collect(),
                _ => vec![self.state.at.clone().unwrap_or_default()],
            };
            let outcome = match effect {
                Effect::Many { list } => {
                    let mut all = Vec::new();
                    for (e, name) in list.into_iter().zip(names) {
                        all.push(self.pretend(e, &name, &mut out).await);
                    }
                    Outcome::Many(all)
                }
                Effect::Flows { jobs, .. } => {
                    let mut all = Vec::new();
                    for job in jobs {
                        all.push(self.beside(job, &gear, &mut out).await);
                    }
                    Outcome::Value(all.into())
                }
                e => self.pretend(e, names.first().map_or("", String::as_str), &mut out).await,
            };
            input = Input::Done { outcome };
        }
    }

    /// A flow that another one runs beside itself.
    async fn beside(&mut self, job: Job, gear: &Gear, out: &mut Played) -> Value {
        let bot = &self.loaded.bot;
        let mut state = gear.engine(bot).session("test", "", 1);
        state.vars = job.vars;
        let mut input = Input::Run { flow: job.flow, data: Value::Null, values: Default::default() };
        loop {
            let step = gear.engine(bot).advance(&mut state, input);
            self.visited.extend(step.events.iter().filter_map(|e| if let Event::Step { node, .. } = e { Some(node.clone()) } else { None }));
            let outcome = match step.effect {
                None => break,
                Some(Effect::Flows { .. } | Effect::Many { .. }) => Outcome::Failed("tests go only one level deep here".into()),
                Some(e) => self.pretend(e, &state.at.clone().unwrap_or_default(), out).await,
            };
            input = Input::Done { outcome };
        }
        if state.failed.is_empty() {
            json!({ "ok": true, "value": gear.engine(bot).output(&state) })
        } else {
            json!({ "ok": false, "error": state.failed })
        }
    }

    async fn pretend(&mut self, effect: Effect, name: &str, out: &mut Played) -> Outcome {
        let reply = self.test.replies.get(name);
        let agent = matches!(self.loaded.bot.nodes.get(name).map(|n| &n.kind), Some(Kind::Agent(_)));
        let result: Result<Outcome> = match effect {
            Effect::Search { query, top, labels } => Ok(Outcome::Hits(knowledge::find(self.app, self.loaded, &query, &self.state.lang, &labels, top as usize).await)),
            Effect::Model { server, model, messages, tools, answer, schema, temperature, max_tokens, .. } => match reply.filter(|_| !agent) {
                Some(r) => Ok(match r.get("error") {
                    Some(e) => Outcome::Failed(to_text(e)),
                    None => Outcome::Text(to_text(r.get("body").unwrap_or(r))),
                }),
                None if self.test.replies.contains_key("model") => {
                    self.read += 1;
                    let line = list(&self.test.replies["model"]).into_iter().nth(self.read - 1);
                    line.map(|l| Outcome::Reply(spoken(&l, self.read))).ok_or_else(|| Error::bad("the model was asked more often than this test has answers for"))
                }
                None => effects::ask_model(self.app, &self.loaded.bot.id, Ask { server, model, messages, tools, answer, schema, temperature, max_tokens }, |_| {})
                    .await
                    .map(Outcome::Reply),
            },
            Effect::Http { method, url, headers, body, timeout, plain } => match reply {
                Some(r) => Ok(effects::canned(r)),
                None if method.eq_ignore_ascii_case("GET") => effects::http(self.app, &method, &url, headers, body, timeout, plain).await,
                None => Err(Error::bad("This changes something elsewhere, so tests don't do it. Give a sample reply in the test.")),
            },
            // Nothing says whether these only read, so tests need to be told what they give.
            Effect::File { op, file, form, name, kind, data, folder } if reply.is_none() => {
                let wish = files::Wish { op: &op, file: &file, form: &form, name: &name, kind: &kind, data: &data, folder: &folder };
                match files::pretend(self.app, &self.loaded.bot.id, &self.loaded.assets, &wish) {
                    Some(done) => done.map(Outcome::Value),
                    None => Err(Error::bad("Tests don't use files outside of the bot. Give a sample reply in the test.")),
                }
            }
            Effect::Mcp { .. } | Effect::Sql { .. } | Effect::File { .. } => match reply {
                Some(r) => Ok(match r.get("error") {
                    Some(e) => Outcome::Failed(to_text(e)),
                    None => Outcome::Value(r.get("body").unwrap_or(r).clone()),
                }),
                None => Err(Error::bad("Tests don't use MCP servers and databases. Give a sample reply in the test.")),
            },
            Effect::Many { .. } | Effect::Flows { .. } => Err(Error::bad("Tests go only one level deep here.")),
            Effect::Code { code, input, timeout } => effects::run_code(code, input, timeout).await.map(|x| Outcome::Value(x.0)),
            Effect::Table { table, op, filters, values, sort, descending, top } => {
                self.table(&table, &Work { op, filters, values, sort, descending, top: top as usize }).ok_or_else(|| Error::missing("That table")).map(Outcome::Value)
            }
            Effect::Email { to, subject, .. } => {
                out.got.push(format!("✉ {to}: {subject}"));
                Ok(match reply {
                    Some(r) => effects::canned(r),
                    None => Outcome::Text(String::new()),
                })
            }
            Effect::Pause { .. } | Effect::Later { .. } | Effect::Hold { .. } | Effect::Wait { .. } => Ok(Outcome::Text(String::new())),
        };
        result.unwrap_or_else(|e| {
            out.got.push(format!("⚠ {}", e.text));
            Outcome::Failed(e.text)
        })
    }

    fn table(&mut self, id: &str, w: &Work) -> Option<Value> {
        let (t, rows) = self.tables.iter_mut().find(|(t, _)| t.id == id)?;
        let next = rows.iter().map(|r| r.n).max().unwrap_or(0) + 1;
        let (value, changes) = tables::work(rows, &t.columns, w, next);
        changes.apply(rows);
        Some(value)
    }

    async fn check(&self, step: &TestStep, played: &Played) -> Vec<String> {
        let mut out = Vec::new();
        for e in &step.expect {
            out.extend(if e.kind == "judge" { self.judge(e.value.trim(), played).await } else { self.miss(e, played) });
        }
        out
    }

    /// Has a model say whether an answer is as it should be, where no fixed words can tell.
    async fn judge(&self, want: &str, played: &Played) -> Option<String> {
        let rule = json!({ "type": "object", "properties": { "true": { "type": "boolean" }, "why": { "type": "string" } }, "required": ["true"] });
        let system = "You check what a chatbot did. Say whether the statement about it is true, and in one sentence why.";
        let text = format!(
            "The visitor wrote: {}\n\nThe bot answered and did:\n{}\n\nStatement: {want}",
            if played.said.is_empty() { "(nothing yet)" } else { &played.said },
            played.got.join("\n")
        );
        match effects::ask_form(self.app, system, &text, &rule, 300).await {
            Ok(v) if v["true"] == true => None,
            Ok(v) => Some(format!("Not so: \"{want}\". {}", to_text(&v["why"]))),
            Err(e) => Some(format!("\"{want}\" couldn't be judged: {}", e.text)),
        }
    }

    /// Why an expectation isn't met, if it isn't.
    fn miss(&self, e: &Expect, played: &Played) -> Option<String> {
        let want = e.value.trim();
        let all = fold(&played.got.join("\n"));
        match e.kind.as_str() {
            "says" => (!all.contains(&fold(want))).then(|| format!("It didn't say \"{want}\".")),
            "not" => all.contains(&fold(want)).then(|| format!("It said \"{want}\".")),
            "offers" => (!played.choices.iter().any(|c| fold(c) == fold(want))).then(|| format!("It didn't offer \"{want}\".")),
            "step" => {
                let nodes = &self.loaded.bot.nodes;
                let passed = self.passed.iter().any(|id| id == want || nodes.get(id).is_some_and(|n| !n.title.is_empty() && fold(&n.title) == fold(want)));
                let name = nodes.get(want).map(|n| n.title.as_str()).filter(|t| !t.is_empty()).unwrap_or(want);
                (!passed).then(|| format!("It didn't pass the step \"{name}\"."))
            }
            "var" => {
                let mut at = Some(&Value::Object(self.state.vars.clone())).cloned();
                for key in e.var.trim().split('.') {
                    at = at.and_then(|v| v.get(key).cloned());
                }
                let have = at.unwrap_or(Value::Null);
                (!same(&have, &want.into())).then(|| format!("{} is \"{}\", not \"{want}\".", e.var.trim(), to_text(&have)))
            }
            "lang" => (self.state.lang != want).then(|| format!("The language is {}, not {want}.", self.state.lang)),
            "tool" | "notool" => {
                let want = fold(want);
                let used = self.used.iter().any(|u| fold(u) == want);
                match (e.kind.as_str(), used) {
                    ("tool", false) => Some(format!("It didn't use \"{}\".", e.value.trim())),
                    ("notool", true) => Some(format!("It used \"{}\".", e.value.trim())),
                    _ => None,
                }
            }
            "result" => {
                let packs = self.app.packs();
                let have = openbot_core::Engine::new(&self.loaded.bot, &packs, runtime::clock(&self.loaded.bot)).output(&self.state);
                let text = to_text(&have);
                (!fold(&text).contains(&fold(want))).then(|| format!("The result is \"{}\", without \"{want}\".", openbot_core::engine::clip(&text, 200)))
            }
            "failed" => (self.state.failed.is_empty() || !fold(&self.state.failed).contains(&fold(want))).then(|| {
                if self.state.failed.is_empty() {
                    "It didn't fail.".into()
                } else {
                    format!("It failed for another reason: {}", self.state.failed)
                }
            }),
            "ended" => (self.state.mode != Mode::Ended).then(|| "The conversation went on.".into()),
            "handoff" => (self.state.mode != Mode::Human).then(|| "It wasn't handed to a person.".into()),
            other => Some(format!("\"{other}\" can't be checked.")),
        }
    }
}

/// Plays all of a bot's tests and says which steps none of them reaches.
pub async fn all(app: &App, loaded: &Loaded, tables: impl Fn() -> Result<Vec<Table>>) -> Result<Value> {
    let mut reports = Vec::new();
    for (id, test) in &loaded.bot.tests {
        reports.push(play(app, loaded, id, test, tables()?).await);
    }
    let visited: BTreeSet<&String> = reports.iter().flat_map(|r| &r.visited).collect();
    let missed: Vec<&String> = loaded.bot.nodes.values().filter(|n| !visited.contains(&n.id) && !(n.flow == MAIN && n.id == "start")).map(|n| &n.id).collect();
    Ok(json!({ "ok": reports.iter().all(|r| r.ok), "tests": reports, "steps": loaded.bot.nodes.len(), "missed": missed }))
}

pub async fn run_all(State(app): State<App>, Editor(_): Editor, Path(bot): Path<String>) -> Result<Json<Value>> {
    let loaded = runtime::load_draft(&app, &bot)?;
    Ok(Json(all(&app, &loaded, || tables::all(&app, &bot, true)).await?))
}

pub async fn run_one(State(app): State<App>, Editor(_): Editor, Path((bot, id)): Path<(String, String)>) -> Result<Json<Value>> {
    bots::must_exist(&app, &bot)?;
    let loaded = runtime::load_draft(&app, &bot)?;
    let test = loaded.bot.tests.get(&id).ok_or_else(|| Error::missing("That test"))?;
    Ok(Json(json!(play(&app, &loaded, &id, test, tables::all(&app, &bot, true)?).await)))
}

/// The results in the form that build servers read.
pub fn junit(report: &Value) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let tests = report["tests"].as_array().cloned().unwrap_or_default();
    let failed = tests.iter().filter(|t| t["ok"] != true).count();
    let cases: String = tests
        .iter()
        .map(|t| {
            let name = esc(t["name"].as_str().filter(|n| !n.is_empty()).or(t["id"].as_str()).unwrap_or(""));
            let time = t["ms"].as_f64().unwrap_or(0.0) / 1000.0;
            let problems: Vec<String> = problems(t);
            if problems.is_empty() {
                format!("  <testcase name=\"{name}\" time=\"{time}\"/>\n")
            } else {
                format!("  <testcase name=\"{name}\" time=\"{time}\"><failure message=\"{}\">{}</failure></testcase>\n", esc(&problems[0]), esc(&problems.join("\n")))
            }
        })
        .collect();
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuite name=\"openbot\" tests=\"{}\" failures=\"{failed}\">\n{cases}</testsuite>\n", tests.len())
}

/// What went wrong in one test, a line each.
pub fn problems(test: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for (i, s) in test["steps"].as_array().into_iter().flatten().enumerate() {
        for f in s["failed"].as_array().into_iter().flatten() {
            let said = s["said"].as_str().unwrap_or("");
            let after = if said.is_empty() { "the greeting".to_string() } else { format!("\"{said}\"") };
            out.push(format!("{}. After {after}: {}", i + 1, f.as_str().unwrap_or("")));
        }
    }
    out
}
