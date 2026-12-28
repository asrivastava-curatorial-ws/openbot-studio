//! Shared by the engine's tests: bots written in a few lines, and a host that plays the outside world.
#![allow(dead_code)]

use openbot_core::engine::{Outcome, Reply, ToolCall, Turn};
use openbot_core::expr::Clock;
use openbot_core::table::Table;
use openbot_core::{Bot, Effect, Engine, Event, Input, Packs, Session};
use serde_json::{json, Value};

/// Tuesday, 22 December 2026, 14:30 in India.
pub const NOW: Clock = Clock { unix: 1_797_930_000, offset_min: 330 };

/// Steps as `[flow/]id:type {data}`; wires as `from.port > to`.
pub fn bot(extra: Value, nodes: &[(&str, Value)], edges: &[&str]) -> Bot {
    let mut map = serde_json::Map::new();
    let mut flows = serde_json::Map::new();
    let mut put = |flow: &str, id: &str, kind: &str, data: Value| {
        let mut node = json!({ "id": id, "flow": flow, "type": kind, "data": data });
        // What every step can have is written with a leading underscore.
        for key in ["off", "retry", "pin", "note"] {
            if let Some(v) = node["data"].as_object_mut().and_then(|d| d.remove(&format!("_{key}"))) {
                node[key] = v;
            }
        }
        map.insert(id.into(), node);
    };
    put("main", "start", "start", json!({}));
    for (name, data) in nodes {
        let (path, kind) = name.split_once(':').unwrap();
        let (flow, id) = path.split_once('/').unwrap_or(("main", path));
        if flow != "main" && !flows.contains_key(flow) {
            flows.insert(flow.into(), json!({ "name": flow }));
        }
        put(flow, id, kind, data.clone());
    }
    let edges: serde_json::Map<String, Value> = edges
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let (from, to) = e.split_once(" > ").unwrap();
            let (from, port) = from.split_once('.').unwrap_or((from, "next"));
            (format!("e{i}"), json!({ "id": format!("e{i}"), "from": from, "port": port, "to": to }))
        })
        .collect();
    let mut doc = json!({ "id": "b", "name": "Guide", "languages": ["en", "hi", "kn"], "nodes": map, "edges": edges, "flows": flows });
    for (k, v) in extra.as_object().unwrap() {
        match (&mut doc[k], v) {
            (Value::Object(a), Value::Object(b)) => b.iter().for_each(|(k, v)| {
                a.insert(k.clone(), v.clone());
            }),
            (slot, v) => *slot = v.clone(),
        }
    }
    serde_json::from_value(doc).unwrap()
}

pub fn say(text: &str) -> Value {
    json!({ "texts": [{ "en": text }] })
}

pub type World = Box<dyn FnMut(&Effect) -> Outcome>;

/// A conversation, or a run, with everything outside played by a function.
pub struct Talk {
    pub bot: Bot,
    pub packs: Packs,
    pub session: Session,
    pub model: bool,
    pub tables: Vec<Table>,
    pub secrets: Value,
    pub world: World,
    pub effects: Vec<Effect>,
    pub events: Vec<Event>,
}

/// JavaScript stands in for nothing here: it gives back what it was given.
fn js(src: &str, given: &[(&str, &Value)]) -> Result<Value, String> {
    if src.contains("throw") {
        return Err("it threw".into());
    }
    Ok(json!({ "js": src.trim(), "given": given.iter().map(|(k, v)| (k.to_string(), (*v).clone())).collect::<serde_json::Map<_, _>>() }))
}

impl Talk {
    pub fn new(bot: Bot, world: impl FnMut(&Effect) -> Outcome + 'static) -> Self {
        bot.check().unwrap();
        // What is saved must open again unchanged.
        let again: Bot = serde_json::from_str(&serde_json::to_string(&bot).unwrap()).unwrap();
        assert_eq!(again, bot);
        let packs = Packs::default();
        let session = Engine::new(&bot, &packs, NOW).session("s", "en", 7);
        Talk { bot, packs, session, model: true, tables: vec![], secrets: json!({ "key": "s3cret" }), world: Box::new(world), effects: vec![], events: vec![] }
    }

    pub fn engine(&self) -> Engine<'_> {
        Engine { model: self.model, tables: &self.tables, js: Some(&js), secrets: Some(&self.secrets), ..Engine::new(&self.bot, &self.packs, NOW) }
    }

    /// Sends one input and plays the world until the engine waits. Gives what was shown.
    pub fn send(&mut self, mut input: Input) -> Vec<String> {
        let mut seen = vec![];
        self.events.clear();
        loop {
            let mut session = std::mem::take(&mut self.session);
            let step = self.engine().advance(&mut session, input);
            self.session = session;
            // A server may be started anew between any two steps.
            let saved = serde_json::to_string(&self.session).unwrap();
            assert_eq!(serde_json::from_str::<Session>(&saved).unwrap(), self.session);
            for e in &step.events {
                match e {
                    Event::Message(m) => seen.push(format!("{}{}", m.text, m.image)),
                    Event::Wait(w) if !w.choices.is_empty() => seen.push(format!("<{}>", w.choices.iter().map(|c| c.label.as_str()).collect::<Vec<_>>().join("|"))),
                    Event::Wait(w) if !w.suggest.is_empty() => seen.push(format!("[{}]", w.suggest.join("|"))),
                    Event::Mode { mode } => seen.push(format!("({mode:?})")),
                    Event::Failed { why, .. } => seen.push(format!("failed: {why}")),
                    Event::Answer { status, body, .. } => seen.push(format!("answer {status}: {body}")),
                    _ => {}
                }
            }
            self.events.extend(step.events);
            let Some(effect) = step.effect else { return seen };
            let again: Effect = serde_json::from_str(&serde_json::to_string(&effect).unwrap()).unwrap();
            assert_eq!(again, effect);
            let outcome = self.play(&effect);
            self.effects.push(effect);
            input = Input::Done { outcome };
        }
    }

    fn play(&mut self, effect: &Effect) -> Outcome {
        match effect {
            Effect::Many { list } => Outcome::Many(list.iter().map(|e| (self.world)(e)).collect()),
            e => (self.world)(e),
        }
    }

    pub fn start(&mut self) -> Vec<String> {
        self.send(Input::Start)
    }
    pub fn say(&mut self, text: &str) -> Vec<String> {
        self.send(Input::Text { text: text.into() })
    }
    pub fn run(&mut self, flow: &str, data: Value, values: Value) -> Vec<String> {
        self.send(Input::Run { flow: flow.into(), data, values: values.as_object().cloned().unwrap_or_default() })
    }
    pub fn decide(&mut self, way: &str, note: &str, values: Value) -> Vec<String> {
        self.send(Input::Decide { way: way.into(), by: "Asha".into(), note: note.into(), values })
    }
    pub fn var(&self, name: &str) -> &Value {
        self.session.vars.get(name).unwrap_or(&Value::Null)
    }
    /// What agents did, as `model: …` and `tool name: result`.
    pub fn work(&self) -> Vec<String> {
        let line = |e: &Event| match e {
            Event::Work(w) if w.what == "model" => Some(format!("model: {}{}", w.result, if w.input.is_null() { String::new() } else { w.input.to_string() })),
            Event::Work(w) => Some(format!("{}{}: {}", if w.ok { "" } else { "✗ " }, w.name, w.result)),
            _ => None,
        };
        self.events.iter().filter_map(line).collect()
    }
    pub fn notes(&self) -> Vec<String> {
        self.events.iter().filter_map(|e| if let Event::Trace { note, .. } = e { Some(note.clone()) } else { None }).collect()
    }
}

/// A model's answer: text, or calls as `name {json}`.
pub fn reply(text: &str, calls: &[(&str, Value)]) -> Outcome {
    let calls = calls.iter().map(|(name, input)| ToolCall { name: (*name).into(), input: input.clone(), ..Default::default() }).collect();
    Outcome::Reply(Reply { text: text.into(), calls, tokens: [10, 5], model: "test".into(), ..Default::default() })
}

/// The last thing the model was told, in one line for each turn since the visitor's message.
pub fn told(messages: &[Turn]) -> Vec<String> {
    let from = messages.iter().rposition(|t| t.role == "user").unwrap_or(0);
    messages[from..]
        .iter()
        .map(|t| if t.role == "tool" { format!("{}{}: {}", if t.failed { "✗ " } else { "" }, t.name, t.text) } else { format!("{}: {}", t.role, t.text) })
        .collect()
}
