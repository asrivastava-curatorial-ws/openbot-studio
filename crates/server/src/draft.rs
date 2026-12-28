//! Help with writing: an agent from a description in plain words, and clearer instructions.

use crate::app::App;
use crate::auth::Editor;
use crate::effects::{ask_form, ask_once};
use crate::error::{Error, Result};
use crate::{runtime, tables};
use axum::extract::{Path, State};
use axum::Json;
use openbot_core::engine::{clip, Turn};
use openbot_core::expr::to_text;
use openbot_core::Bot;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
pub struct Wish {
    wish: String,
}

const KINDS: [&str; 9] = ["text", "long", "number", "date", "time", "yesno", "email", "choice", "list"];

/// Everything an agent of this bot could use: how it is called in the file, and what it is for.
fn offers(app: &App, id: &str, bot: &Bot) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let line = |name: &str, about: &str| clip(format!("{}: {}", name.trim(), about.trim()).trim_end_matches([':', ' ']), 200);
    out.extend(bot.tools.iter().map(|(i, t)| (format!("tool:{i}"), line(&t.name, &t.about))));
    out.extend(
        bot.flows.iter().filter(|(i, _)| *i != openbot_core::model::MAIN).map(|(i, f)| (format!("flow:{i}"), line(&format!("the flow \"{}\"", f.name), &f.about))),
    );
    for t in tables::all(app, id, false).unwrap_or_default() {
        let columns: Vec<&str> = t.columns.iter().map(|c| c.name.as_str()).collect();
        out.push((format!("table:{}", t.id), format!("the table \"{}\" with the columns {}", t.name, columns.join(", "))));
    }
    out.extend(bot.agents.iter().map(|(i, a)| (format!("ask:{i}"), line(&format!("the agent \"{}\"", a.name), &a.about))));
    out.push(("person".into(), "calls a member of staff into the conversation".into()));
    out.push(("memory".into(), "remembers things about the visitor for the next visit".into()));
    out
}

/// Ready-made tools that aren't in the bot yet.
fn services(bot: &Bot) -> Vec<(String, String, Value)> {
    let all: Vec<Value> = serde_json::from_str(include_str!("../services.json")).unwrap_or_default();
    let mut out = Vec::new();
    for s in &all {
        for t in s["tools"].as_array().into_iter().flatten() {
            let (name, url) = (to_text(&t["tool"]["name"]), to_text(&t["tool"]["url"]));
            if !bot.tools.values().any(|x| x.url == url && x.name == name) {
                out.push((
                    format!("service:{}/{}", to_text(&s["id"]), to_text(&t["id"])),
                    format!("{}: {}", to_text(&s["name"]), to_text(&t["tool"]["about"])),
                    json!({ "service": s["id"], "id": t["id"], "tool": t["tool"] }),
                ));
            }
        }
    }
    out
}

fn variable(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        if openbot_core::expr::is_name_char(c) {
            out.push(c);
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    let out = out.trim_matches('_').to_string();
    if out.starts_with(|c: char| c.is_ascii_digit()) {
        format!("_{out}")
    } else {
        out
    }
}

/// What the model wrote, as an agent that fits this bot.
fn build(wrote: &Value, wish: &str, lang: &str, known: &[(String, String)]) -> Value {
    let text = |v: &Value, most: usize| clip(to_text(v).trim(), most);
    let texts =
        |v: &Value| -> Vec<Value> { v.as_array().into_iter().flatten().map(|t| to_text(t).trim().to_string()).filter(|t| !t.is_empty()).map(Value::from).collect() };
    let results: Vec<Value> = wrote["find_out"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let kind = to_text(&r["kind"]);
            let mut out = json!({ "name": variable(&to_text(&r["name"])), "about": text(&r["about"], 200), "kind": if kind == "text" { "" } else { &kind }, "needed": r["needed"] == true });
            if kind == "choice" {
                out["options"] = texts(&r["options"]).into();
            }
            out
        })
        .filter(|r| r["name"] != "")
        .collect();
    let exits: Vec<Value> = wrote["endings"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, e)| json!({ "id": format!("e{}", i + 1), "name": text(&e["name"], 60), "about": text(&e["when"], 300) }))
        .filter(|e| e["name"] != "")
        .collect();
    let mut uses: Vec<Value> = Vec::new();
    for u in wrote["uses"].as_array().into_iter().flatten() {
        let id = to_text(&u["id"]);
        if !known.iter().any(|(k, _)| *k == id) || uses.iter().any(|x| x["id"] == id.as_str()) {
            continue;
        }
        let ask = Some(to_text(&u["agrees"])).filter(|a| a == "visitor" || a == "staff").unwrap_or_default();
        let mut one = json!({ "id": id, "ask": ask });
        if id.starts_with("table:") {
            let may: Vec<Value> = texts(&u["may"]).into_iter().filter(|m| ["find", "add", "change", "remove"].iter().any(|x| m == x)).collect();
            one["may"] = if may.is_empty() { json!(["find"]) } else { may.into() };
        }
        uses.push(one);
    }
    let talk = wrote["style"] != "text";
    json!({
        "name": Some(text(&wrote["name"], 40)).filter(|n| !n.is_empty()).unwrap_or_else(|| clip(wish, 40)),
        "icon": Some(text(&wrote["icon"], 8)).filter(|i| !i.is_empty() && !i.contains(|c: char| c.is_alphanumeric() || c.is_ascii() || c == '…')).unwrap_or_else(|| "🧭".into()),
        "about": text(&wrote["about"], 300), "instructions": Some(text(&wrote["instructions"], 8000)).filter(|i| !i.is_empty()).unwrap_or_else(|| wish.into()),
        "rules": texts(&wrote["rules"]), "documents": match wrote["documents"].as_str() { Some("never") => "", Some("tool") => "tool", _ => "first" },
        "style": if talk { "talk" } else { "text" }, "results": results, "exits": exits, "uses": uses,
        "greeting": { lang: text(&wrote["greeting"], 500) }, "suggest": texts(&wrote["suggestions"]).into_iter().take(4).map(|t| json!({ lang: t })).collect::<Vec<_>>(),
    })
}

/// Writes an agent from what someone wishes for. The author sees it in the editor and changes what they like.
pub async fn agent(State(app): State<App>, Editor(_): Editor, Path(id): Path<String>, Json(b): Json<Wish>) -> Result<Json<Value>> {
    let wish = clip(b.wish.trim(), 6000);
    if wish.is_empty() {
        return Err(Error::bad("Say what the agent should do."));
    }
    let loaded = runtime::load_draft(&app, &id)?;
    let bot = &loaded.bot;
    let (have, ready) = (offers(&app, &id, bot), services(bot));
    if app.chat_connection().await.is_none() {
        // The studio takes its closest starting point instead.
        return Ok(Json(json!({ "agent": null, "offers": [] })));
    }
    let every: Vec<&str> = have.iter().map(|h| h.0.as_str()).chain(ready.iter().map(|r| r.0.as_str())).collect();
    let packs = app.packs();
    let language = &packs.get(&bot.default_language).name;
    let schema = json!({
        "type": "object",
        "properties": {
            "name": { "type": "string", "description": "Two or three words, such as Booking clerk" },
            "icon": { "type": "string", "description": "One emoji" },
            "about": { "type": "string", "description": "One sentence: what it is good at" },
            "instructions": { "type": "string", "description": "Its job, step by step, spoken to it as you would to a new colleague: what to do, in which order, what to do when something is missing or fails, and when it is done. 60 to 250 words." },
            "rules": { "type": "array", "items": { "type": "string" }, "description": "Two to six short rules about what it always or never does" },
            "style": { "type": "string", "enum": ["talk", "text"], "description": "talk: it speaks with visitors in a few plain sentences. text: it writes longer texts or works alone" },
            "documents": { "type": "string", "enum": ["first", "tool", "never"], "description": "Whether it looks into the bot's documents before every answer, only when it wants to, or never" },
            "find_out": { "type": "array", "description": "Only what it has to ask people for or read out of a text, as fields. Often empty.", "items": { "type": "object", "properties": { "name": { "type": "string", "description": "A short name in English, with _ between words" }, "about": { "type": "string" }, "kind": { "type": "string", "enum": KINDS }, "options": { "type": "array", "items": { "type": "string" }, "description": "For choice" }, "needed": { "type": "boolean" } }, "required": ["name", "about", "kind", "needed"] } },
            "endings": { "type": "array", "description": "Only when what happens next depends on how it ended, such as Booked and Cancelled. Often empty.", "items": { "type": "object", "properties": { "name": { "type": "string" }, "when": { "type": "string" } }, "required": ["name", "when"] } },
            "uses": { "type": "array", "description": "Only what the job really needs", "items": { "type": "object", "properties": { "id": { "type": "string", "enum": every }, "agrees": { "type": "string", "enum": ["nobody", "visitor", "staff"], "description": "Who has to agree before it is used. visitor or staff for anything that can't be undone, costs money or writes to someone" }, "may": { "type": "array", "items": { "type": "string", "enum": ["find", "add", "change", "remove"] }, "description": "For tables" } }, "required": ["id"] } },
            "greeting": { "type": "string", "description": "What it says first to a visitor. Empty when it works alone" },
            "suggestions": { "type": "array", "items": { "type": "string" }, "description": "Up to four things a visitor might say to it" },
        },
        "required": ["name", "icon", "about", "instructions", "rules", "style", "documents", "uses"],
    });
    let list = |all: &mut dyn Iterator<Item = (&String, &String)>| all.map(|(id, about)| format!("- {id} ({about})")).collect::<Vec<_>>().join("\n");
    let system = format!(
        "You set up AI agents for the bot \"{}\"{}. Someone describes in plain words what an agent should do, and you write its setup.\n\nWrite the greeting and the suggestions in {language}. Write everything else in the language of the description. Don't invent facts, prices, names or addresses; where the description leaves something open, tell the agent to ask.\n\nIt can use these, which are there already:\n{}\n\nAnd these ready-made ones, which would be added. Prefer what is there already, and take none unless the job calls for it:\n{}",
        bot.name,
        if bot.description.trim().is_empty() { String::new() } else { format!(" ({})", bot.description.trim()) },
        list(&mut have.iter().map(|h| (&h.0, &h.1))),
        list(&mut ready.iter().map(|r| (&r.0, &r.1))),
    );
    let wrote = ask_form(&app, &system, &wish, &schema, 3000).await?;
    let more: Vec<&Value> = wrote["uses"].as_array().into_iter().flatten().filter_map(|u| ready.iter().find(|r| u["id"] == r.0.as_str())).map(|r| &r.2).collect();
    Ok(Json(json!({ "agent": build(&wrote, &wish, &bot.default_language, &have), "offers": more })))
}

#[derive(Deserialize)]
pub struct Prompt {
    text: String,
    #[serde(default)]
    wish: String,
    /// What the instructions are for.
    #[serde(default)]
    about: String,
}

/// Rewrites instructions, or writes them from a wish.
pub async fn prompt(State(app): State<App>, Editor(_): Editor, Path(id): Path<String>, Json(b): Json<Prompt>) -> Result<Json<Value>> {
    let loaded = runtime::load_draft(&app, &id)?;
    let system = format!(
        "You write instructions for AI agents. These are for \"{}\", part of the bot \"{}\". Good instructions are spoken to the agent as to a new colleague. They say what to do and in which order, what to do when something is missing or fails, and when it is done. They use plain words, short sentences and lists where these help. They don't repeat themselves and add nothing that wasn't asked for.\n\nKeep the language they are written in. Keep every fact, number, name, address and everything between {{{{ and }}}} exactly as it is. Reply with the instructions alone, without quotes, headings such as \"Instructions\", or remarks.",
        b.about, loaded.bot.name
    );
    let (text, wish) = (clip(b.text.trim(), 20_000), clip(b.wish.trim(), 4000));
    let ask = match (text.is_empty(), wish.is_empty()) {
        (true, true) => return Err(Error::bad("Write what you would like first.")),
        (true, false) => format!("Write instructions for this:\n{wish}"),
        (false, true) => format!("Make these instructions clearer and more complete, without changing what they ask for:\n\n{text}"),
        (false, false) => format!("Change these instructions as follows: {wish}\n\nThe instructions:\n{text}"),
    };
    let messages = vec![Turn::new("system", &system), Turn::new("user", &ask)];
    let said = ask_once(&app, &id, messages, 0.3, 4000).await?;
    let said = said.trim();
    // Some models put everything into a fence all the same.
    let inner = said.strip_prefix("```").and_then(|s| s.strip_suffix("```")).and_then(|s| s.split_once('\n')).map_or(said, |(_, s)| s);
    if inner.trim().is_empty() {
        return Err(Error::bad("The language model wrote nothing."));
    }
    Ok(Json(json!({ "text": inner.trim() })))
}

/// An agent's tools under the names that its model knows them by, for saved tests.
pub async fn offered(State(app): State<App>, Editor(_): Editor, Path((id, agent)): Path<(String, String)>) -> Result<Json<Value>> {
    let loaded = runtime::load_draft(&app, &id)?;
    let gear = runtime::Gear::of(&app, &loaded).await;
    let all = gear.engine(&loaded.bot).offered(&agent);
    Ok(Json(all.into_iter().map(|(spec, label)| json!({ "name": spec.name, "label": label, "about": spec.about, "schema": spec.schema })).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use openbot_core::model::Agent;

    #[test]
    fn drafts_become_agents() {
        let known = vec![("table:t1".to_string(), String::new()), ("person".to_string(), String::new())];
        let wrote = json!({
            "name": "Tour clerk", "icon": "abc", "about": "Books tours", "instructions": "Book.", "rules": ["Be brief", " "], "style": "talk", "documents": "never",
            "find_out": [{ "name": "group size!", "about": "How many", "kind": "number", "needed": true }, { "name": "2nd day", "about": "", "kind": "choice", "options": ["a", ""], "needed": false }, { "name": "??", "about": "", "kind": "text", "needed": true }],
            "endings": [{ "name": "Booked", "when": "All is agreed" }],
            "uses": [{ "id": "table:t1", "agrees": "visitor", "may": ["add", "drop"] }, { "id": "table:t1" }, { "id": "tool:gone" }, { "id": "person", "agrees": "nobody" }],
            "greeting": "Hello!", "suggestions": ["a", "b", "c", "d", "e"],
        });
        let v = build(&wrote, "wish", "en", &known);
        let a: Agent = serde_json::from_value(v).unwrap();
        assert_eq!((a.icon.as_str(), a.documents.as_str(), a.rules.len(), a.suggest.len()), ("🧭", "", 1, 4));
        assert_eq!(a.results.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["group_size", "_2nd_day"]);
        assert_eq!((a.results[1].options.clone(), a.exits[0].id.as_str()), (vec!["a".to_string()], "e1"));
        assert_eq!(a.uses.iter().map(|u| (u.id.as_str(), u.ask.as_str(), u.may.len())).collect::<Vec<_>>(), [("table:t1", "visitor", 1), ("person", "", 0)]);
        let empty: Agent = serde_json::from_value(build(&json!({}), "Sort the letters", "en", &known)).unwrap();
        assert_eq!((empty.name.as_str(), empty.instructions.as_str()), ("Sort the letters", "Sort the letters"));
    }
}
