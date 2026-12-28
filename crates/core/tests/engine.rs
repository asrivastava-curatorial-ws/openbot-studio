//! Drives whole conversations through the engine, with stand-ins for the model and the web.

use openbot_core::engine::{variables, Outcome, Said, Turn};
use openbot_core::expr::Clock;
use openbot_core::search::{chunk, Index, Query as SearchQuery};
use openbot_core::{lint, Bot, Effect, Engine, Event, Input, Packs, Session};
use serde_json::{json, Value};

/// Stands in for the language model.
type Model = fn(&[Turn]) -> Result<String, String>;

struct Chat {
    bot: Bot,
    packs: Packs,
    index: Index,
    model: Option<Model>,
    http: fn(&str, &str, &str) -> (u16, Value),
    session: Session,
    prompts: Vec<Vec<Turn>>,
}

fn bot(nodes: Value, edges: &[&str]) -> Bot {
    let mut map = json!({ "start": { "id": "start", "type": "start" } });
    for n in nodes.as_array().unwrap() {
        map[n["id"].as_str().unwrap()] = n.clone();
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
    serde_json::from_value(json!({
        "id": "b", "name": "Guide", "languages": ["en", "hi", "kn", "as"], "nodes": map, "edges": edges
    }))
    .unwrap()
}

impl Chat {
    fn new(bot: Bot) -> Self {
        bot.check().unwrap();
        let mut chat = Chat {
            bot,
            packs: Packs::default(),
            index: Index::new(vec![]),
            model: None,
            http: |_, _, _| (404, Value::Null),
            session: Session::default(),
            prompts: vec![],
        };
        chat.session = chat.engine().session("s", "en", 7);
        chat
    }
    fn engine(&self) -> Engine<'_> {
        Engine { model: self.model.is_some(), ..Engine::new(&self.bot, &self.packs, Clock::default()) }
    }
    /// Runs one input to rest and returns what the visitor sees, one line per event.
    fn send(&mut self, mut input: Input) -> Vec<String> {
        let mut seen = vec![];
        loop {
            let mut s = std::mem::take(&mut self.session);
            let step = self.engine().advance(&mut s, input);
            self.session = s;
            // Every state must survive being saved and loaded.
            let saved = serde_json::to_string(&self.session).unwrap();
            assert_eq!(serde_json::from_str::<Session>(&saved).unwrap(), self.session);
            for e in step.events {
                match e {
                    Event::Message(Said { role, text, sources, image, .. }) => {
                        let from = sources.first().map(|s| format!(" [{}]", s.name)).unwrap_or_default();
                        let who = if role == "bot" { "" } else { "operator: " };
                        seen.push(format!("{who}{text}{image}{from}"));
                    }
                    Event::Wait(w) if !w.choices.is_empty() => {
                        seen.push(format!("<{}>", w.choices.iter().map(|c| c.label.as_str()).collect::<Vec<_>>().join("|")));
                    }
                    Event::Mode { mode } => seen.push(format!("({mode:?})")),
                    Event::Lang { lang } => seen.push(format!("lang={lang}")),
                    Event::Clear => seen.push("clear".into()),
                    _ => {}
                }
            }
            let outcome = match step.effect {
                None => return seen,
                Some(Effect::Search { query, top, .. }) => Outcome::Hits(self.index.search(SearchQuery {
                    text: &query,
                    filler: &self.packs.filler(&self.session.lang),
                    vector: None,
                    labels: &[],
                    top: top as usize,
                    share: 0.55,
                })),
                Some(Effect::Model { messages, .. }) => {
                    let reply = self.model.expect("no model")(&messages);
                    self.prompts.push(messages);
                    reply.map_or_else(Outcome::Failed, Outcome::Text)
                }
                Some(Effect::Http { method, url, body, .. }) => {
                    let (status, body) = (self.http)(&method, &url, &body);
                    Outcome::Http { status, body }
                }
                Some(other) => panic!("unexpected {other:?}"),
            };
            input = Input::Done { outcome };
        }
    }
    fn start(&mut self) -> Vec<String> {
        self.send(Input::Start)
    }
    fn say(&mut self, text: &str) -> Vec<String> {
        self.send(Input::Text { text: text.into() })
    }
    fn pick(&mut self, id: &str) -> Vec<String> {
        self.send(Input::Choice { id: id.into() })
    }
}

fn say(id: &str, text: &str) -> Value {
    json!({ "id": id, "type": "message", "data": { "texts": [{ "en": text }] } })
}

#[test]
fn questions_are_checked_stored_and_used() {
    let mut c = Chat::new(bot(
        json!([
            { "id": "name", "type": "question", "data": { "text": { "en": "Your name?", "hi": "आपका नाम?" }, "var": "name" } },
            { "id": "age", "type": "question", "data": { "text": { "en": "Your age, {{name}}?" }, "expect": "number", "var": "age", "maxRetries": 1 } },
            { "id": "if", "type": "condition", "data": { "branches": [{ "id": "adult", "expr": "age >= 18" }] } },
            say("adult", "100 rupees"), say("child", "50 rupees"), say("lost", "Never mind"),
        ]),
        &["start > name", "name > age", "age > if", "age.else > lost", "if.adult > adult", "if.else > child"],
    ));
    assert_eq!(c.start(), ["Your name?"]);
    assert_eq!(c.say("Asha"), ["Your age, Asha?"]);
    assert_eq!(c.say("old"), ["Please tell me a number."]);
    assert_eq!(c.say("I am २१ years"), ["100 rupees", "(Ended)"]);
    assert_eq!(c.session.vars["age"], json!(21));
    // Talking again starts over.
    assert_eq!(c.say("hello"), ["Your name?"]);
    c.say("Ravi");
    c.say("x");
    assert_eq!(c.say("y"), ["Never mind", "(Ended)"]);
}

#[test]
fn choices_match_by_button_number_label_and_near_miss() {
    let flow = || {
        bot(
            json!([
                { "id": "q", "type": "question", "data": { "expect": "choice", "var": "hall", "text": { "en": "Which hall?", "kn": "ಯಾವ ವಿಭಾಗ?" }, "choices": [
                    { "id": "eng", "label": { "en": "Engine Hall", "kn": "ಎಂಜಿನ್ ಸಭಾಂಗಣ" } },
                    { "id": "bio", "label": { "en": "Biotech", "kn": "ಜೈವಿಕ ತಂತ್ರಜ್ಞಾನ" }, "synonyms": ["biology", "dna"] },
                ] } },
                say("e", "{{hall}} is on floor 0"), say("b", "{{hall}} is on floor 2"),
            ]),
            &["start > q", "q.eng > e", "q.bio > b"],
        )
    };
    for (said, floor) in [
        ("engine", "Engine Hall is on floor 0"),
        ("2", "Biotech is on floor 2"),
        ("show me the DNA one", "Biotech is on floor 2"),
        ("engin hall please", "Engine Hall is on floor 0"),
    ] {
        let mut c = Chat::new(flow());
        assert_eq!(c.start(), ["Which hall?", "<Engine Hall|Biotech>"]);
        assert_eq!(c.say(said), [floor, "(Ended)"], "{said}");
    }
    let mut c = Chat::new(flow());
    c.start();
    // A reply in Kannada switches language; the stored value stays the default-language label.
    assert_eq!(c.say("ಜೈವಿಕ ತಂತ್ರಜ್ಞಾನ"), ["lang=kn", "Biotech is on floor 2", "(Ended)"]);
    // A text in Kannada names it in Kannada all the same.
    let mut kn = flow();
    if let openbot_core::model::Kind::Message(m) = &mut kn.nodes.get_mut("b").unwrap().kind {
        m.texts[0].insert("kn".into(), "{{hall}} 2ನೇ ಮಹಡಿಯಲ್ಲಿದೆ".into());
    }
    let mut c = Chat::new(kn);
    c.start();
    assert_eq!(c.say("ಜೈವಿಕ ತಂತ್ರಜ್ಞಾನ"), ["lang=kn", "ಜೈವಿಕ ತಂತ್ರಜ್ಞಾನ 2ನೇ ಮಹಡಿಯಲ್ಲಿದೆ", "(Ended)"]);
    assert_eq!(c.session.vars["hall"], "Biotech");
    let mut c = Chat::new(flow());
    c.start();
    assert_eq!(c.pick("bio")[0], "Biotech is on floor 2");
    let mut c = Chat::new(flow());
    c.start();
    assert_eq!(c.say("the canteen"), ["Please choose one of these.", "<Engine Hall|Biotech>"]);
}

#[test]
fn yes_no_email_phone_and_pattern() {
    let ask = |expect: &str, extra: Value| {
        let mut data = json!({ "text": { "en": "?" }, "expect": expect, "var": "v", "maxRetries": 0 });
        data.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        Chat::new(bot(json!([{ "id": "q", "type": "question", "data": data }, say("bad", "bad")]), &["start > q", "q.else > bad"]))
    };
    let run = |expect: &str, said: &str| {
        let mut c = ask(expect, json!({}));
        c.start();
        c.say(said);
        c.session.vars.get("v").cloned()
    };
    assert_eq!(run("yesno", "yes please"), Some(json!(true)));
    assert_eq!(run("yesno", "No, not now"), Some(json!(false)));
    assert_eq!(run("yesno", "perhaps"), None);
    assert_eq!(run("email", "it is asha at example dot org"), Some(json!("asha@example.org")));
    assert_eq!(run("email", "asha@example"), None);
    assert_eq!(run("phone", "+91 98765 43210"), Some(json!("+919876543210")));
    assert_eq!(run("phone", "12"), None);
    assert_eq!(run("number", "about 1,250.5 or so"), Some(json!(1250.5)));
    let mut c = ask("text", json!({ "pattern": "^[A-Z]{3}\\d+$" }));
    c.start();
    assert_eq!(c.say("abc12"), ["(Ended)"]);
    let mut c = ask("text", json!({ "pattern": "^\\d+$" }));
    c.start();
    assert_eq!(c.say("abc"), ["bad", "(Ended)"]);
}

#[test]
fn topics_route_without_a_model_and_with_one() {
    let mut c = Chat::new(bot(
        json!([
            { "id": "r", "type": "route", "data": { "text": { "en": "Ask away" }, "useAi": true, "intents": [
                { "id": "hours", "label": "Opening hours", "phrases": ["opening hours", "when do you open", "ಯಾವಾಗ ತೆರೆಯುತ್ತದೆ"] },
                { "id": "price", "label": "Tickets", "phrases": ["ticket price", "entry fee"] },
            ] } },
            say("h", "9:30 to 6"), say("p", "100 rupees"), say("x", "No idea"),
        ]),
        &["start > r", "r.hours > h", "r.price > p", "r.else > x", "h > r", "p > r", "x > r"],
    ));
    assert_eq!(c.start(), ["Ask away"]);
    assert_eq!(c.say("What are your opening hours today?"), ["9:30 to 6", "Ask away"]);
    assert_eq!(c.say("entry fees?"), ["100 rupees", "Ask away"]);
    assert_eq!(c.say("how costly is it"), ["No idea", "Ask away"]);
    c.model = Some(|m| {
        assert!(m[0].text.contains("2. Tickets"));
        Ok("<think>costly means price</think>2".into())
    });
    assert_eq!(c.say("how costly is it"), ["100 rupees", "Ask away"]);
    c.model = Some(|_| Ok("0".into()));
    assert_eq!(c.say("sing a song"), ["No idea", "Ask away"]);
}

fn guide(ai: Value) -> Chat {
    let mut c = Chat::new(bot(json!([{ "id": "ai", "type": "ai", "data": ai }, say("bye", "Goodbye"), say("sorry", "Ask at the desk")]), &["start > ai", "ai > bye"]));
    let md = "# Founder\nSir M. Visvesvaraya was born in Muddenahalli in 1861. He was an engineer.\n\n# Hours\nThe museum opens at 9:30 am and closes at 6 pm.";
    c.index = Index::new(chunk("d", "guide.pdf", &[(Some(4), md.into())]));
    c
}

#[test]
fn ai_answers_from_notes_and_keeps_going() {
    let mut c = guide(json!({ "keepGoing": true, "instructions": "Be kind to {{bot}} visitors." }));
    c.model = Some(|m| Ok(format!("Reply {}", m.len())));
    assert!(c.start().is_empty());
    assert_eq!(c.say("When does the museum open?"), ["Reply 2 [guide.pdf]"]);
    let prompt = &c.prompts[0];
    assert!(prompt[0].text.contains("Be kind to Guide visitors."));
    assert!(prompt[0].text.contains("Reply in English only"));
    assert!(prompt[0].text.contains("[1] Hours: The museum opens"));
    assert_eq!(prompt[1].text, "When does the museum open?");
    assert_eq!(c.say("Who founded it?").len(), 1);
    // system + (question, answer) + the new question
    assert_eq!(c.prompts[1].len(), 4);
    assert_eq!(c.say("stop at the dome please").len(), 1);
    assert_eq!(c.say("ok bye"), ["Goodbye", "(Ended)"]);
}

#[test]
fn ai_without_a_model_quotes_the_documents() {
    let mut c = guide(json!({ "keepGoing": true }));
    c.start();
    assert_eq!(c.say("When was Visvesvaraya born?"), ["Sir M. Visvesvaraya was born in Muddenahalli in 1861. [guide.pdf]"]);
    assert_eq!(c.say("who won the cricket match"), ["I couldn't find anything about that."]);
    // A follow-up borrows its subject from the message before.
    c.say("Tell me about Visvesvaraya");
    assert!(c.say("born?")[0].contains("1861"));
    c.model = Some(|_| Err("connection refused".into()));
    assert!(c.say("When does the museum close?")[0].contains("closes at 6 pm"));
}

#[test]
fn grounded_ai_never_guesses() {
    let mut c = guide(json!({ "grounded": true, "start": "wait", "fallback": { "en": "Not in my notes" } }));
    c.model = Some(|_| Ok("made up".into()));
    c.start();
    assert_eq!(c.say("what is quantum entanglement"), ["Not in my notes", "Goodbye", "(Ended)"]);
    assert!(c.prompts.is_empty());
}

#[test]
fn knowledge_node_has_found_and_not_found_exits() {
    let mut c = guide(json!({}));
    c.bot = bot(
        json!([
            { "id": "k", "type": "knowledge", "data": { "var": "found" } }, say("more", "Stored: {{len(found) > 0}}"), say("none", "Nope"),
        ]),
        &["start > k", "k > more", "k.else > none"],
    );
    c.start();
    let seen = c.say("museum opens when?");
    assert!(seen[0].contains("9:30 am") && seen[1] == "Stored: true", "{seen:?}");
    c.start();
    assert_eq!(c.say("best pizza in Naples"), ["Nope", "(Ended)"]);
}

#[test]
fn api_calls_escape_inputs_and_save_fields() {
    let mut c = Chat::new(bot(
        json!([
            { "id": "q", "type": "question", "data": { "text": { "en": "Show?" }, "var": "show" } },
            { "id": "api", "type": "api", "data": { "method": "post", "url": "http://localhost/s?q={{show}}", "body": "{\"show\": \"{{show}}\"}",
                "save": [{ "var": "seats", "value": "=response.shows[0].seats" }, { "var": "line", "value": "{{response.shows[0].name}} at {{status}}" }] } },
            say("ok", "{{seats}} seats, {{line}}"), say("err", "Booking is down"),
        ]),
        &["start > q", "q > api", "api > ok", "api.else > err"],
    ));
    c.http = |method, url, body| {
        assert_eq!((method, url), ("POST", "http://localhost/s?q=3D%20%22Dome%22%26x%3D1"));
        assert_eq!(serde_json::from_str::<Value>(body).unwrap()["show"], "3D \"Dome\"&x=1");
        (200, json!({ "shows": [{ "name": "Dome", "seats": 12 }] }))
    };
    c.start();
    assert_eq!(c.say("3D \"Dome\"&x=1"), ["12 seats, Dome at 200", "(Ended)"]);
    assert_eq!(c.session.vars["seats"], json!(12));
    c.http = |_, _, _| (500, Value::Null);
    c.start();
    assert_eq!(c.say("x"), ["Booking is down", "(Ended)"]);
}

#[test]
fn people_can_take_over_and_hand_back() {
    let mut c = Chat::new(bot(
        json!([{ "id": "h", "type": "handoff", "data": {} }, say("back", "I'm back"), say("busy", "Everyone is busy")]),
        &["start > h", "h > back", "h.else > busy"],
    ));
    assert_eq!(c.start(), ["Connecting you to one of our staff…", "(Human)"]);
    assert!(c.say("hello?").is_empty());
    assert_eq!(c.send(Input::Operator { text: "Hi, Ravi here".into() }), ["operator: Hi, Ravi here"]);
    assert_eq!(c.send(Input::Resume { replied: true }), ["(Bot)", "I'm back", "(Ended)"]);
    c.start();
    assert_eq!(c.send(Input::Resume { replied: false }), ["(Bot)", "Everyone is busy", "(Ended)"]);
}

#[test]
fn staff_can_step_in_and_visitors_can_interrupt() {
    let mut c =
        Chat::new(bot(json!([{ "id": "q", "type": "question", "data": { "text": { "en": "Name?" }, "var": "n" } }, say("m", "Hi {{n}}")]), &["start > q", "q > m"]));
    c.start();
    assert_eq!(c.send(Input::TakeOver), ["(Human)"]);
    assert!(c.say("are you real?").is_empty());
    assert_eq!(c.send(Input::Resume { replied: true }), ["(Bot)", "Name?"]);
    assert_eq!(c.say("Asha"), ["Hi Asha", "(Ended)"]);
    assert_eq!(c.send(Input::TakeOver), ["(Human)"]);
    assert_eq!(c.send(Input::Resume { replied: true }), ["(Bot)", "(Ended)"]);

    let mut c = guide(json!({ "keepGoing": true, "useKnowledge": false }));
    c.model = Some(|_| Ok(String::new()));
    c.start();
    let mut s = c.session.clone();
    c.model = Some(|_| unreachable!());
    let step = c.engine().advance(&mut s, Input::Text { text: "long story".into() });
    assert!(matches!(step.effect, Some(Effect::Model { .. })));
    let mut quiet = s.clone();
    let step = c.engine().advance(&mut quiet, Input::Done { outcome: Outcome::Stopped(String::new()) });
    assert!(!step.events.iter().any(|e| matches!(e, Event::Message(_))), "nothing was said, so nothing is shown");
    let step = c.engine().advance(&mut s, Input::Done { outcome: Outcome::Stopped("Once upon".into()) });
    assert!(step.events.iter().any(|e| matches!(e, Event::Message(m) if m.text == "Once upon")));
}

#[test]
fn languages_switch_by_picker_script_and_flow() {
    let mut c = Chat::new(bot(
        json!([
            { "id": "hi", "type": "message", "data": { "texts": [{ "en": "Welcome", "hi": "स्वागत है", "kn": "ಸ್ವಾಗತ" }] } },
            { "id": "q", "type": "question", "data": { "text": { "en": "Which language?", "kn": "ಯಾವ ಭಾಷೆ?" }, "expect": "choice", "var": "lang",
                "choices": [{ "id": "a", "label": { "en": "English" }, "value": "en" }, { "id": "b", "label": { "en": "हिन्दी" }, "value": "hi" }] } },
            { "id": "bye", "type": "message", "data": { "texts": [{ "en": "Thanks", "hi": "धन्यवाद" }] } },
        ]),
        &["start > hi", "hi > q", "q.a > bye", "q.b > bye"],
    ));
    c.start();
    // Nobody has spoken yet, so the greeting is repeated in the new language.
    assert_eq!(c.send(Input::Lang { lang: "kn".into() })[..4], ["lang=kn", "clear", "ಸ್ವಾಗತ", "ಯಾವ ಭಾಷೆ?"]);
    assert!(c.send(Input::Lang { lang: "ta".into() }).is_empty());
    assert_eq!(c.say("हिन्दी"), ["lang=hi", "धन्यवाद", "(Ended)"]);
    assert_eq!(variables(&c.session)["lang"], "hi");
}

#[test]
fn loops_that_never_wait_are_stopped() {
    let mut c = Chat::new(bot(json!([say("a", ""), say("b", "")]), &["start > a", "a > b", "b > a"]));
    assert_eq!(c.start(), ["(Ended)"]);
}

#[test]
fn set_variables_and_pick_variants() {
    let mut c = Chat::new(bot(
        json!([
            { "id": "s", "type": "set", "data": { "items": [{ "var": "n", "value": "=default(n, 0) + 1" }, { "var": "who", "value": "{{bot}} #{{n}}" }] } },
            { "id": "m", "type": "message", "data": { "texts": [{ "en": "A {{who}}" }, { "en": "B {{who}}" }, { "en": "C {{who}}" }] } },
        ]),
        &["start > s", "s > m"],
    ));
    let seen: std::collections::BTreeSet<String> = (0..40).map(|_| c.start()[0].chars().take(1).collect()).collect();
    assert_eq!(seen.len(), 3);
    assert_eq!(c.session.vars["n"], json!(40));
}

#[test]
fn problems_are_found_before_publishing() {
    let b = bot(
        json!([
            say("a", "Hi {{nmae}}"), say("orphan", "x"),
            { "id": "c", "type": "condition", "data": { "branches": [{ "id": "x", "expr": "age >" }] } },
            { "id": "q", "type": "question", "data": { "expect": "choice", "var": "2bad", "text": { "en": "?", "hi": "?", "kn": "?", "as": "?" } } },
            { "id": "api", "type": "api", "data": { "url": "ftp://x" } },
        ]),
        &["start > a", "a > c", "c.x > q", "c.else > api"],
    );
    let issues = lint::check(&b);
    let has = |node: &str, error: bool, text: &str| {
        assert!(issues.iter().any(|i| i.node.as_deref() == Some(node) && i.error == error && i.text.contains(text)), "{node}: {text}\n{issues:#?}");
    };
    has("a", false, "Nothing sets \"nmae\"");
    has("a", false, "not translated into: hi, kn, as");
    has("orphan", false, "Nothing leads here");
    has("c", true, "expected a value");
    has("q", true, "at least one choice");
    has("q", true, "can't be a variable name");
    has("api", true, "must start with http");
    assert!(issues[0].error);
}

#[test]
fn documents_round_trip_and_reject_nonsense() {
    let b = openbot_core::engine::blank("x", "Test", "kn");
    let text = serde_json::to_string(&b).unwrap();
    assert_eq!(serde_json::from_str::<Bot>(&text).unwrap(), b);
    b.check().unwrap();
    let mut bad: Value = serde_json::from_str(&text).unwrap();
    bad["nodes"]["hello"]["type"] = "teleport".into();
    assert!(serde_json::from_value::<Bot>(bad).unwrap_err().to_string().contains("unknown type"));
    let mut none = b.clone();
    none.nodes.remove("start");
    assert!(none.check().is_err());
}

#[test]
fn spoken_messages_are_also_matched_by_sound() {
    let route = json!({ "id": "r", "type": "route", "data": { "intents": [
        { "id": "way", "label": "Way", "phrases": ["ಶೌಚಾಲಯ ಎಲ್ಲಿದೆ"] },
        { "id": "price", "label": "Price", "phrases": ["ಟಿಕೆಟ್ ಬೆಲೆ"] },
    ] } });
    let ask = json!({ "id": "q", "type": "question", "data": { "text": { "en": "Which hall?" }, "expect": "choice", "var": "hall",
        "choices": [{ "id": "e", "label": { "kn": "ಎಂಜಿನ್ ಭವನ" } }, { "id": "s", "label": { "kn": "ಬಾಹ್ಯಾಕಾಶ ಭವನ" } }] } });
    let flow =
        || Chat::new(bot(json!([route, ask, say("way", "Ground floor"), say("price", "75 rupees")]), &["start > r", "r.way > way", "r.price > price", "r.else > q"]));
    let garbled = "ಶೌ ಚಾಲೆಹೆ ಎಲಿ ದೆ";
    let mut c = flow();
    c.session.lang = "kn".into();
    c.start();
    assert_eq!(c.send(Input::Spoken { text: garbled.into() })[0], "Ground floor");
    // Typed text is taken as it is written.
    let mut c = flow();
    c.session.lang = "kn".into();
    c.start();
    assert_ne!(c.say(garbled)[0], "Ground floor");
    c.send(Input::Spoken { text: "ಬಾಹಕಾಶ ಬವನ".into() });
    assert_eq!(c.session.vars["hall"], "ಬಾಹ್ಯಾಕಾಶ ಭವನ");
}
