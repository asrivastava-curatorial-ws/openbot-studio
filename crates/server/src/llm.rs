//! Asking language models: streaming, tools, pictures and structured answers, whatever the server. How each
//! kind of server wants to be asked is written in its API definition, which can be edited.
//!
//! Models and servers that know nothing of tools get them described in words, and answer with JSON.

use crate::api::{self, read, ApiDef, Call, Files, Vars};
use crate::app::App;
use crate::error::{Error, Result};
use crate::settings::Connection;
use axum::http::StatusCode;
use futures_util::StreamExt;
use openbot_core::engine::{clip, Cut, Reply, ToolCall, ToolSpec, Turn, UNREADABLE};
use openbot_core::expr::{base64, is_empty, list, to_num, to_text, truthy};
use regex_lite::Regex;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub struct Ask {
    /// The connection to ask. Empty is the usual one.
    pub server: String,
    pub model: String,
    pub messages: Vec<Turn>,
    pub tools: Vec<ToolSpec>,
    /// No more tools: it has to answer now.
    pub answer: bool,
    /// The answer has to be JSON of this form.
    pub schema: Value,
    pub temperature: f64,
    pub max_tokens: u32,
}

/// What models turned out to be like, by connection and name.
#[derive(Default)]
pub struct Known {
    /// They don't take tools the usual way.
    in_words: Mutex<HashSet<String>>,
    /// They think before they answer, which counts towards the longest answer allowed.
    thinks: Mutex<HashSet<String>>,
    /// Their answers begin in the middle of thinking, without the mark that opens it.
    inside: Mutex<HashSet<String>>,
}

/// Tokens that a model gets for thinking, on top of those for its answer.
const TO_THINK: u32 = 4000;

impl Known {
    pub fn forget(&self) {
        for set in [&self.in_words, &self.thinks, &self.inside] {
            set.lock().unwrap().clear();
        }
    }
}

/// A picture that goes with a message.
#[derive(Clone)]
pub struct Picture {
    pub mime: String,
    pub bytes: Vec<u8>,
}

pub type Pictures = HashMap<String, Picture>;

/// Asks the model, passing text on as it arrives. Returns the complete reply.
pub async fn chat(app: &App, conn: &Connection, ask: Ask, pictures: &Pictures, on_text: impl FnMut(&str) + Send) -> Result<Reply> {
    chat_by(app, &app.api(&conn.api)?, conn, ask, pictures, on_text).await
}

/// Tries a model out: whether it answers, how soon, and whether it uses a tool. Gives what to tell, and what
/// has to be set to make tools work.
pub async fn trial(app: &App, def: &ApiDef, conn: &Connection) -> Result<(String, Option<[&'static str; 2]>)> {
    let schema = json!({ "type": "object", "properties": { "city": { "type": "string", "description": "Where" } }, "required": ["city"] });
    let clock = ToolSpec { name: "clock".into(), about: "Tells what time it is in a city.".into(), schema };
    let messages = vec![Turn::new("system", "You help visitors. Use your tools whenever they help."), Turn::new("user", "What time is it in Mumbai?")];
    let ask = Ask { messages, tools: vec![clock], max_tokens: 300, ..Default::default() };
    let began = Instant::now();
    let pictures = Pictures::new();
    let reply = tokio::time::timeout(Duration::from_secs(90), chat_by(app, def, conn, ask.clone(), &pictures, |_| {})).await;
    let reply = reply.map_err(|_| Error::bad("nothing came within 90 seconds. Large models take long to load the first time, so try once more"))??;
    if reply.text.is_empty() && reply.calls.is_empty() {
        return Err(Error::bad("it said nothing"));
    }
    // Some servers call a model by the place of its file.
    let name = if reply.model.starts_with('/') || reply.model.contains(":\\") { reply.model.rsplit(['/', '\\']).next().unwrap_or("") } else { &reply.model };
    let said = format!("{name} answered after {:.1} s", began.elapsed().as_secs_f64());
    let uses = |r: &Reply| r.calls.iter().any(|c| c.name == "clock" && !is_empty(&c.input["city"]));
    if uses(&reply) {
        return Ok((format!("{said} and can use tools."), None));
    }
    // Not every server says that it leaves tools out. Written into the instructions, they may work all the same.
    if def.fields.iter().any(|f| f.key == TOOL_STYLE) && conn.values.get(TOOL_STYLE).is_none_or(|v| v != IN_WORDS) {
        let mut other = conn.clone();
        other.values.insert(TOOL_STYLE.into(), IN_WORDS.into());
        let again = tokio::time::timeout(Duration::from_secs(60), chat_by(app, def, &other, ask, &pictures, |_| {})).await;
        if again.is_ok_and(|r| r.is_ok_and(|r| uses(&r))) {
            return Ok((format!("{said}. It uses tools when they are described in words, so that is chosen now."), Some([TOOL_STYLE, IN_WORDS])));
        }
    }
    Ok((format!("{said}, but didn't use the tool it was offered. Agents need a model that does."), None))
}

/// The field of a connection that says how a model gets to know its tools.
const TOOL_STYLE: &str = "toolStyle";
const IN_WORDS: &str = "in words";

async fn chat_by(app: &App, def: &ApiDef, conn: &Connection, ask: Ask, pictures: &Pictures, mut on_text: impl FnMut(&str) + Send) -> Result<Reply> {
    let mut v = api::values(app, def, conn).await;
    if !ask.model.is_empty() {
        v.insert("model".into(), ask.model.clone().into());
    }
    if v.get("model").is_none_or(|m| to_text(m).is_empty()) {
        let all = api::models(app, conn).await?;
        let first = all.iter().find(|m| !api::is_embedder(m)).ok_or_else(|| Error::bad(format!("{} has no models installed.", def.name)))?;
        v.insert("model".into(), first.clone().into());
    }
    let model = to_text(&v["model"]);
    let c = def.call("chat")?;
    let name = format!("{} {model}", conn.id);
    let knows_tools = mentions(c, "tools");
    let known = |set: &Mutex<HashSet<String>>| set.lock().unwrap().contains(&name);
    let learn = |set: &Mutex<HashSet<String>>| set.lock().unwrap().insert(name.clone());
    let wanted = v.get(TOOL_STYLE).is_some_and(|s| s == IN_WORDS);
    let mut in_words = !ask.tools.is_empty() && (!knows_tools || wanted || known(&app.llm.in_words));
    let mut thinks = known(&app.llm.thinks);
    let mut spent = [0, 0];
    loop {
        let mut gate = Gate::new(!ask.tools.is_empty() && !ask.answer);
        let filled = fill_in(&v, &ask, pictures, in_words, if thinks { TO_THINK } else { 0 });
        let got = one(app, def, c, &filled, known(&app.llm.inside), &mut |text| {
            let ready = gate.push(text);
            if !ready.is_empty() {
                on_text(&ready);
            }
        })
        .await;
        let (mut reply, thought) = match got {
            Ok(r) => r,
            Err(e) if !in_words && !ask.tools.is_empty() && no_tools(&e.text) => {
                tracing::info!("{model} doesn't take tools ({}), so they are described in words", e.text);
                learn(&app.llm.in_words);
                in_words = true;
                continue;
            }
            Err(e) => return Err(e),
        };
        if thought == Thought::Inside {
            learn(&app.llm.inside);
        }
        let nothing = reply.text.is_empty() && reply.calls.is_empty();
        if reply.cut == Cut::Long && (nothing || thought != Thought::No) && !thinks {
            learn(&app.llm.thinks);
            if nothing {
                tracing::info!("{model} spent its whole answer on thinking, so it gets more room");
                (thinks, spent) = (true, reply.tokens);
                continue;
            }
        }
        reply.model = model;
        reply.tokens = [reply.tokens[0] + spent[0], reply.tokens[1] + spent[1]];
        if !ask.tools.is_empty() {
            let (text, calls) = calls_in(&reply.text, &ask.tools, !reply.cut.is_no());
            if !calls.is_empty() {
                // Next to calls made the proper way, written ones are only noise.
                reply.text = text;
                if reply.calls.is_empty() {
                    reply.calls = calls;
                }
                return Ok(reply);
            }
        }
        // What looked like a call but was none is an answer after all, unless it broke off.
        let rest = gate.finish();
        if !rest.is_empty() && reply.calls.is_empty() {
            if !reply.cut.is_no() {
                reply.text = reply.text.strip_suffix(rest.trim()).unwrap_or(&reply.text).trim().into();
            } else {
                on_text(&rest);
            }
        }
        return Ok(reply);
    }
}

/// Whether a request uses one of the values we offer.
fn mentions(c: &Call, name: &str) -> bool {
    fn within(v: &Value, name: &str) -> bool {
        match v {
            Value::String(s) => s.split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w == name),
            Value::Array(a) => a.iter().any(|v| within(v, name)),
            Value::Object(m) => m.values().any(|v| within(v, name)),
            _ => false,
        }
    }
    within(&c.body, name)
}

/// Servers say in many ways that they can't use tools.
fn no_tools(problem: &str) -> bool {
    let p = problem.to_lowercase();
    p.contains("tool")
        && ["not support", "n't support", "unsupported", "requires", "require", "not implemented", "jinja", "not enabled", "no endpoints", "cannot use", "can't use"]
            .iter()
            .any(|w| p.contains(w))
}

/// The values that a definition's templates can use.
fn fill_in(v: &Vars, ask: &Ask, pictures: &Pictures, in_words: bool, more: u32) -> Vars {
    let mut messages = ask.messages.clone();
    if in_words {
        messages = plain_words(messages, &ask.tools, ask.answer);
    }
    let show = |t: &Turn| {
        let seen: Vec<Value> = t
            .pictures
            .iter()
            .filter_map(|p| pictures.get(p))
            .map(|p| {
                let data = base64(&p.bytes);
                json!({ "mime": p.mime, "url": format!("data:{};base64,{data}", p.mime), "data": data })
            })
            .collect();
        let calls: Vec<Value> = t.calls.iter().map(|c| json!({ "id": c.id, "name": c.name, "input": c.input, "args": c.input.to_string(), "keep": c.keep })).collect();
        json!({ "role": t.role, "text": t.text, "calls": calls, "keep": t.keep, "call": t.call, "name": t.name, "failed": t.failed, "pictures": seen })
    };
    let system: Vec<&str> = messages.iter().filter(|t| t.role == "system").map(|t| t.text.as_str()).collect();
    // Some servers want all results of one reply together.
    let mut turns: Vec<Value> = Vec::new();
    for t in messages.iter().filter(|t| t.role != "system") {
        if t.role != "tool" {
            turns.push(show(t));
            continue;
        }
        match turns.last_mut().filter(|l| l["role"] == "tools").and_then(|l| l["results"].as_array_mut()) {
            Some(results) => results.push(show(t)),
            None => turns.push(json!({ "role": "tools", "results": [show(t)] })),
        }
    }
    let mut out = v.clone();
    out.insert("system".into(), system.join("\n\n").into());
    out.insert("messages".into(), messages.iter().map(show).collect());
    out.insert("turns".into(), turns.into());
    let tools =
        if in_words || ask.tools.is_empty() { Value::Null } else { ask.tools.iter().map(|t| json!({ "name": t.name, "about": t.about, "schema": t.schema })).collect() };
    out.insert("tools".into(), tools);
    out.insert("answer".into(), ask.answer.into());
    out.insert("schema".into(), ask.schema.clone());
    out.insert("temperature".into(), json!((ask.temperature * 100.0).round() / 100.0));
    out.insert("maxTokens".into(), (ask.max_tokens + more).into());
    out
}

/// Tools for models that have never heard of them.
fn plain_words(messages: Vec<Turn>, tools: &[ToolSpec], answer: bool) -> Vec<Turn> {
    let mut out: Vec<Turn> = Vec::new();
    for t in messages {
        let turn = match t.role.as_str() {
            "tool" => Turn { pictures: vec![], ..Turn::new("user", &format!("Result of {}{}:\n{}", t.name, if t.failed { " (it failed)" } else { "" }, t.text)) },
            "assistant" if !t.calls.is_empty() => {
                let calls: Vec<String> = t.calls.iter().map(|c| json!({ "tool": c.name, "input": c.input }).to_string()).collect();
                Turn::new("assistant", format!("{}\n{}", t.text, calls.join("\n")).trim())
            }
            _ => Turn { calls: vec![], keep: Value::Null, ..t },
        };
        match out.last_mut().filter(|l| l.role == turn.role && l.role != "system") {
            Some(last) => {
                last.text = format!("{}\n\n{}", last.text, turn.text);
                last.pictures.extend(turn.pictures);
            }
            None => out.push(turn),
        }
    }
    if answer {
        return out;
    }
    let all: String = tools.iter().map(|t| format!("- {}: {}\n  Input: {}\n", t.name, t.about.replace('\n', " "), brief(&t.schema))).collect();
    let words = format!("You have these tools:\n{all}\nTo use a tool, reply with nothing but one JSON object like this, and stop:\n{{\"tool\": \"{}\", \"input\": {{}}}}\nYou are then told its result and can go on. When you need no tool, answer in plain words.", tools.first().map_or("name", |t| &t.name));
    match out.first_mut().filter(|t| t.role == "system") {
        Some(system) => system.text = format!("{}\n\n{words}", system.text),
        None => out.insert(0, Turn::new("system", &words)),
    }
    out
}

/// A schema in few words: `{"city": text (needed) – where, "days": number}`.
fn brief(schema: &Value) -> String {
    let needed: Vec<&str> = schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let part = |(name, rule): (&String, &Value)| {
        let kind = match (&rule["enum"], rule["type"].as_str()) {
            (Value::Array(any), _) => any.iter().map(Value::to_string).collect::<Vec<_>>().join(" or "),
            (_, Some("integer" | "number")) => "number".into(),
            (_, Some("boolean")) => "true or false".into(),
            (_, Some("array")) => "list".into(),
            (_, Some("object")) => brief(rule),
            _ => "text".into(),
        };
        let about = rule["description"].as_str().map(|d| format!(" - {}", d.replace('\n', " "))).unwrap_or_default();
        format!("\"{name}\": {kind}{}{about}", if needed.contains(&name.as_str()) { " (needed)" } else { "" })
    };
    let parts: Vec<String> = schema["properties"].as_object().into_iter().flatten().map(part).collect();
    format!("{{{}}}", parts.join(", "))
}

/// Finds calls that a model wrote into its answer, and what is left of the answer without them.
fn calls_in(text: &str, tools: &[ToolSpec], cut: bool) -> (String, Vec<ToolCall>) {
    let mut calls = Vec::new();
    let mut rest = String::new();
    let mut take = |v: Value| -> bool {
        let one = |v: &Value| -> Option<ToolCall> {
            let inner = if v["function"].is_object() { &v["function"] } else { v };
            let name = ["tool", "name", "function", "tool_name", "action"].iter().find_map(|k| inner[*k].as_str())?;
            let input = ["input", "arguments", "parameters", "args", "action_input"].iter().map(|k| &inner[*k]).find(|v| !v.is_null());
            // A tool that it made up is a call too: it has to hear that there is none, not the visitor.
            let handle = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || "_-.".contains(c));
            if !tools.iter().any(|t| t.name == name) && !(handle && input.is_some_and(Value::is_object)) {
                return None;
            }
            Some(ToolCall { name: name.into(), input: input.cloned().unwrap_or(json!({})), ..Default::default() })
        };
        let found: Vec<ToolCall> = list(&v).iter().filter_map(one).collect();
        let any = !found.is_empty();
        calls.extend(found);
        any
    };
    let mut at = 0;
    while at < text.len() {
        let here = &text[at..];
        // `<function=name><parameter=city>Hampi</parameter></function>`
        if let Some(after) = here.strip_prefix("<function=") {
            if let (Some(close), Some(end)) = (after.find('>'), after.find("</function>")) {
                let mut input = Map::new();
                for p in after[close + 1..end.max(close + 1)].split("<parameter=").skip(1) {
                    if let Some((name, value)) = p.split_once('>') {
                        let value = value.split("</parameter>").next().unwrap_or("").trim_matches('\n');
                        input.insert(name.trim().into(), value.into());
                    }
                }
                if take(json!({ "name": after[..close].trim(), "input": input })) {
                    at += "<function=".len() + end + "</function>".len();
                    continue;
                }
            }
        }
        if here.starts_with(['{', '[']) {
            let mut stream = serde_json::Deserializer::from_str(here).into_iter::<Value>();
            if let Some(Ok(v)) = stream.next() {
                let end = stream.byte_offset();
                if take(v) {
                    at += end;
                    continue;
                }
            }
        }
        let c = here.chars().next().unwrap_or(' ');
        rest.push(c);
        at += c.len_utf8();
    }
    if calls.is_empty() {
        let Some((before, call)) = nearly(text, cut) else { return (text.into(), calls) };
        (rest, calls) = (before.into(), vec![call]);
    }
    for mark in ["<tool_call>", "</tool_call>", "<|python_tag|>", "<|tool_call|>", "[TOOL_CALLS]", "```json", "```tool_code", "```"] {
        rest = rest.replace(mark, "");
    }
    (rest.trim().into(), calls)
}

/// A call that is only almost right, with what came before it. Forgotten brackets are put in; of what broke
/// off, the model has to hear.
fn nearly(text: &str, cut: bool) -> Option<(&str, ToolCall)> {
    static BEGIN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"\{\s*"(?:tool|name|tool_name|action)"\s*:\s*"([\w.-]{1,64})"\s*,\s*"(?:input|arguments|parameters|args|action_input)"\s*:\s*\{"#).unwrap()
    });
    let found = BEGIN.captures(text)?;
    let (begin, input) = (found.get(0)?.start(), found.get(0)?.end() - 1);
    let end = ["</tool_call>", "```", "\n\n"].iter().filter_map(|m| text[input..].find(m)).min().unwrap_or(text.len() - input);
    let written = text[input..input + end].trim_end();
    let (mut open, mut quoted, mut escaped) = (Vec::new(), false, false);
    for c in written.chars() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '{' if !quoted => open.push('}'),
            '[' if !quoted => open.push(']'),
            '}' | ']' if !quoted => drop(open.pop()),
            _ => {}
        }
    }
    let whole: String = written.chars().chain(open.into_iter().rev()).collect();
    let read = serde_json::Deserializer::from_str(&whole).into_iter::<Value>().next().and_then(|v| v.ok()).filter(|_| !quoted && !cut);
    let input = read.unwrap_or_else(|| json!({ UNREADABLE: written }));
    Some((&text[..begin], ToolCall { name: found[1].into(), input, ..Default::default() }))
}

/// Holds back what may turn out to be a call that a model wrote into its answer.
struct Gate {
    on: bool,
    held: String,
    open: bool,
}

impl Gate {
    fn new(on: bool) -> Self {
        Self { on, held: String::new(), open: false }
    }

    fn push(&mut self, text: &str) -> String {
        if !self.on {
            return text.into();
        }
        self.held.push_str(text);
        const MARKS: [&str; 6] = ["<tool_call", "</tool_call", "<function=", "<|", "[TOOL_CALLS]", "```"];
        if !self.open {
            let start = self.held.trim_start();
            let may_be = start.is_empty()
                || start.starts_with(['{', '['])
                || MARKS.iter().any(|m| start.starts_with(m) || m.starts_with(start))
                || (start.len() < 5 && "json".starts_with(&start.to_lowercase()));
            if may_be {
                return String::new();
            }
            self.open = true;
        }
        // After ordinary words, a call can still follow.
        if let Some(cut) = MARKS.iter().take(5).filter_map(|m| self.held.find(m)).min() {
            return self.held.drain(..cut).collect();
        }
        let keep = (1..12.min(self.held.len() + 1))
            .rev()
            .filter(|n| self.held.is_char_boundary(self.held.len() - n))
            .find(|n| MARKS.iter().take(5).any(|m| m.starts_with(&self.held[self.held.len() - n..])))
            .unwrap_or(0);
        let cut = self.held.len() - keep;
        self.held.drain(..cut).collect()
    }

    fn finish(&mut self) -> String {
        std::mem::take(&mut self.held)
    }
}

/// A call as it comes in, in pieces.
#[derive(Default)]
struct Piece {
    at: Value,
    id: String,
    name: String,
    args: String,
    input: Value,
}

struct Reader<'a> {
    call: &'a Call,
    vars: &'a Vars,
    filter: ThinkFilter,
    reply: Reply,
    pieces: Vec<Piece>,
    kept: Vec<(Value, Value)>,
    /// The end of all that came in, whatever it was for.
    tail: String,
    unread: usize,
}

impl<'a> Reader<'a> {
    fn new(call: &'a Call, vars: &'a Vars, inside: bool) -> Self {
        let filter = ThinkFilter { thinking: inside, unsure: inside, ..Default::default() };
        Self { call, vars, filter, reply: Reply::default(), pieces: vec![], kept: vec![], tail: String::new(), unread: 0 }
    }

    /// Small models can get stuck and say the same until the limit. Keeps it once.
    fn stuck(&mut self) -> bool {
        if self.unread < 80 {
            return false;
        }
        self.unread = 0;
        let Some(period) = circle(&self.tail) else { return false };
        let text = self.reply.text.as_bytes();
        let same = (period..text.len()).rev().take_while(|i| text[*i] == text[i - period]).count();
        let end = (text.len() - same..).find(|i| self.reply.text.is_char_boundary(*i)).unwrap_or(0);
        // A full stop belongs to the sentence before it.
        let stop: usize = self.reply.text[end..].chars().take_while(|c| !c.is_alphanumeric() && !c.is_whitespace()).take(3).map(char::len_utf8).sum();
        self.reply.text.truncate(end + stop);
        self.reply.cut = Cut::Circles;
        true
    }

    fn note(&mut self, text: &str) {
        self.unread += text.len();
        self.tail.push_str(text);
        if self.tail.len() > 20_000 {
            let from = (self.tail.len() - 10_000..).find(|i| self.tail.is_char_boundary(*i)).unwrap_or(0);
            self.tail.drain(..from);
        }
    }

    fn has(&self, name: &str) -> bool {
        self.call.read.get(name).is_some_and(|s| !s.trim().is_empty())
    }

    /// Reads one part of a streamed answer, or a whole one. Gives the text that can be shown.
    fn take(&mut self, chunk: Value, whole: bool) -> Result<String> {
        let get = |name: &str| self.call.read.get(name).map_or(Value::Null, |src| read(src, self.vars, vec![("chunk", chunk.clone()), ("response", chunk.clone())]));
        let error = get("error");
        if !is_empty(&error) {
            return Err(Error::new(StatusCode::BAD_GATEWAY, clip(&to_text(&error), 500)));
        }
        if truthy(&get("cut")) {
            self.reply.cut = Cut::Long;
        }
        let mut text = to_text(&get("delta"));
        if text.is_empty() && whole {
            text = to_text(&get("text"));
        }
        self.note(&text);
        for (i, name) in ["tokensIn", "tokensOut"].iter().enumerate() {
            if let Some(n) = to_num(&get(name)).filter(|n| *n > 0.0) {
                self.reply.tokens[i] = n as u64;
            }
        }
        match get("keep") {
            Value::Null => {}
            Value::String(s) => {
                self.note(&s);
                match &mut self.reply.keep {
                    Value::String(k) => k.push_str(&s),
                    k if !s.is_empty() => *k = s.into(),
                    _ => {}
                }
            }
            Value::Array(all) => self.kept.extend(all.into_iter().filter(|v| !v.is_null()).map(|v| (Value::Null, v))),
            one => {
                let at = if self.has("keepAt") { get("keepAt") } else { Value::Null };
                match self.kept.iter_mut().find(|(a, _)| !at.is_null() && *a == at) {
                    Some((_, old)) => join(old, one),
                    None => self.kept.push((at, one)),
                }
            }
        }
        let calls = list(&get("calls"));
        for it in calls {
            let of = |name: &str| self.call.read.get(name).map_or(Value::Null, |src| read(src, self.vars, vec![("it", it.clone()), ("chunk", chunk.clone())]));
            let at = of("callAt");
            let i = match self.pieces.iter().position(|p| !at.is_null() && p.at == at) {
                Some(i) => i,
                None => {
                    self.pieces.push(Piece { at, ..Default::default() });
                    self.pieces.len() - 1
                }
            };
            let (id, name, input) = (to_text(&of("callId")), to_text(&of("callName")), of("callInput"));
            if let Value::String(s) = &input {
                self.note(s);
            }
            let p = &mut self.pieces[i];
            if p.id.is_empty() {
                p.id = id;
            }
            if p.name.is_empty() {
                p.name = name;
            }
            match input {
                Value::String(s) => p.args.push_str(&s),
                Value::Null => {}
                v => p.input = v,
            }
        }
        let before = self.filter.seen;
        let text = self.filter.push(&text);
        if self.filter.seen == Thought::Inside && before != Thought::Inside {
            self.reply.text.clear();
        }
        self.reply.text.push_str(&text);
        Ok(text)
    }

    /// The reply, and whether the model was seen thinking.
    fn done(mut self) -> (Reply, Thought) {
        self.reply.text.push_str(&self.filter.finish(!self.reply.cut.is_no()));
        let mut thought = self.filter.seen;
        if matches!(&self.reply.keep, Value::String(s) if !s.trim().is_empty()) && thought == Thought::No {
            thought = Thought::Yes;
        }
        if !self.kept.is_empty() {
            self.reply.keep = self.kept.into_iter().map(|x| x.1).collect();
        }
        let calls = self.pieces.into_iter().filter(|p| !p.name.is_empty()).map(|p| {
            let input = match p.args.trim() {
                "" if p.input.is_null() => json!({}),
                "" => p.input,
                args => serde_json::from_str(args).unwrap_or_else(|_| json!({ UNREADABLE: args })),
            };
            ToolCall { id: p.id, name: p.name, input, keep: Value::Null }
        });
        self.reply.calls = calls.collect();
        self.reply.text = self.reply.text.trim().into();
        (self.reply, thought)
    }
}

/// How many bytes a text keeps repeating at its end, once that is no accident any more.
fn circle(text: &str) -> Option<usize> {
    let t = text.as_bytes();
    (1..=600).find(|p| {
        let much = (p * 7).max(400);
        much < t.len() && (t.len() - much + p..t.len()).rev().all(|i| t[i] == t[i - p])
    })
}

/// Puts the pieces of one block together: texts grow, everything else is replaced.
fn join(old: &mut Value, new: Value) {
    let (Value::Object(old), Value::Object(new)) = (old, new) else { return };
    for (k, v) in new {
        match (old.get_mut(&k), v) {
            (Some(Value::String(a)), Value::String(b)) => a.push_str(&b),
            (_, v) => {
                old.insert(k, v);
            }
        }
    }
}

/// One request, from the first byte to the last. Busy servers are asked again.
async fn one(app: &App, def: &ApiDef, c: &Call, v: &Vars, inside: bool, on_text: &mut (dyn FnMut(&str) + Send)) -> Result<(Reply, Thought)> {
    let mut tries = 0;
    let res = loop {
        let res = api::send(app, api::prepare(c, v)?, Files::new()).await?;
        let busy = matches!(res.status().as_u16(), 429 | 502 | 503 | 504 | 529);
        tries += 1;
        if !busy || tries > 3 {
            break api::ok(res).await.map_err(|e| Error { text: api::mask(&e.text, def, v), ..e })?;
        }
        let asked = res.headers().get("retry-after").and_then(|h| h.to_str().ok()?.trim().parse::<f64>().ok());
        let wait = asked.unwrap_or(f64::from(1u32 << tries));
        if wait > 60.0 {
            break api::ok(res).await?;
        }
        tokio::time::sleep(Duration::from_secs_f64(wait.max(0.3))).await;
    };
    let mut r = Reader::new(c, v, inside);
    // Some servers answer in one piece although they were asked not to, for example with an error.
    let json = res.headers().get("content-type").and_then(|h| h.to_str().ok()).is_some_and(|t| t.starts_with("application/json"));
    if c.stream.is_empty() || (json && c.stream == "sse") {
        let body = api::limited(res, 32 << 20).await?;
        let text = r.take(serde_json::from_slice(&body)?, true)?;
        on_text(&text);
        return Ok(r.done());
    }
    let mut body = res.bytes_stream();
    let mut buf: Vec<u8> = Vec::new();
    let sse = c.stream == "sse";
    let mut line_in = |line: &[u8], r: &mut Reader| -> Result<()> {
        let line = std::str::from_utf8(line).unwrap_or("").trim();
        let line = if sse { line.strip_prefix("data:").unwrap_or("").trim() } else { line };
        if line.is_empty() || line == "[DONE]" {
            return Ok(());
        }
        let Ok(chunk) = serde_json::from_str::<Value>(line) else { return Ok(()) };
        let text = r.take(chunk, false)?;
        if !text.is_empty() {
            on_text(&text);
        }
        Ok(())
    };
    // A slow computer may take as long as it needs, as long as something keeps coming.
    let limit = Duration::from_secs(c.timeout.clamp(1, 600));
    loop {
        let part = tokio::time::timeout(limit, body.next()).await;
        let Some(part) = part.map_err(|_| Error::new(StatusCode::BAD_GATEWAY, format!("The model stopped early: nothing came for {} seconds", limit.as_secs())))? else {
            break;
        };
        buf.extend_from_slice(&part.map_err(|e| Error::new(StatusCode::BAD_GATEWAY, format!("The model stopped early: {e}")))?);
        while let Some(end) = buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buf.drain(..=end).collect();
            line_in(&line, &mut r)?;
        }
        if r.filter.over {
            return Ok(r.done());
        }
        if r.stuck() {
            let model = v.get("model").map(to_text).unwrap_or_default();
            tracing::info!("{model} said the same again and again, so it was stopped");
            return Ok(r.done());
        }
        if buf.len() > 32 << 20 {
            return Err(Error::bad("The model's answer is too large."));
        }
    }
    line_in(&buf, &mut r)?;
    Ok(r.done())
}

/// What a connection's models are called, for lists to choose from.
pub async fn models(app: &App, id: &str) -> Result<Vec<String>> {
    let conn = connection(app, id).await?;
    api::models(app, &conn).await
}

pub async fn connection(app: &App, id: &str) -> Result<Connection> {
    if id.trim().is_empty() {
        return app.chat_connection().await.ok_or_else(|| Error::bad("no language model is set up"));
    }
    app.settings().connection(id).filter(|c| c.enabled).cloned().ok_or_else(|| Error::bad("the model server chosen here is gone or switched off"))
}

/// Whether a model thought before it answered.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Thought {
    #[default]
    No,
    Yes,
    /// The section was closed without having been opened.
    Inside,
}

/// Where a model's own words end. Servers that don't know its format let these through, and it goes on
/// making up what others say.
const ENDS: [&str; 9] =
    ["<|im_end|>", "<|im_start|>", "<|eot_id|>", "<|end_of_text|>", "<|endoftext|>", "<end_of_turn>", "<start_of_turn>", "<tool_response>", "[/INST]"];

/// Hides a reasoning model's `<think>` section while text streams in, and all that isn't its own.
#[derive(Default)]
struct ThinkFilter {
    held: String,
    thinking: bool,
    /// It should begin in the middle of thinking, but may as well not have thought this time.
    unsure: bool,
    hidden: String,
    seen: Thought,
    said: bool,
    over: bool,
}

impl ThinkFilter {
    fn push(&mut self, text: &str) -> String {
        const TAGS: [&str; 2] = ["<think>", "</think>"];
        if self.over {
            return String::new();
        }
        self.held.push_str(text);
        let mut out = String::new();
        loop {
            if !self.thinking {
                if let Some((at, end)) = ENDS.iter().filter_map(|e| Some((self.held.find(e)?, *e))).min() {
                    if TAGS.iter().all(|t| self.held.find(t).is_none_or(|i| at < i)) {
                        out.push_str(&self.held[..at]);
                        self.held.drain(..at + end.len());
                        // Before its first word it means nothing.
                        self.over = self.said || !out.trim().is_empty();
                        if self.over {
                            self.held.clear();
                            return out;
                        }
                        continue;
                    }
                }
            }
            match (self.thinking, self.held.find(TAGS[0]), self.held.find(TAGS[1])) {
                (true, _, Some(at)) => {
                    self.held.drain(..at + TAGS[1].len());
                    self.hidden.clear();
                    self.seen = if self.unsure { Thought::Inside } else { self.seen };
                    (self.thinking, self.unsure) = (false, false);
                }
                // Closed without having been opened: what came before was no answer.
                (false, open, Some(at)) if open.is_none_or(|open| at < open) => {
                    self.held.drain(..at + TAGS[1].len());
                    out.clear();
                    self.seen = Thought::Inside;
                }
                (false, Some(at), _) => {
                    out.push_str(&self.held[..at]);
                    self.held.drain(..at + TAGS[0].len());
                    self.thinking = true;
                    self.seen = if self.seen == Thought::No { Thought::Yes } else { self.seen };
                }
                _ => break,
            }
        }
        // Keep back anything that could be the start of a mark.
        let keep = TAGS.iter().chain(&ENDS).filter_map(|t| (1..t.len()).rev().find(|n| self.held.ends_with(&t[..*n]))).max().unwrap_or(0);
        let ready: String = self.held.drain(..self.held.len() - keep).collect();
        if self.unsure {
            self.hidden.push_str(&ready);
        } else if !self.thinking {
            out.push_str(&ready);
        }
        self.said |= !out.trim().is_empty();
        out
    }

    /// What is left at the end.
    fn finish(&mut self, cut: bool) -> String {
        let rest = std::mem::take(&mut self.held);
        match (self.thinking, self.unsure) {
            (false, _) => rest,
            // It didn't think this time.
            (true, true) if !cut => std::mem::take(&mut self.hidden) + &rest,
            (true, true) => {
                self.seen = Thought::Inside;
                String::new()
            }
            _ => String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{builtin, prepare, vars};

    fn setup(id: &str, fields: Value) -> (ApiDef, Vars) {
        let def = builtin().iter().find(|d| d.id == id).unwrap().clone();
        let values = fields.as_object().unwrap().iter().map(|(k, v)| (k.clone(), to_text(v))).collect();
        let v = vars(&def, &Connection { values, ..Default::default() });
        (def, v)
    }

    fn weather() -> ToolSpec {
        ToolSpec {
            name: "weather".into(),
            about: "Tells the weather.".into(),
            schema: json!({ "type": "object", "properties": { "city": { "type": "string", "description": "Where" }, "days": { "type": "integer" } }, "required": ["city"] }),
        }
    }

    /// A conversation with a picture, two calls in one reply, their results, and what the server wants back.
    fn long(keep: Value) -> Ask {
        let call = |id: &str, city: &str| ToolCall { id: id.into(), name: "weather".into(), input: json!({ "city": city }), keep: Value::Null };
        let result = |id: &str, text: &str, failed: bool| Turn { call: id.into(), name: "weather".into(), failed, ..Turn::new("tool", text) };
        Ask {
            messages: vec![
                Turn::new("system", "Be brief."),
                Turn { pictures: vec!["/p".into(), "/gone".into()], ..Turn::new("user", "Compare") },
                Turn { calls: vec![call("1", "Hampi"), call("2", "Goa")], keep, ..Turn::new("assistant", "One moment.") },
                result("1", "dry", false),
                result("2", "no answer", true),
            ],
            tools: vec![weather()],
            temperature: 0.3,
            max_tokens: 500,
            ..Default::default()
        }
    }

    fn body(id: &str, fields: Value, ask: &Ask) -> Value {
        let (def, v) = setup(id, fields);
        let pictures = Pictures::from([("/p".to_string(), Picture { mime: "image/png".into(), bytes: b"abc".to_vec() })]);
        prepare(def.call("chat").unwrap(), &fill_in(&v, ask, &pictures, false, 0)).unwrap().body
    }

    /// Plays a server's streamed answer.
    fn hear(id: &str, chunks: &[Value]) -> (Vec<String>, Reply) {
        let (def, v) = setup(id, json!({}));
        let mut r = Reader::new(def.call("chat").unwrap(), &v, false);
        let shown = chunks.iter().map(|c| r.take(c.clone(), false).unwrap()).filter(|t| !t.is_empty()).collect();
        (shown, r.done().0)
    }

    #[test]
    fn spaces_that_come_alone() {
        let said = ["In", " ", "1", "969", ".", "\n\n", "Then", " ", "home."];
        let way = |id: &str, chunk: &dyn Fn(&str) -> Value| {
            let (shown, r) = hear(id, &said.iter().map(|t| chunk(t)).collect::<Vec<_>>());
            assert_eq!((shown.concat().as_str(), r.text.as_str()), ("In 1969.\n\nThen home.", "In 1969.\n\nThen home."), "{id}");
        };
        way("ollama", &|t| json!({ "message": { "content": t } }));
        way("openai", &|t| json!({ "choices": [{ "delta": { "content": t } }] }));
        way("openai-responses", &|t| json!({ "type": "response.output_text.delta", "delta": t }));
        way("anthropic", &|t| json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": t } }));
        way("gemini", &|t| json!({ "candidates": [{ "content": { "parts": [{ "text": t }] } }] }));
    }

    #[test]
    fn ollama() {
        let b = body("ollama", json!({ "model": "m", "reasoning": "low" }), &long("thoughts".into()));
        assert_eq!((&b["think"], &b["tools"][0]["function"]["name"], b.get("format")), (&json!("low"), &json!("weather"), None));
        assert_eq!(b["messages"][1], json!({ "role": "user", "content": "Compare", "images": ["YWJj"] }));
        assert_eq!(
            b["messages"][2],
            json!({ "role": "assistant", "content": "One moment.", "thinking": "thoughts", "tool_calls": [{ "function": { "name": "weather", "arguments": { "city": "Hampi" } } }, { "function": { "name": "weather", "arguments": { "city": "Goa" } } }] })
        );
        assert_eq!(b["messages"][3], json!({ "role": "tool", "content": "dry", "tool_name": "weather" }));
        let last = Ask { answer: true, schema: json!({ "type": "object" }), ..long(Value::Null) };
        let b = body("ollama", json!({ "model": "m" }), &last);
        assert_eq!((b.get("tools"), &b["think"], &b["format"]["type"]), (None, &json!(false), &json!("object")));
        let (shown, r) = hear(
            "ollama",
            &[
                json!({ "message": { "thinking": "hm", "content": "" } }),
                json!({ "message": { "thinking": "m.", "content": "One " } }),
                json!({ "message": { "content": "moment." } }),
                json!({ "message": { "content": "", "tool_calls": [{ "function": { "name": "weather", "arguments": { "city": "Hampi" } } }] } }),
                json!({ "message": { "content": "", "tool_calls": [{ "id": "x", "function": { "name": "weather", "arguments": {} } }] }, "done": true, "prompt_eval_count": 120, "eval_count": 9 }),
            ],
        );
        assert_eq!((shown.concat().as_str(), r.text.as_str(), &r.keep, r.tokens), ("One moment.", "One moment.", &json!("hmm."), [120, 9]));
        assert_eq!(
            r.calls,
            [
                ToolCall { name: "weather".into(), input: json!({ "city": "Hampi" }), ..Default::default() },
                ToolCall { id: "x".into(), name: "weather".into(), input: json!({}), keep: Value::Null }
            ]
        );
    }

    #[test]
    fn openai_style() {
        let b = body("openai", json!({ "model": "m" }), &long(Value::Null));
        assert_eq!(
            b["messages"][1]["content"],
            json!([{ "type": "text", "text": "Compare" }, { "type": "image_url", "image_url": { "url": "data:image/png;base64,YWJj" } }])
        );
        assert_eq!(b["messages"][2]["tool_calls"][0], json!({ "id": "1", "type": "function", "function": { "name": "weather", "arguments": "{\"city\":\"Hampi\"}" } }));
        assert_eq!(b["messages"][3], json!({ "role": "tool", "content": "dry", "tool_call_id": "1" }));
        assert_eq!((b.get("tool_choice"), b["messages"][2].get("reasoning_content")), (None, None));
        let piece = |i: u32, id: Value, name: Value, args: &str| json!({ "choices": [{ "delta": { "tool_calls": [{ "index": i, "id": id, "function": { "name": name, "arguments": args } }] } }] });
        let (_, r) = hear(
            "openai",
            &[
                json!({ "choices": [{ "delta": { "role": "assistant", "content": null } }] }),
                piece(0, json!("a"), json!("weather"), ""),
                piece(0, Value::Null, Value::Null, "{\"ci"),
                piece(1, json!("b"), json!("weather"), "{\"city\": \"Goa\"}"),
                piece(0, Value::Null, Value::Null, "ty\":\"Hampi\"}"),
                piece(2, json!("c"), json!("weather"), "{\"city\": "),
                json!({ "choices": [], "usage": { "prompt_tokens": 50, "completion_tokens": 20 } }),
            ],
        );
        let calls: Vec<(&str, &Value)> = r.calls.iter().map(|c| (c.id.as_str(), &c.input)).collect();
        assert_eq!(calls, [("a", &json!({ "city": "Hampi" })), ("b", &json!({ "city": "Goa" })), ("c", &json!({ "#unreadable": "{\"city\":" }))]);
        assert_eq!(r.tokens, [50, 20]);
    }

    #[test]
    fn openai_responses() {
        let b = body(
            "openai-responses",
            json!({ "model": "m", "key": "k", "reasoning": "low" }),
            &long(json!([{ "type": "reasoning", "id": "r" }, { "type": "function_call", "call_id": "1" }])),
        );
        let kinds: Vec<&str> = b["input"].as_array().unwrap().iter().map(|i| i["type"].as_str().or(i["role"].as_str()).unwrap()).collect();
        assert_eq!(kinds, ["user", "reasoning", "function_call", "function_call_output", "function_call_output"]);
        assert_eq!((&b["instructions"], b.get("temperature"), &b["reasoning"]["effort"], &b["tool_choice"]), (&json!("Be brief."), None, &json!("low"), &json!("auto")));
        let b = body("openai-responses", json!({ "model": "m", "key": "k", "sampling": "yes" }), &Ask { answer: true, ..long(Value::Null) });
        assert_eq!(b["input"][2], json!({ "type": "function_call", "call_id": "1", "name": "weather", "arguments": "{\"city\":\"Hampi\"}" }));
        assert_eq!((&b["tool_choice"], &b["temperature"], b.get("reasoning")), (&json!("none"), &json!(0.3), None));
        let call = json!({ "type": "function_call", "call_id": "z", "name": "weather", "arguments": "{\"city\":\"Goa\"}" });
        let (shown, r) = hear(
            "openai-responses",
            &[
                json!({ "type": "response.created", "response": {} }),
                json!({ "type": "response.output_text.delta", "delta": "Hi" }),
                json!({ "type": "response.output_item.done", "item": { "type": "reasoning", "encrypted_content": "…" } }),
                json!({ "type": "response.output_item.done", "item": call }),
                json!({ "type": "response.completed", "response": { "usage": { "input_tokens": 7, "output_tokens": 3 } } }),
            ],
        );
        assert_eq!((shown, r.calls[0].id.as_str(), &r.calls[0].input, r.tokens), (vec!["Hi".to_string()], "z", &json!({ "city": "Goa" }), [7, 3]));
        assert_eq!(r.keep, json!([{ "type": "reasoning", "encrypted_content": "…" }, call]));
    }

    #[test]
    fn anthropic() {
        let thought = json!([{ "type": "thinking", "thinking": "hm", "signature": "s" }]);
        let b = body("anthropic", json!({ "model": "m", "key": "k" }), &long(thought.clone()));
        assert_eq!((&b["system"], b.get("temperature"), &b["max_tokens"]), (&json!("Be brief."), None, &json!(500)));
        assert_eq!(b["messages"][0]["content"][0]["source"], json!({ "type": "base64", "media_type": "image/png", "data": "YWJj" }));
        let kinds: Vec<&str> = b["messages"][1]["content"].as_array().unwrap().iter().map(|c| c["type"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["thinking", "text", "tool_use", "tool_use"]);
        assert_eq!(
            b["messages"][2],
            json!({ "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "1", "content": "dry" }, { "type": "tool_result", "tool_use_id": "2", "content": "no answer", "is_error": true }] })
        );
        let (shown, r) = hear(
            "anthropic",
            &[
                json!({ "type": "message_start", "message": { "usage": { "input_tokens": 30 } } }),
                json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "thinking", "thinking": "", "signature": "" } }),
                json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "thinking_delta", "thinking": "hm" } }),
                json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "signature_delta", "signature": "s" } }),
                json!({ "type": "content_block_start", "index": 1, "content_block": { "type": "text", "text": "" } }),
                json!({ "type": "content_block_delta", "index": 1, "delta": { "type": "text_delta", "text": "Let me see." } }),
                json!({ "type": "content_block_start", "index": 2, "content_block": { "type": "tool_use", "id": "t1", "name": "weather", "input": {} } }),
                json!({ "type": "content_block_delta", "index": 2, "delta": { "type": "input_json_delta", "partial_json": "{\"city\": \"Ha" } }),
                json!({ "type": "content_block_delta", "index": 2, "delta": { "type": "input_json_delta", "partial_json": "mpi\"}" } }),
                json!({ "type": "message_delta", "delta": { "stop_reason": "tool_use" }, "usage": { "output_tokens": 12 } }),
            ],
        );
        assert_eq!((shown.concat(), &r.keep, r.tokens), ("Let me see.".to_string(), &thought, [30, 12]));
        assert_eq!((r.calls[0].id.as_str(), &r.calls[0].input), ("t1", &json!({ "city": "Hampi" })));
    }

    #[test]
    fn gemini() {
        let b = body("gemini", json!({ "model": "m", "key": "k" }), &long(json!([{ "functionCall": { "name": "weather" }, "thoughtSignature": "s" }])));
        assert_eq!(b["contents"][0]["parts"], json!([{ "text": "Compare" }, { "inlineData": { "mimeType": "image/png", "data": "YWJj" } }]));
        assert_eq!(b["contents"][1], json!({ "role": "model", "parts": [{ "functionCall": { "name": "weather" }, "thoughtSignature": "s" }] }));
        assert_eq!(b["contents"][2]["parts"][1]["functionResponse"], json!({ "name": "weather", "id": "2", "response": { "error": "no answer" } }));
        assert_eq!((&b["tools"][0]["functionDeclarations"][0]["parametersJsonSchema"]["required"], b.get("toolConfig")), (&json!(["city"]), None));
        let (shown, r) = hear(
            "gemini",
            &[
                json!({ "candidates": [{ "content": { "parts": [{ "text": "pondering", "thought": true }, { "text": "Yes. " }] } }] }),
                json!({ "candidates": [{ "content": { "parts": [{ "functionCall": { "name": "weather", "args": { "city": "Goa" } }, "thoughtSignature": "s" }] } }], "usageMetadata": { "promptTokenCount": 8, "candidatesTokenCount": 4 } }),
            ],
        );
        assert_eq!((shown.concat().trim(), &r.calls[0].input, r.tokens, r.keep.as_array().unwrap().len()), ("Yes.", &json!({ "city": "Goa" }), [8, 4], 3));
    }

    #[test]
    fn tools_in_words() {
        let ask = long(Value::Null);
        let m = plain_words(ask.messages.clone(), &ask.tools, false);
        let roles: Vec<&str> = m.iter().map(|t| t.role.as_str()).collect();
        assert_eq!(roles, ["system", "user", "assistant", "user"]);
        assert!(m[0].text.contains("- weather: Tells the weather.\n  Input: {\"city\": text (needed) - Where, \"days\": number}"), "{}", m[0].text);
        assert_eq!(m[2].text, "One moment.\n{\"tool\":\"weather\",\"input\":{\"city\":\"Hampi\"}}\n{\"tool\":\"weather\",\"input\":{\"city\":\"Goa\"}}");
        assert_eq!(m[3].text, "Result of weather:\ndry\n\nResult of weather (it failed):\nno answer");
        let find = |text: &str| {
            let (rest, calls) = calls_in(text, &ask.tools, false);
            (rest, calls.into_iter().map(|c| c.input["city"].as_str().unwrap_or("?").to_string()).collect::<Vec<_>>().join(","))
        };
        assert_eq!(find("{\"tool\": \"weather\", \"input\": {\"city\": \"Goa\"}}"), (String::new(), "Goa".into()));
        // What isn't there gets called as well. Data that only looks a little like it isn't touched.
        assert_eq!(calls_in("{\"name\": \"book_seats\", \"arguments\": {\"n\": 2}}\n</tool_call>", &ask.tools, false).1[0].name, "book_seats");
        // Forgotten brackets are put in. What broke off isn't guessed.
        assert_eq!(find("Sure. {\"name\": \"weather\", \"arguments\": {\"city\": \"Goa\"}\n</tool_call>\n\nIt is dry."), ("Sure.".into(), "Goa".into()));
        assert_eq!(find("{\"tool\": \"weather\", \"input\": {\"city\": \"Goa\", \"days\": [1, 2"), (String::new(), "Goa".into()));
        let broken = |text: &str, cut: bool| calls_in(text, &ask.tools, cut).1[0].input.clone();
        assert_eq!(broken("{\"tool\": \"weather\", \"input\": {\"city\": \"Go", false), json!({ "#unreadable": "{\"city\": \"Go" }));
        assert_eq!(broken("{\"tool\": \"weather\", \"input\": {\"days\": 1", true), json!({ "#unreadable": "{\"days\": 1" }));
        assert_eq!(broken("{\"tool\": \"weather\", \"input\": {city: Goa}}", false), json!({ "#unreadable": "{city: Goa}}" }));
        for text in ["{\"name\": \"Asha Rao\", \"input\": {}}", "{\"name\": \"Asha\", \"age\": 9}", "{\"tool\": \"hammer\"}"] {
            assert_eq!(find(text), (text.into(), String::new()));
        }
        assert_eq!(find("Sure!\n```json\n{\"name\": \"weather\", \"parameters\": {\"city\": \"Goa\"}}\n```"), ("Sure!".into(), "Goa".into()));
        assert_eq!(find("<tool_call>\n{\"name\": \"weather\", \"arguments\": {\"city\": \"A\"}}\n</tool_call>\n<tool_call>{\"name\": \"weather\", \"arguments\": {\"city\": \"B\"}}</tool_call>"), (String::new(), "A,B".into()));
        assert_eq!(find("<tool_call><function=weather>\n<parameter=city>\nGoa\n</parameter>\n</function></tool_call>").1, "Goa");
        assert_eq!(find("[{\"function\": {\"name\": \"weather\", \"arguments\": {\"city\": \"Goa\"}}}]").1, "Goa");
        for none in ["A plain answer { with } braces", "{\"city\": \"Goa\"}", "", "ಹಂಪಿ {"] {
            assert_eq!(find(none), (none.to_string(), String::new()));
        }
    }

    #[test]
    fn calls_are_not_shown() {
        let run = |parts: &[&str]| {
            let mut g = Gate::new(true);
            let shown: String = parts.iter().map(|p| g.push(p)).collect();
            (shown, g.finish())
        };
        assert_eq!(run(&["It ", "is ", "dry."]), ("It is dry.".into(), String::new()));
        assert_eq!(run(&["{\"to", "ol\": 1}"]), (String::new(), "{\"tool\": 1}".into()));
        assert_eq!(run(&["``", "`json\n{}"]), (String::new(), "```json\n{}".into()));
        assert_eq!(run(&["One moment. ", "<tool", "_call>{}"]), ("One moment. ".into(), "<tool_call>{}".into()));
        assert_eq!(run(&["a < b", " and <b>"]), ("a < b and <b>".into(), String::new()));
        assert_eq!(run(&["ಹಂಪಿ", "ಯಲ್ಲಿ <"]), ("ಹಂಪಿಯಲ್ಲಿ ".into(), "<".into()));
    }

    #[test]
    fn thinking_never_leaks() {
        for parts in [vec!["<think>secret</think>Hello"], vec!["<thi", "nk>sec", "ret</th", "ink>Hel", "lo"], vec!["Hel", "lo<think>", "x"]] {
            let mut f = ThinkFilter::default();
            let out: String = parts.iter().map(|p| f.push(p)).collect();
            assert_eq!(out, "Hello", "{parts:?}");
        }
        assert_eq!(ThinkFilter::default().push("a < b"), "a < b");
        // Some answers begin in the middle of it. Whoever knows that isn't shown any.
        let read = |inside: bool, cut: bool, parts: &[&str]| {
            let (def, v) = setup("ollama", json!({}));
            let mut r = Reader::new(def.call("chat").unwrap(), &v, inside);
            let shown: String =
                parts.iter().map(|t| r.take(json!({ "message": { "content": t }, "done_reason": if cut { "length" } else { "stop" } }), false).unwrap()).collect();
            let (reply, thought) = r.done();
            (shown, reply.text, thought)
        };
        let (none, hello) = (String::new(), String::from("Hello"));
        // Some servers let a model go on with what it makes others say.
        for parts in [
            &["Hel", "lo<|im_e", "nd|>\n<|im_start|>user\nAnd", " you?"][..],
            &["<|im_start|>Hello<end_of_turn>", "\n<start_of_turn>user"],
            &["Hello\n<tool_response>\nBooked"],
        ] {
            let (shown, text, _) = read(false, false, parts);
            assert_eq!((shown.trim(), text.as_str()), ("Hello", "Hello"), "{parts:?}");
        }
        assert_eq!(read(false, false, &["secret</thi", "nk>\n\nHel", "lo"]), ("secret\n\nHello".into(), hello.clone(), Thought::Inside));
        assert_eq!(read(true, false, &["secret</thi", "nk>\n\nHel", "lo"]), ("\n\nHello".into(), hello.clone(), Thought::Inside));
        assert_eq!(read(true, false, &["Hel", "lo"]), (none.clone(), hello.clone(), Thought::No));
        assert_eq!(read(true, true, &["still thinking"]), (none.clone(), none.clone(), Thought::Inside));
        assert_eq!(read(false, true, &["<think>still thinking"]), (none.clone(), none, Thought::Yes));
        assert_eq!(read(false, false, &["Hello"]), (hello.clone(), hello, Thought::No));
    }

    #[test]
    fn going_round_in_circles() {
        let hear = |begin: &str, again: &str, times: usize| {
            let (def, v) = setup("ollama", json!({}));
            let mut r = Reader::new(def.call("chat").unwrap(), &v, false);
            for (i, t) in std::iter::once(begin).chain(std::iter::repeat_n(again, times)).enumerate() {
                r.take(json!({ "message": { "content": t } }), false).unwrap();
                if r.stuck() {
                    return (r.done().0, i);
                }
            }
            (r.done().0, usize::MAX)
        };
        let (r, after) = hear("A whale swam by. ", "He was a creature of the sea. ", 500);
        assert_eq!((r.text.as_str(), r.cut), ("A whale swam by. He was a creature of the sea.", Cut::Circles));
        assert!(after < 20, "{after}");
        let (r, after) = hear("ಟ್", "ನೆ", 5000);
        assert!(r.text.chars().count() < 5 && after < 100, "{} {after}", r.text);
        assert_eq!(hear("{\"words\": [", "\n", 5000).0.text, "{\"words\": [");
        // Tables have lines, and lists may name the same thing a few times.
        for (again, times) in [("-", 300), ("| --- ", 30), ("0, ", 100), ("Closed on Monday. ", 6)] {
            assert_eq!(hear("", again, times).0.cut, Cut::No, "{again}");
        }
        let rows: String = (0..400).map(|i| format!("{i}, open\n")).collect();
        assert_eq!(circle(&rows), None);
    }

    #[test]
    fn answers_that_were_cut_off() {
        let cut = |id: &str, last: Value| hear(id, &[last]).1.cut == Cut::Long;
        for (id, key, words) in [
            ("ollama", "/done_reason", ["length", "stop"]),
            ("openai", "/choices/0/finish_reason", ["length", "stop"]),
            ("anthropic", "/delta/stop_reason", ["max_tokens", "end_turn"]),
            ("gemini", "/candidates/0/finishReason", ["MAX_TOKENS", "STOP"]),
            ("openai-responses", "/response/incomplete_details/reason", ["max_output_tokens", "content_filter"]),
        ] {
            for (word, expected) in words.iter().zip([true, false]) {
                let chunk = key.split('/').skip(1).collect::<Vec<_>>().into_iter().rev().fold(json!(word), |v, k| if k == "0" { json!([v]) } else { json!({ k: v }) });
                assert_eq!(cut(id, chunk), expected, "{id} {word}");
            }
        }
    }

    #[test]
    fn servers_without_tools() {
        for p in [
            "registry.ollama.ai/library/gemma:2b does not support tools",
            "\"auto\" tool choice requires --enable-auto-tool-choice",
            "tools param requires --jinja flag",
            "No endpoints found that support tool use",
        ] {
            assert!(no_tools(p), "{p}");
        }
        assert!(!no_tools("model not found") && !no_tools("tool call id 7 is unknown"));
    }
}
