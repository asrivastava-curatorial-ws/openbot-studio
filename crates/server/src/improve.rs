//! Making a bot better: questions it did not understand, answers people did not like, and a report on
//! which topics are easy to mix up.

use crate::app::App;
use crate::auth::{random_id, Editor};
use crate::bots::{self, Op};
use crate::db::now;
use crate::error::{Error, Result};
use crate::runtime;
use axum::extract::{Path, State};
use axum::Json;
use openbot_core::model::Kind;
use openbot_core::text::{fold, words};
use openbot_core::{detect, Bot, Engine};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{json, Value};

pub struct Trouble<'a> {
    /// `miss` for a question nothing matched, `unhelpful` for an answer someone rated down.
    pub kind: &'a str,
    pub node: &'a str,
    pub text: &'a str,
    pub lang: &'a str,
    pub best: &'a str,
    pub score: f32,
    pub answer: &'a str,
    pub session: &'a str,
}

/// Adds a question to the list, or counts it again.
pub fn miss(app: &App, bot: &str, t: Trouble) {
    let key = words(&fold(t.text)).join(" ");
    // "2" or "?" teaches nobody anything.
    if t.text.chars().filter(|c| c.is_alphabetic()).count() < 2 || t.text.chars().count() > 600 {
        return;
    }
    let saved = app.db().get().execute(
        "INSERT INTO misses (bot, kind, node, fold, text, lang, best, score, answer, created, at, session) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10, ?11)
         ON CONFLICT (bot, kind, node, fold) DO UPDATE SET count = count + 1, at = excluded.at, session = excluded.session, answer = excluded.answer",
        params![bot, t.kind, t.node, key, t.text, t.lang, t.best, f64::from(t.score), t.answer, now(), t.session],
    );
    if let Err(e) = saved {
        tracing::warn!("saving a question: {e}");
    }
}

pub async fn list(State(app): State<App>, Editor(_): Editor, Path(bot): Path<String>) -> Result<Json<Value>> {
    let db = app.db();
    let db = db.get();
    let mut q = db.prepare(
        "SELECT n, kind, node, text, lang, best, score, answer, count, at, state, session FROM misses WHERE bot = ?1 ORDER BY (state = '') DESC, count DESC, at DESC LIMIT 500",
    )?;
    let rows = q.query_map([bot], |r| {
        Ok(json!({
            "n": r.get::<_, i64>(0)?, "kind": r.get::<_, String>(1)?, "node": r.get::<_, String>(2)?, "text": r.get::<_, String>(3)?,
            "lang": r.get::<_, String>(4)?, "best": r.get::<_, String>(5)?, "score": r.get::<_, f64>(6)?, "answer": r.get::<_, String>(7)?,
            "count": r.get::<_, i64>(8)?, "at": r.get::<_, i64>(9)?, "state": r.get::<_, String>(10)?, "session": r.get::<_, String>(11)?,
        }))
    })?;
    Ok(Json(rows.collect::<rusqlite::Result<Vec<_>>>()?.into()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settle {
    ids: Vec<i64>,
    /// teach, ignore, done or open
    action: String,
    /// For teaching: the step and its topic. An empty topic makes a new one called `label`.
    #[serde(default)]
    node: String,
    #[serde(default)]
    topic: String,
    #[serde(default)]
    label: String,
}

/// Teaches the bot a question as an example of a topic, or puts it aside.
pub async fn settle(State(app): State<App>, Editor(me): Editor, Path(bot): Path<String>, Json(body): Json<Settle>) -> Result<Json<Value>> {
    let texts: Vec<String> = {
        let db = app.db();
        let db = db.get();
        let mut out = Vec::new();
        for id in &body.ids {
            out.extend(db.query_row("SELECT text FROM misses WHERE bot = ?1 AND n = ?2", params![bot, id], |r| r.get::<_, String>(0)).ok());
        }
        out
    };
    if texts.is_empty() {
        return Err(Error::missing("That question"));
    }
    let state = match body.action.as_str() {
        "teach" => {
            teach(&app, &me.name, &bot, &body, &texts)?;
            "taught"
        }
        "ignore" => "ignored",
        "done" => "done",
        _ => "",
    };
    let db = app.db();
    let db = db.get();
    for id in &body.ids {
        db.execute("UPDATE misses SET state = ?1 WHERE bot = ?2 AND n = ?3", params![state, bot, id])?;
    }
    Ok(Json(json!({ "ok": true })))
}

fn teach(app: &App, who: &str, id: &str, body: &Settle, texts: &[String]) -> Result<()> {
    let bot: Bot = serde_json::from_value(bots::load(app, id)?.1)?;
    let Some(Kind::Route(r)) = bot.nodes.get(&body.node).map(|n| &n.kind) else { return Err(Error::missing("That step")) };
    let path = |more: &[&str]| ["nodes", &body.node, "data", "intents"].iter().chain(more).map(|s| s.to_string()).collect();
    let op = match r.intents.iter().position(|i| i.id == body.topic) {
        Some(at) => {
            let mut phrases = r.intents[at].phrases.clone();
            phrases.retain(|p| !p.trim().is_empty());
            phrases.extend(texts.iter().filter(|t| !r.intents[at].phrases.contains(t)).cloned());
            Op { path: path(&[&at.to_string(), "phrases"]), value: Some(phrases.into()) }
        }
        None => {
            let label = if body.label.trim().is_empty() { texts[0].clone() } else { body.label.trim().to_string() };
            let mut all = serde_json::to_value(&r.intents)?;
            if let Some(a) = all.as_array_mut() {
                a.push(json!({ "id": format!("t{}", &random_id()[..6]), "label": label, "phrases": texts }));
            }
            Op { path: path(&[]), value: Some(all) }
        }
    };
    bots::change(app, who, id, &[op], "")?;
    Ok(())
}

const MOST: usize = 500;

/// Tests every example phrase against all the others, as if the bot had never seen it.
pub fn understanding(engine: &Engine, bot: &Bot) -> Value {
    let ours: Vec<&str> = bot.languages.iter().map(String::as_str).collect();
    let mut out = Vec::new();
    let mut budget = MOST;
    for node in bot.nodes.values() {
        let Kind::Route(r) = &node.kind else { continue };
        let all: Vec<Vec<String>> = r.intents.iter().map(|i| i.phrases.iter().filter(|p| !p.trim().is_empty()).cloned().collect()).collect();
        let total: usize = all.iter().map(Vec::len).sum();
        let (mut right, mut unsure, mut tests, mut mixed) = (0, 0, Vec::new(), vec![vec![0u32; all.len() + 1]; all.len()]);
        for (t, phrases) in all.iter().enumerate() {
            for (n, phrase) in phrases.iter().enumerate() {
                if budget == 0 {
                    break;
                }
                budget -= 1;
                let mut others = all.clone();
                others[t].remove(n);
                let refs: Vec<&[String]> = others.iter().map(Vec::as_slice).collect();
                let lang = detect::language(phrase, &ours, &bot.default_language, engine.packs).unwrap_or(&bot.default_language);
                let scores = engine.rank(lang, phrase, &refs);
                let best = scores.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1));
                let got = best.filter(|(_, s)| **s >= r.threshold as f32).map(|(i, _)| i);
                let score = best.map_or(0.0, |x| *x.1);
                mixed[t][got.unwrap_or(all.len())] += 1;
                match got {
                    Some(g) if g == t => right += 1,
                    // A topic's only phrase in a language has nothing to be compared with.
                    None => unsure += 1,
                    _ => {}
                }
                if got != Some(t) {
                    tests.push(json!({ "text": phrase, "topic": t, "got": got, "score": (score * 100.0).round() / 100.0, "own": (scores.get(t).copied().unwrap_or(0.0) * 100.0).round() / 100.0 }));
                }
            }
        }
        // Phrases that stand under two topics can never be told apart.
        let mut twice = Vec::new();
        for (a, first) in all.iter().enumerate() {
            for (b, second) in all.iter().enumerate().skip(a + 1) {
                twice.extend(first.iter().filter(|p| second.iter().any(|q| fold(p) == fold(q))).map(|p| json!({ "text": p, "topics": [a, b] })));
            }
        }
        let thin: Vec<usize> = all.iter().enumerate().filter(|(_, p)| p.len() < 5).map(|(i, _)| i).collect();
        let tested: u32 = mixed.iter().flatten().sum();
        out.push(json!({
            "node": node.id, "topics": r.intents.iter().map(|i| json!({ "id": i.id, "label": i.label, "phrases": i.phrases.len() })).collect::<Vec<_>>(),
            "phrases": total, "tested": tested, "right": right, "unsure": unsure, "wrong": tested - right - unsure,
            "mixed": mixed, "problems": tests, "twice": twice, "thin": thin,
        }));
    }
    out.into()
}

pub async fn report(State(app): State<App>, Editor(_): Editor, Path(id): Path<String>) -> Result<Json<Value>> {
    let loaded = runtime::load_draft(&app, &id)?;
    let packs = app.packs();
    let meaning = app.meaning.view(&app, &loaded.bot);
    let out = tokio::task::spawn_blocking(move || {
        if let Some(m) = &meaning {
            m.prepare(&loaded.bot);
        }
        let engine = Engine { meaning: meaning.as_deref().map(|m| m as _), ..Engine::new(&loaded.bot, &packs, runtime::clock(&loaded.bot)) };
        understanding(&engine, &loaded.bot)
    })
    .await?;
    Ok(Json(out))
}

/// How a sentence would be understood, for trying things out.
pub async fn try_out(State(app): State<App>, Editor(_): Editor, Path(id): Path<String>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let loaded = runtime::load_draft(&app, &id)?;
    let text = body["text"].as_str().unwrap_or("").to_string();
    let Some(Kind::Route(r)) = loaded.bot.nodes.get(body["node"].as_str().unwrap_or("")).map(|n| n.kind.clone()) else { return Err(Error::missing("That step")) };
    let packs = app.packs();
    let meaning = app.meaning.view(&app, &loaded.bot);
    let out = tokio::task::spawn_blocking(move || {
        let ours: Vec<&str> = loaded.bot.languages.iter().map(String::as_str).collect();
        let lang = detect::language(&text, &ours, &loaded.bot.default_language, &packs).unwrap_or(&loaded.bot.default_language).to_string();
        let engine = Engine { meaning: meaning.as_deref().map(|m| m as _), ..Engine::new(&loaded.bot, &packs, runtime::clock(&loaded.bot)) };
        let topics: Vec<&[String]> = r.intents.iter().map(|i| i.phrases.as_slice()).collect();
        let mut scores: Vec<Value> = r.intents.iter().zip(engine.rank(&lang, &text, &topics)).map(|(i, s)| json!({ "id": i.id, "label": i.label, "score": s })).collect();
        scores.sort_by(|a, b| b["score"].as_f64().unwrap_or(0.0).total_cmp(&a["score"].as_f64().unwrap_or(0.0)));
        json!({ "lang": lang, "threshold": r.threshold, "topics": scores })
    })
    .await?;
    Ok(Json(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use openbot_core::Packs;

    #[test]
    fn the_report_finds_confusing_topics() {
        let bot: Bot = serde_json::from_value(json!({
            "id": "b", "name": "B", "languages": ["en"], "nodes": {
                "start": { "id": "start", "type": "start" },
                "t": { "id": "t", "type": "route", "data": { "intents": [
                    { "id": "price", "label": "Price", "phrases": ["how much is a ticket", "what does a ticket cost", "ticket price", "price of a ticket for a child"] },
                    { "id": "buy", "label": "Buy", "phrases": ["what does the ticket cost", "ticket price", "I want to buy a souvenir"] },
                ] } }
            }
        }))
        .unwrap();
        let packs = Packs::default();
        let r = understanding(&Engine::new(&bot, &packs, runtime::clock(&bot)), &bot);
        let r = &r[0];
        assert_eq!((r["phrases"].as_u64(), r["tested"].as_u64()), (Some(7), Some(7)));
        assert_eq!(r["twice"], json!([{ "text": "ticket price", "topics": [0, 1] }]));
        assert!(r["problems"].as_array().unwrap().iter().any(|p| p["text"] == "what does the ticket cost" && p["got"] == 0), "{r:#}");
        assert_eq!(r["thin"], json!([0, 1]));
    }
}
