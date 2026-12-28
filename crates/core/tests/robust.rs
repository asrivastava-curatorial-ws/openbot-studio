//! Nothing that visitors write or press may stop a bot. In an exported website a crash would end the chat
//! for good, and on a server that conversation.

use openbot_core::engine::{Outcome, Reply, ToolCall};
use openbot_core::expr::Clock;
use openbot_core::table::{numbered, work, Changes, Row, Table, Work};
use openbot_core::{Bot, Effect, Engine, Input, Mode, Packs, Session};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

/// Things people paste, mistype or try.
const ODD: &[&str] = &[
    "",
    " ",
    "\n\n",
    "0",
    "-1",
    "+",
    ".",
    ",",
    "-",
    "99999999999999999999999999",
    "1e999",
    "NaN",
    "½",
    "٣",
    "१२३",
    "๑๒",
    "31/02/2026",
    "2026-13-45",
    "0000-00-00",
    "29.2.2027",
    "1/1/99999",
    "99:99",
    "24:00",
    "12am",
    "0:60 pm",
    "25 o'clock",
    "\0",
    "\u{200B}\u{200D}",
    "\u{202E}abc",
    "👩‍👩‍👧‍👦",
    "🇮🇳🇮🇳",
    "e\u{301}\u{301}\u{301}\u{301}",
    "\u{94D}\u{94D}",
    "ക്ഷ്",
    "ß",
    "İI",
    "ŉ",
    "ﬁ",
    "㍿",
    "𝟙𝟚",
    "{{secrets.key}}",
    "{{",
    "}}{",
    "=1+",
    "\"",
    "'; DROP TABLE rows; --",
    "<script>alert(1)</script>",
    "@",
    "a@b",
    "a@b.c",
    "x@y.example",
    "+91 98",
    "+91 98765 43210",
    "https://",
    "http://[::1",
    "yes no maybe",
    "1,2,3,4,5,6,7,8,9",
    "1st 2nd 3rd",
    "last",
    "the second one",
    "tomorrow",
    "in 99999999 weeks",
    "in 3 weeks",
    "next friday half past",
    "28 feb",
    "yesterday tomorrow today",
    "one hundred twenty three thousand",
    "Mr. O'Neil-Smith III",
    "…",
    "a,b;c|d",
    "\\",
    "\\u0000",
    "%s%n",
    "../../etc/passwd",
    "null",
    "true",
    "[]",
    "{}",
    "[1,",
    "12:30 on 5 may for 2 people, name Asha, 9876543210",
];

/// Numbers that look random but are the same every time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % sides.max(1)
    }
    fn one<'a, T: ?Sized>(&mut self, of: &[&'a T]) -> &'a T {
        of[self.roll(of.len())]
    }
}

/// Something a visitor might write, made of ordinary phrases of a language and odd ones.
fn phrase(dice: &mut Dice, usual: &[&str]) -> String {
    let mut out = String::new();
    for _ in 0..=dice.roll(4) {
        out.push_str(if dice.roll(3) == 0 { dice.one(ODD) } else { dice.one(usual) });
        out.push_str(dice.one(&[" ", " ", "", ", ", "\n"]));
    }
    match dice.roll(12) {
        // Cut off in the middle, or far too long.
        0 => out.chars().take(dice.roll(9)).collect(),
        1 => out.repeat(1 + dice.roll(40)),
        _ => out,
    }
}

/// What a host may answer, good and bad.
fn answer(dice: &mut Dice, e: &Effect, tables: &mut HashMap<String, (Table, Vec<Row>)>) -> Outcome {
    if dice.roll(6) == 0 {
        return dice_failure(dice);
    }
    match e {
        Effect::Table { table, op, filters, values, sort, descending, top } => {
            let Some((t, rows)) = tables.get_mut(table) else { return Outcome::Failed("no such table".into()) };
            let w = Work { op: op.clone(), filters: filters.clone(), values: values.clone(), sort: sort.clone(), descending: *descending, top: *top as usize };
            let next = rows.iter().map(|r| r.n).max().unwrap_or(0) + 1;
            let (result, changes): (Value, Changes) = work(rows, &t.columns, &w, next);
            changes.apply(rows);
            Outcome::Value(result)
        }
        Effect::Many { list } => match dice.roll(8) {
            // Too few, too many, or none at all.
            0 => Outcome::Many(vec![]),
            1 => Outcome::Many(vec![Outcome::Value(Value::Null); 9]),
            _ => Outcome::Many(list.iter().map(|e| answer(dice, e, tables)).collect()),
        },
        Effect::Model { tools, .. } if !tools.is_empty() && dice.roll(3) > 0 => {
            let odd = [
                json!({}),
                Value::Null,
                json!("{\"people\": 3}"),
                json!([1]),
                json!({ "#unreadable": "{" }),
                json!({ "id": 1, "people": "x", "query": "", "task": "help", "reason": "r", "way": "done", "fact": "likes 🚂", "city": "Hampi" }),
            ];
            let calls = (0..=dice.roll(3)).map(|_| {
                let name = if dice.roll(6) == 0 { "nope".into() } else { tools[dice.roll(tools.len())].name.clone() };
                // Mostly what was asked for, so that it gets somewhere.
                let known: Map<String, Value> = tools
                    .iter()
                    .find(|t| t.name == name)
                    .and_then(|t| t.schema["properties"].as_object())
                    .into_iter()
                    .flatten()
                    .map(|(k, rule)| {
                        let v = rule["enum"].get(0).cloned().unwrap_or_else(|| match rule["type"].as_str() {
                            Some("integer" | "number") => dice.roll(5).into(),
                            Some("boolean") => true.into(),
                            _ => dice.one(ODD).into(),
                        });
                        (k.clone(), v)
                    })
                    .collect();
                let input = if dice.roll(3) == 0 { odd[dice.roll(odd.len())].clone() } else { known.into() };
                ToolCall { id: if dice.roll(4) == 0 { "same".into() } else { String::new() }, name, input, keep: Value::Null }
            });
            Outcome::Reply(Reply { calls: calls.collect(), text: dice.one(&["", "One moment."]).into(), ..Default::default() })
        }
        Effect::Model { .. } => {
            Outcome::Text(dice.one(&["Hello [1] there. [99]", "", "```json\n{\"a\":1}\n```", "Two\n\nlines…", "{\"day\":\"2026-12-24\",\"people\":2}"]).into())
        }
        Effect::Http { .. } => {
            Outcome::Http { status: [200, 404, 500][dice.roll(3)], body: [json!({ "a": [1, null] }), json!("text"), Value::Null][dice.roll(3)].clone() }
        }
        Effect::Search { .. } => Outcome::Hits(vec![]),
        _ => Outcome::Value([json!({ "rest": 1 }), json!(3), Value::Null][dice.roll(3)].clone()),
    }
}

fn dice_failure(dice: &mut Dice) -> Outcome {
    [Outcome::Failed("The host said no.".into()), Outcome::Stopped("Half a sent".into()), Outcome::Value(Value::Null), Outcome::Hits(vec![])][dice.roll(4)].clone()
}

fn input(dice: &mut Dice, usual: &[&str], choices: &[String], langs: &[String]) -> Input {
    match dice.roll(21) {
        15 => Input::Leave,
        16 => Input::Decide { way: dice.one(&["yes", "no", "x"]).into(), by: String::new(), note: String::new(), values: json!({ "day": "2026-12-24" }) },
        17 => Input::Resume { replied: dice.roll(2) == 0 },
        18 => Input::Operator { text: phrase(dice, usual) },
        19 => Input::TakeOver,
        0 => Input::Choice { id: phrase(dice, usual) },
        1..=4 if !choices.is_empty() => Input::Choice { id: choices[dice.roll(choices.len())].clone() },
        5 => Input::Spoken { text: phrase(dice, usual) },
        6 => Input::File { url: "asset:x".into(), name: dice.one(ODD).into(), mime: "image/png".into(), size: 9 },
        7 => Input::Place { lat: [12.97, f64::MAX, -91.0][dice.roll(3)], lon: 77.59 },
        8 => Input::Lang { lang: if dice.roll(3) == 0 { "xx".into() } else { langs[dice.roll(langs.len())].clone() } },
        9 => Input::Event { name: "idle".into(), data: Value::Null },
        _ => Input::Text { text: phrase(dice, usual) },
    }
}

/// Lets an unruly visitor talk to a bot for a while.
fn pester(bot: &Bot, tables: &[Table], packs: &Packs, lang: &str, seed: u64, turns: usize) {
    let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) + 1);
    let pack = packs.get(lang);
    let doc = serde_json::to_value(&bot.nodes).unwrap();
    let own = strings(&doc);
    let dates: Vec<&String> = pack.dates.iter().flat_map(|d| d.months.iter().chain(&d.days).chain(&d.near).chain(&d.units)).collect();
    let usual: Vec<&str> = [&pack.yes, &pack.no, &pack.exit, &pack.greet, &pack.thank]
        .into_iter()
        .flatten()
        .chain(own)
        .chain(dates)
        .map(String::as_str)
        .chain(["2", "10:30", "24 December 2026", "Asha Rao", "9876543210"])
        .collect();
    let mut kept: HashMap<String, (Table, Vec<Row>)> = tables.iter().map(|t| (t.id.clone(), (t.clone(), numbered(t.rows.clone())))).collect();
    let mut session = Engine::new(bot, packs, Clock { unix: 1_797_930_000, offset_min: 330 }).session("s", lang, seed);
    let mut next = Input::Start;
    for turn in 0..turns {
        let clock = Clock { unix: 1_797_930_000 + turn as i64 * [1, 60, 90_000][dice.roll(3)], offset_min: 330 };
        let mut steps = 0;
        let choices: Vec<String> = loop {
            let engine = Engine { model: seed % 4 != 1, tables, ..Engine::new(bot, packs, clock) };
            let step = engine.advance(&mut session, next);
            // Whatever happened, the conversation can be put away and taken up again.
            let saved = serde_json::to_string(&session).unwrap();
            session = serde_json::from_str::<Session>(&saved).unwrap();
            let offered = engine.waiting(&session).choices;
            let Some(effect) = step.effect else { break offered.into_iter().map(|c| c.id).collect() };
            next = Input::Done { outcome: answer(&mut dice, &effect, &mut kept) };
            steps += 1;
            assert!(steps < 500, "it never comes to an end");
        };
        next = if session.mode == Mode::Ended || dice.roll(40) == 0 { Input::Start } else { input(&mut dice, &usual, &choices, &bot.languages) };
    }
}

/// Agents with every kind of tool, that ask for permission, each other and colleagues, and never stop.
#[test]
fn agents_survive_anything() {
    let packs = Packs::default();
    let schema = json!({ "type": "object", "properties": { "city": { "type": "string" }, "n": { "type": "integer", "minimum": 1 } }, "required": ["city"] });
    let uses = |ask: &str| {
        json!([
            { "id": "tool:web", "ask": ask }, { "id": "tool:js" }, { "id": "tool:mail", "ask": "staff" }, { "id": "tool:mcp", "most": 2 }, { "id": "flow:price" },
            { "id": "table:t", "may": ["find", "add", "change", "remove"], "ask": ask }, { "id": "ask:a" }, { "id": "ask:b" }, { "id": "over:a" }, { "id": "over:b" }, { "id": "person" }, { "id": "memory" },
        ])
    };
    let agent = |ask: &str, more: Value| {
        let mut a = json!({ "name": "Asha", "about": "helps", "documents": "tool", "uses": uses(ask), "rounds": 6, "memory": 2000, "results": [{ "name": "day", "kind": "date" }], "exits": [{ "id": "x", "name": "done" }] });
        a.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        a
    };
    let doc = json!({
        "id": "b", "name": "All", "languages": ["en", "kn"],
        "agents": { "a": agent("visitor", json!({})), "b": agent("", json!({ "documents": "first", "exits": [], "results": [] })) },
        "tools": {
            "web": { "name": "Weather", "url": "https://x.example/{{input.city}}", "schema": schema, "read": "response.a", "error": "status > 300" },
            "js": { "name": "Work out", "kind": "code", "code": "return 1", "schema": schema },
            "mail": { "name": "Write", "kind": "email" },
            "mcp": { "name": "ಹುಡುಕು", "kind": "mcp", "server": "m", "tool": "t", "schema": schema },
        },
        "flows": { "price": { "name": "Price", "about": "Works out a price", "inputs": [{ "name": "people", "kind": "number" }], "output": "total" } },
        "nodes": {
            "start": { "id": "start", "type": "start", "data": {} },
            "ag": { "id": "ag", "type": "agent", "data": { "agent": "a" } },
            "ap": { "id": "ap", "type": "approve", "data": { "fields": [{ "id": "d", "var": "day", "expect": "date" }] } },
            "s": { "id": "s", "flow": "price", "type": "start", "data": { "on": "phrases", "phrases": ["what does it cost"] } },
            "q": { "id": "q", "flow": "price", "type": "question", "data": { "text": { "en": "How many?" }, "expect": "number", "var": "people" } },
            "c": { "id": "c", "flow": "price", "type": "set", "data": { "items": [{ "var": "total", "value": "=people * 75" }] } },
        },
        "edges": {
            "1": { "id": "1", "from": "start", "port": "next", "to": "ag" }, "2": { "id": "2", "from": "ag", "port": "next", "to": "ap" }, "3": { "id": "3", "from": "ag", "port": "x", "to": "ap" },
            "4": { "id": "4", "from": "ap", "port": "yes", "to": "ag" }, "5": { "id": "5", "from": "ap", "port": "else", "to": "ag" }, "6": { "id": "6", "from": "s", "port": "next", "to": "q" }, "7": { "id": "7", "from": "q", "port": "next", "to": "c" },
        },
    });
    let bot: Bot = serde_json::from_value(doc).unwrap();
    bot.check().unwrap();
    let tables: Vec<Table> = serde_json::from_value(json!([{ "id": "t", "name": "Bookings", "columns": [{ "name": "name" }, { "name": "seats", "kind": "number" }, { "name": "day", "kind": "date" }], "rows": [{ "name": "Asha", "seats": 2 }] }])).unwrap();
    for seed in 0..rounds() * 60 {
        pester(&bot, &tables, &packs, "en", seed, 40);
    }
}

/// Every text in a step's settings.
fn strings(v: &Value) -> Vec<&String> {
    match v {
        Value::String(s) if !s.is_empty() => vec![s],
        Value::Array(a) => a.iter().flat_map(strings).collect(),
        Value::Object(m) => m.values().flat_map(strings).collect(),
        _ => vec![],
    }
}

fn rounds() -> u64 {
    // More of them: OPENBOT_ROUNDS=500 cargo test --release -p openbot-core --test robust
    std::env::var("OPENBOT_ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(1)
}

#[test]
fn the_templates_survive_anything() {
    let packs = Packs::default();
    for file in [
        include_str!("../../../examples/document-helper.json"),
        include_str!("../../../examples/front-desk.json"),
        include_str!("../../../examples/museum-guide.json"),
        include_str!("../../../examples/science-quiz.json"),
        include_str!("../../../examples/show-booking.json"),
        include_str!("../../../examples/visitor-feedback.json"),
    ] {
        let file: Value = serde_json::from_str(file).unwrap();
        let tables: Vec<Table> = file.get("tables").map(|t| serde_json::from_value(t.clone()).unwrap()).unwrap_or_default();
        let bot: Bot = serde_json::from_value(file.get("bot").unwrap_or(&file).clone()).unwrap();
        for seed in 0..rounds() * 4 {
            pester(&bot, &tables, &packs, &bot.languages[seed as usize % bot.languages.len()], seed, 40);
        }
    }
}

/// One question of every kind, alone and in a form, in every language there is.
#[test]
fn every_question_survives_every_language() {
    let packs = Packs::default();
    let all: Vec<String> = packs.all().map(|p| p.code.clone()).collect();
    let kinds = ["text", "number", "email", "phone", "date", "time", "rating", "yesno", "choice", "choices", "file", "location", "url", "entity:show"];
    let question = |i: usize| {
        let limits = [("", ""), ("=today()", "=add_days(today(), 30)"), ("3", "5"), ("09:00", "17:30")][i % 4];
        json!({
            "id": format!("f{i}"), "label": { "en": kinds[i] }, "text": { "en": "Tell me" }, "expect": kinds[i], "var": format!("v{i}"), "min": limits.0, "max": limits.1,
            "pattern": if i == 0 { "^[a-z]+\\d*$" } else { "" }, "optional": i.is_multiple_of(3), "skipKnown": i.is_multiple_of(2), "fromMessage": i == 0, "listLabel": "name",
            "choices": [{ "id": "a", "label": { "en": "Tea" } }, { "id": "b", "label": { "en": "Coffee" }, "synonyms": ["kaapi"] }, { "id": "c", "label": { "en": "10 rupees" } }],
            "list": if i == 9 { "[{\"name\": \"3D film\"}, {\"name\": \"\"}, {\"name\": 7}]" } else { "" },
        })
    };
    let last = kinds.len();
    let mut nodes = Map::from_iter([("start".to_string(), json!({ "id": "start", "flow": "main", "type": "start", "data": {} }))]);
    let mut edges = Map::new();
    let mut wire = |from: &str, port: &str, to: String| {
        let id = format!("e{}", edges.len());
        edges.insert(id.clone(), json!({ "id": id, "from": from, "port": port, "to": to }));
    };
    wire("start", "next", "q0".into());
    for i in 0..last {
        nodes.insert(format!("q{i}"), json!({ "id": format!("q{i}"), "flow": "main", "type": "question", "data": question(i) }));
        wire(&format!("q{i}"), "next", format!("q{}", i + 1));
        wire(&format!("q{i}"), "else", format!("q{}", i + 1));
    }
    let form = json!({ "text": { "en": "A few questions" }, "fields": (0..last).map(question).collect::<Vec<_>>(), "useAi": true, "confirm": true, "var": "all" });
    nodes.insert(format!("q{last}"), json!({ "id": format!("q{last}"), "flow": "main", "type": "form", "data": form }));
    wire(&format!("q{last}"), "next", "q0".into());
    wire(&format!("q{last}"), "else", "q3".into());
    let shows = json!({ "show": { "name": "show", "values": [{ "value": "dome", "label": { "en": "Dome show" }, "words": ["planetarium", "तारामंडल"] }, { "label": { "en": "3D film" } }] } });
    let mut bot: Bot = serde_json::from_value(json!({ "id": "b", "name": "All", "entities": shows, "nodes": nodes, "edges": edges })).unwrap();
    for (i, lang) in all.iter().enumerate() {
        bot.languages = vec!["en".into(), lang.clone(), all[(i + 1) % all.len()].clone()];
        bot.languages.dedup();
        bot.check().unwrap();
        for round in 0..rounds() {
            pester(&bot, &[], &packs, lang, i as u64 * 1000 + round, 40);
        }
    }
}
