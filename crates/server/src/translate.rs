//! Translating: live, for visitors whose language a bot was not written in, and for authors. Every
//! result is kept, so nothing is translated twice, and people can correct it.

use crate::api::{self, Files};
use crate::app::App;
use crate::auth::Editor;
use crate::bots::{self, Op};
use crate::db::now;
use crate::effects::ask_once;
use crate::error::{Error, Result};
use crate::settings::Connection;
use axum::extract::{Path, Query, State};
use axum::Json;
use openbot_core::engine::{clip, Turn};
use openbot_core::expr::{list, to_text};
use openbot_core::model::Bot;
use openbot_core::{Event, Session};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};

/// What translates: a service, or else the language model.
enum With {
    Service(Connection),
    Model,
}

async fn with(app: &App) -> Result<With> {
    let s = app.settings();
    let none = || Error::bad("Translating needs a language model or a translation service. Add one in Settings, AI model or Translation.");
    if s.translator == "off" {
        return Err(Error::bad("Live translation is switched off in Settings."));
    }
    let translates = |c: &&Connection| c.enabled && app.api(&c.api).is_ok_and(|d| d.kind == "translate");
    let own = s.connection(&s.translator).filter(|c| translates(c));
    if let Some(c) = own.or_else(|| s.connections.iter().find(|c| translates(c))) {
        return Ok(With::Service(c.clone()));
    }
    app.chat_connection().await.map(|_| With::Model).ok_or_else(none)
}

fn key(text: &str) -> String {
    use sha2::{Digest, Sha256};
    crate::auth::hex(&Sha256::digest(text)[..16])
}

/// Translates one text. Nothing to say stays as it is.
pub async fn one(app: &App, from: &str, to: &str, text: &str) -> Result<String> {
    Ok(many(app, from, to, vec![text.to_string()]).await?.pop().unwrap_or_default())
}

pub async fn many(app: &App, from: &str, to: &str, texts: Vec<String>) -> Result<Vec<String>> {
    let idle = |t: &str| from == to || !t.chars().any(char::is_alphabetic);
    let mut out: Vec<Option<String>> = {
        let db = app.db();
        let db = db.get();
        let mut q = db.prepare_cached("SELECT result FROM memory WHERE src = ?1 AND dst = ?2 AND hash = ?3")?;
        let known = |t: &String| if idle(t) { Ok(Some(t.clone())) } else { q.query_row(params![from, to, key(t.trim())], |r| r.get(0)).optional() };
        texts.iter().map(known).collect::<rusqlite::Result<_>>()?
    };
    let mut left: Vec<usize> = (0..texts.len()).filter(|i| out[*i].is_none()).collect();
    left.dedup_by_key(|i| texts[*i].clone());
    if !left.is_empty() {
        let with = with(app).await?;
        for part in left.chunks(24) {
            let group: Vec<&str> = part.iter().map(|i| texts[*i].trim()).collect();
            let done = match &with {
                With::Service(c) => service(app, c, from, to, &group).await?,
                With::Model => model(app, from, to, &group).await?,
            };
            let db = app.db();
            let db = db.get();
            for (i, result) in part.iter().zip(done) {
                if result.trim().is_empty() {
                    continue;
                }
                db.execute(
                    "INSERT OR IGNORE INTO memory (src, dst, hash, text, result, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![from, to, key(texts[*i].trim()), texts[*i].trim(), result, now()],
                )?;
                out[*i] = Some(result);
            }
        }
        // The same text more than once.
        for i in 0..texts.len() {
            if out[i].is_none() {
                out[i] = texts.iter().position(|t| *t == texts[i]).and_then(|j| out[j].clone());
            }
        }
    }
    Ok(out.into_iter().zip(texts).map(|(o, t)| o.unwrap_or(t)).collect())
}

async fn service(app: &App, conn: &Connection, from: &str, to: &str, texts: &[&str]) -> Result<Vec<String>> {
    let def = app.api(&conn.api)?;
    let mut vars = api::values(app, &def, conn).await;
    vars.insert("from".into(), from.into());
    vars.insert("to".into(), to.into());
    vars.insert("texts".into(), json!(texts));
    if def.calls.contains_key("token") {
        vars = crate::channels::with_token(app, conn, &def, vars).await?;
    }
    let call = def.call("translate")?;
    let reply = api::call(app, call, &vars, Files::new()).await.map_err(|e| Error { text: api::mask(&e.text, &def, &vars), ..e })?;
    let results: Vec<String> = list(&api::pick(call, "texts", &vars, "response", &reply)).iter().map(to_text).collect();
    if results.len() != texts.len() {
        return Err(Error::bad(format!("{} returned {} translations for {} texts.", conn.name, results.len(), texts.len())));
    }
    Ok(results)
}

fn full_name(app: &App, code: &str) -> String {
    let packs = app.packs();
    packs.find(code).map_or_else(|| code.to_string(), |p| p.name.clone())
}

async fn model(app: &App, from: &str, to: &str, texts: &[&str]) -> Result<Vec<String>> {
    let (from, to) = (full_name(app, from), full_name(app, to));
    let rules = format!(
        "Translate from {from} into {to}. Keep it natural for spoken conversation. Copy names, numbers, web addresses and anything inside {{{{double braces}}}} unchanged."
    );
    if texts.len() > 1 {
        let system = format!("{rules} The user sends a JSON list of texts. Reply with a JSON list of their translations, in the same order, and nothing else.");
        let size = texts.iter().map(|t| t.chars().count()).sum::<usize>() as u32;
        let messages = vec![Turn::new("system", &system), Turn::new("user", &json!(texts).to_string())];
        // What goes wrong with the list may still go right text by text.
        let reply = ask_once(app, "", messages, 0.1, (size * 3 + 200).min(8000)).await.unwrap_or_default();
        let found: Option<Vec<String>> = reply.find('[').zip(reply.rfind(']')).and_then(|(a, b)| serde_json::from_str(reply.get(a..=b)?).ok());
        if let Some(all) = found.filter(|f| f.len() == texts.len()) {
            return Ok(all);
        }
    }
    let mut out = Vec::new();
    for t in texts {
        let messages = vec![Turn::new("system", &format!("{rules} Reply with the translation only.")), Turn::new("user", t)];
        let reply = ask_once(app, "", messages, 0.1, (t.chars().count() as u32 * 3 + 100).min(8000)).await?;
        let quoted = reply.trim().strip_prefix('"').and_then(|r| r.strip_suffix('"')).filter(|_| !t.trim().starts_with('"'));
        out.push(quoted.unwrap_or(reply.trim()).to_string());
    }
    Ok(out)
}

/// What the flow says, in the visitor's language. The original when that fails.
pub async fn back(app: &App, s: &Session, text: &str) -> String {
    one(app, &s.lang, &s.speaks, text).await.unwrap_or_else(|_| text.into())
}

/// Translates what an event shows. Returns the original of a message, for staff to read.
pub async fn event(app: &App, s: &Session, event: &mut Event) -> Option<String> {
    let mut slots: Vec<(String, &mut String)> = Vec::new();
    let mut original = None;
    let from = |lang: &str| if lang.is_empty() { s.lang.clone() } else { lang.to_string() };
    match event {
        Event::Message(m) => {
            // The model already answers in the visitor's language.
            if from(&m.lang) != s.speaks {
                original = Some(m.text.clone());
                let lang = from(&m.lang);
                m.lang.clone_from(&s.speaks);
                slots.push((lang.clone(), &mut m.text));
                slots.push((lang.clone(), &mut m.alt));
                slots.extend(m.links.iter_mut().map(|l| (lang.clone(), &mut l.label)));
            }
        }
        Event::Wait(w) => {
            let lang = from(&w.lang);
            slots.extend(w.suggest.iter_mut().map(|t| (lang.clone(), t)));
            for c in &mut w.choices {
                let lang = from(&c.lang);
                slots.push((lang.clone(), &mut c.label));
                slots.push((lang, &mut c.note));
            }
        }
        _ => {}
    }
    slots.retain(|(lang, text)| *lang != s.speaks && !text.trim().is_empty());
    let mut langs: Vec<String> = slots.iter().map(|x| x.0.clone()).collect();
    langs.sort();
    langs.dedup();
    for lang in langs {
        let mine: Vec<String> = slots.iter().filter(|x| x.0 == lang).map(|x| x.1.clone()).collect();
        match many(app, &lang, &s.speaks, mine).await {
            Ok(done) => slots.iter_mut().filter(|x| x.0 == lang).zip(done).for_each(|(slot, new)| *slot.1 = new),
            Err(e) => tracing::warn!("translating a reply: {e}"),
        }
    }
    original.filter(|o| !o.trim().is_empty())
}

// ---- For authors -------------------------------------------------------------------------------

/// Finds a bot's texts that exist in its default language but not in `lang`. Phrases that topics
/// listen for are left out: those are lists of what people say, not texts to be translated.
pub fn gaps(v: &Value, path: &mut Vec<String>, bot: &Bot, lang: &str, out: &mut Vec<(Vec<String>, String)>) {
    let walk = |k: String, v: &Value, path: &mut Vec<String>, out: &mut Vec<_>| {
        path.push(k);
        gaps(v, path, bot, lang, out);
        path.pop();
    };
    match v {
        Value::Object(m) => {
            let localised = !m.is_empty() && m.iter().all(|(k, v)| v.is_string() && bot.languages.contains(k));
            if localised {
                let filled = |k: &str| m.get(k).and_then(Value::as_str).filter(|t| !t.trim().is_empty());
                if let (Some(text), None) = (filled(&bot.default_language), filled(lang)) {
                    out.push((path.clone(), text.to_string()));
                }
            } else {
                m.iter().for_each(|(k, v)| walk(k.clone(), v, path, out));
            }
        }
        Value::Array(a) => a.iter().enumerate().for_each(|(i, v)| walk(i.to_string(), v, path, out)),
        _ => {}
    }
}

/// Swaps `{{…}}` for marks that translators leave alone.
fn shield(text: &str) -> (String, Vec<String>) {
    let mut out = String::new();
    let mut kept = Vec::new();
    let mut rest = text;
    while let Some(a) = rest.find("{{") {
        let Some(b) = rest[a..].find("}}") else { break };
        out.push_str(&rest[..a]);
        out.push_str(&format!("[[{}]]", kept.len() + 1));
        kept.push(rest[a..a + b + 2].to_string());
        rest = &rest[a + b + 2..];
    }
    out.push_str(rest);
    (out, kept)
}

fn unshield(text: &str, kept: &[String]) -> Option<String> {
    let mut out = text.to_string();
    for (i, k) in kept.iter().enumerate() {
        let mark = format!("[[{}]]", i + 1);
        let loose = [mark.clone(), format!("[[ {} ]]", i + 1), format!("[ [{}] ]", i + 1), format!("[{}]", i + 1)].into_iter().find(|m| out.contains(m.as_str()))?;
        out = out.replacen(&loose, k, 1);
    }
    Some(out)
}

/// Translates a bot's missing texts. Returns changes for the author to look over.
pub async fn fill(State(app): State<App>, Editor(_): Editor, Path(id): Path<String>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let bot: Bot = serde_json::from_value(bots::load(&app, &id)?.1)?;
    let lang = body["lang"].as_str().unwrap_or("").to_string();
    if !bot.languages.contains(&lang) || lang == bot.default_language {
        return Err(Error::bad("Choose one of the bot's other languages."));
    }
    let doc = serde_json::to_value(&bot)?;
    let mut missing = Vec::new();
    for part in ["nodes", "look", "entities"] {
        gaps(&doc[part], &mut vec![part.into()], &bot, &lang, &mut missing);
    }
    missing.truncate(400);
    let shielded: Vec<(String, Vec<String>)> = missing.iter().map(|m| shield(&m.1)).collect();
    let mut ops = Vec::new();
    let mut lost = 0;
    let done = many(&app, &bot.default_language, &lang, shielded.iter().map(|s| s.0.clone()).collect()).await?;
    for ((mut path, text), ((_, kept), new)) in missing.into_iter().zip(shielded.iter().zip(done)) {
        match unshield(&new, kept) {
            Some(new) if new.trim() != text.trim() || !text.chars().any(char::is_alphabetic) => {
                path.push(lang.clone());
                ops.push(Op { path, value: Some(new.into()) });
            }
            _ => lost += 1,
        }
    }
    Ok(Json(json!({ "ops": ops, "failed": lost })))
}

#[derive(Deserialize)]
pub struct Look {
    #[serde(default)]
    q: String,
}

/// Translations made so far, the newest first.
pub async fn memory(State(app): State<App>, Editor(_): Editor, Query(q): Query<Look>) -> Result<Json<Value>> {
    let db = app.db();
    let db = db.get();
    let like = format!("%{}%", q.q.trim().replace(['%', '_'], ""));
    let mut q = db.prepare("SELECT src, dst, hash, text, result, fixed, at FROM memory WHERE ?1 = '%%' OR text LIKE ?1 OR result LIKE ?1 ORDER BY at DESC LIMIT 300")?;
    let rows = q.query_map([like], |r| {
        Ok(json!({
            "from": r.get::<_, String>(0)?, "to": r.get::<_, String>(1)?, "id": r.get::<_, String>(2)?, "text": r.get::<_, String>(3)?,
            "result": r.get::<_, String>(4)?, "fixed": r.get::<_, bool>(5)?, "at": r.get::<_, i64>(6)?,
        }))
    })?;
    Ok(Json(rows.collect::<rusqlite::Result<Vec<_>>>()?.into()))
}

#[derive(Deserialize)]
pub struct Fix {
    from: String,
    to: String,
    id: String,
    /// The better translation. Empty forgets this one.
    result: String,
}

pub async fn correct(State(app): State<App>, Editor(me): Editor, Json(body): Json<Fix>) -> Result<Json<Value>> {
    let db = app.db();
    let n = if body.result.trim().is_empty() {
        db.get().execute("DELETE FROM memory WHERE src = ?1 AND dst = ?2 AND hash = ?3", params![body.from, body.to, body.id])?
    } else {
        let sql = "UPDATE memory SET result = ?1, fixed = 1, at = ?2 WHERE src = ?3 AND dst = ?4 AND hash = ?5";
        db.get().execute(sql, params![body.result.trim(), now(), body.from, body.to, body.id])?
    };
    if n == 0 {
        return Err(Error::missing("That translation"));
    }
    db.log(&me.name, "corrected a translation", &clip(&body.result, 80));
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_translations_are_found() {
        let bot = Bot { languages: vec!["en".into(), "kn".into()], ..Default::default() };
        let doc = json!({ "a": { "data": { "text": { "en": "Hello", "kn": "" }, "choices": [{ "label": { "en": "Yes", "kn": "ಹೌದು" } }] } } });
        let mut out = vec![];
        gaps(&doc, &mut vec![], &bot, "kn", &mut out);
        assert_eq!(out, [(vec!["a".into(), "data".into(), "text".into()], "Hello".to_string())]);
    }

    #[test]
    fn values_come_through_translation() {
        let (text, kept) = shield("Hello {{name}}, it is {{today()}}.");
        assert_eq!(text, "Hello [[1]], it is [[2]].");
        assert_eq!(unshield("[[2]] है, नमस्ते [ [1] ]!", &kept).as_deref(), Some("{{today()}} है, नमस्ते {{name}}!"));
        assert_eq!(unshield("नमस्ते", &kept), None);
    }
}
