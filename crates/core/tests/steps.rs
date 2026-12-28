//! Flows that call each other, forms, lists, tables and everything else beyond simple talk.

use openbot_core::engine::{Frame, Meaning, Outcome, Why};
use openbot_core::expr::Clock;
use openbot_core::{lint, Bot, Effect, Engine, Event, Input, Mode, Packs, Session};
use serde_json::{json, Value};

mod common;
use common::{bot, say, NOW};

type Host = fn(&Effect) -> Outcome;

struct Chat {
    bot: Bot,
    packs: Packs,
    session: Session,
    model: bool,
    host: Host,
    clock: Clock,
    effects: Vec<Effect>,
    events: Vec<Event>,
}

fn none(e: &Effect) -> Outcome {
    panic!("unexpected {e:?}")
}

impl Chat {
    fn new(bot: Bot) -> Self {
        bot.check().unwrap();
        // What is saved must open again unchanged.
        let again: Bot = serde_json::from_str(&serde_json::to_string(&bot).unwrap()).unwrap();
        assert_eq!(again, bot);
        let packs = Packs::default();
        let session = Engine::new(&bot, &packs, NOW).session("s", "en", 7);
        Chat { bot, packs, session, model: false, host: none, clock: NOW, effects: vec![], events: vec![] }
    }
    fn with(mut self, host: Host) -> Self {
        self.host = host;
        self
    }
    fn send(&mut self, mut input: Input) -> Vec<String> {
        let mut seen = vec![];
        self.events.clear();
        loop {
            let engine = Engine { model: self.model, ..Engine::new(&self.bot, &self.packs, self.clock) };
            let step = engine.advance(&mut self.session, input);
            let saved = serde_json::to_string(&self.session).unwrap();
            assert_eq!(serde_json::from_str::<Session>(&saved).unwrap(), self.session);
            for e in &step.events {
                match e {
                    Event::Message(m) => {
                        let links: String = m.links.iter().map(|l| format!(" ({} {})", l.label, l.url)).collect();
                        seen.push(format!("{}{}{links}", m.text, m.image));
                    }
                    Event::Wait(w) if !w.choices.is_empty() => seen.push(format!("<{}>", w.choices.iter().map(|c| c.label.as_str()).collect::<Vec<_>>().join("|"))),
                    Event::Wait(w) if !w.suggest.is_empty() => seen.push(format!("[{}]", w.suggest.join("|"))),
                    Event::Mode { mode } => seen.push(format!("({mode:?})")),
                    Event::Lang { lang } => seen.push(format!("lang={lang}")),
                    _ => {}
                }
            }
            self.events.extend(step.events);
            let Some(effect) = step.effect else { return seen };
            let outcome = (self.host)(&effect);
            self.effects.push(effect);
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
    fn var(&self, name: &str) -> &Value {
        &self.session.vars[name]
    }
}

#[test]
fn flows_call_each_other_and_come_back_with_a_result() {
    let mut c = Chat::new(bot(
        json!({}),
        &[
            ("book:flow", json!({ "flow": "booking", "values": [{ "var": "hall", "value": "Dome" }] })),
            ("ok:message", say("Booked {{seats}} in the {{hall}}")),
            ("no:message", say("Maybe later")),
            ("booking/b:start", json!({})),
            ("booking/seats:question", json!({ "text": { "en": "How many seats in the {{hall}}?" }, "expect": "number", "var": "seats" })),
            ("booking/many:condition", json!({ "branches": [{ "id": "big", "expr": "seats > 50" }] })),
            ("booking/full:end", json!({ "back": true, "exit": "full", "text": { "en": "Too many." } })),
            ("booking/done:end", json!({ "back": true })),
        ],
        &["start > book", "book > ok", "book.full > no", "b > seats", "seats > many", "many.big > full", "many.else > done"],
    ));
    assert_eq!(c.bot.exits("booking"), ["full"]);
    assert_eq!(c.start(), ["How many seats in the Dome?"]);
    assert_eq!(c.session.stack, [Frame { node: "book".into(), why: Why::Call }]);
    assert_eq!(c.say("twenty five please"), ["Booked 25 in the Dome", "(Ended)"]);
    c.start();
    assert_eq!(c.say("120"), ["Too many.", "Maybe later", "(Ended)"]);
    assert!(lint::check(&c.bot).iter().all(|i| !i.error), "{:?}", lint::check(&c.bot));
}

#[test]
fn a_flow_that_simply_stops_goes_back_too_and_a_jump_does_not() {
    let nodes = |back: bool| {
        bot(
            json!({}),
            &[("go:flow", json!({ "flow": "f", "back": back })), ("after:message", say("after")), ("f/s:start", json!({})), ("f/hi:message", say("inside"))],
            &["start > go", "go > after", "s > hi"],
        )
    };
    assert_eq!(Chat::new(nodes(true)).start(), ["inside", "after", "(Ended)"]);
    assert_eq!(Chat::new(nodes(false)).start(), ["inside", "(Ended)"]);
}

fn asks_for_help() -> Bot {
    bot(
        json!({}),
        &[
            ("name:question", json!({ "text": { "en": "Your name?" }, "var": "name" })),
            ("age:question", json!({ "text": { "en": "Your age?" }, "expect": "number", "var": "age" })),
            ("end:message", say("Done, {{name}}")),
            ("help/h:start", json!({ "on": "phrases", "phrases": ["I need help", "help me"] })),
            ("help/m:message", say("Here is some help.")),
            ("ping/p:start", json!({ "on": "event", "event": "closing" })),
            ("ping/pm:message", say("We close in {{event.minutes}} minutes.")),
            ("nudge/i:start", json!({ "on": "idle", "after": 30 })),
            ("nudge/im:message", say("Are you still there?")),
        ],
        &["start > name", "name > age", "age > end", "h > m", "p > pm", "i > im"],
    )
}

#[test]
fn visitors_can_interrupt_and_carry_on() {
    let mut c = Chat::new(asks_for_help());
    c.start();
    // A name that merely contains a phrase is still a name.
    assert_eq!(c.say("Help me"), ["Here is some help.", "Your name?"]);
    assert_eq!(c.say("Asha"), ["Your age?"]);
    assert_eq!(c.say("what"), ["Please tell me a number."]);
    assert_eq!(c.say("please help me"), ["Here is some help.", "Your age?"]);
    assert_eq!(c.session.tries, 1, "the first wrong answer still counts");
    assert_eq!(c.say("31"), ["Done, Asha", "(Ended)"]);
}

#[test]
fn events_and_silence_start_flows() {
    let mut c = Chat::new(asks_for_help());
    c.start();
    let patience = |c: &Chat| Engine::new(&c.bot, &c.packs, NOW).patience(&c.session);
    assert_eq!(patience(&c), Some(30));
    assert_eq!(c.send(Input::Idle), ["Are you still there?", "Your name?"]);
    assert_eq!(patience(&c), None, "one nudge per silence");
    assert_eq!(c.send(Input::Idle), [""; 0]);
    assert_eq!(c.send(Input::Event { name: "closing".into(), data: json!({ "minutes": 15 }) }), ["We close in 15 minutes.", "Your name?"]);
    assert_eq!(patience(&c), Some(30));
    assert_eq!(c.send(Input::Event { name: "unknown".into(), data: Value::Null }), [""; 0]);
    assert_eq!(c.send(Input::Leave), ["(Ended)"]);
    assert_eq!(c.send(Input::Leave), [""; 0], "nobody can leave twice");
    c.start();
    c.say("Asha");
    c.say("31");
    assert_eq!(c.session.mode, Mode::Ended);
    // Even after goodbye, as for a reminder.
    assert_eq!(c.send(Input::Event { name: "closing".into(), data: json!({ "minutes": 5 }) }), ["We close in 5 minutes.", "(Ended)"]);
}

#[test]
fn forms_ask_only_for_what_is_missing() {
    let form = json!({ "text": { "en": "Let's book." }, "confirm": true, "var": "booking", "fields": [
        { "id": "n", "expect": "number", "var": "tickets", "min": "1", "max": "20", "text": { "en": "How many tickets?" } },
        { "id": "d", "expect": "date", "var": "day", "min": "=today()", "text": { "en": "Which day?" }, "label": { "en": "Day" } },
        { "id": "t", "expect": "time", "var": "at", "min": "09:30", "max": "18:00", "text": { "en": "What time?" } },
        { "id": "s", "expect": "choice", "var": "show", "text": { "en": "Which show?" }, "choices": [{ "id": "a", "label": { "en": "Planetarium" } }, { "id": "b", "label": { "en": "3D film" } }] },
        { "id": "c", "var": "school", "when": "tickets > 10", "optional": true, "text": { "en": "Which school?" } },
    ] });
    let mut c = Chat::new(bot(
        json!({}),
        &[
            ("ask:route", json!({ "text": { "en": "Hi" }, "intents": [{ "id": "book", "label": "Book", "phrases": ["book tickets", "I want tickets"] }] })),
            ("form:form", form),
            ("ok:message", say("See you on {{day}} at {{at}}, all {{tickets}}.")),
        ],
        &["start > ask", "ask.book > form", "form > ok"],
    ));
    c.start();
    assert_eq!(c.say("I want to book 12 tickets for 25 December at 4 pm"), ["Let's book.", "Which show?", "<Planetarium|3D film>"]);
    assert_eq!((c.var("tickets"), c.var("day"), c.var("at")), (&json!(12), &json!("2026-12-25"), &json!("16:00")));
    assert_eq!(c.say("the planetarium"), ["Which school?"]);
    assert_eq!(c.say("skip"), ["Tickets: 12\nDay: 25 December 2026\nAt: 16:00\nShow: Planetarium\nIs this correct?", "<Yes|No>"]);
    assert_eq!(c.say("no"), ["What should I change?", "<Tickets|Day|At|Show>"]);
    assert_eq!(c.say("day"), ["Which day?"]);
    assert_eq!(c.say("yesterday"), ["Please give a date, such as 25 December."]);
    assert_eq!(c.say("next Sunday"), ["Tickets: 12\nDay: 27 December 2026\nAt: 16:00\nShow: Planetarium\nIs this correct?", "<Yes|No>"]);
    assert_eq!(c.pick("yes"), ["See you on 27 December 2026 at 16:00, all 12.", "(Ended)"]);
    assert_eq!(c.var("booking"), &json!({ "tickets": 12, "day": "2026-12-27", "at": "16:00", "show": "Planetarium" }));
}

fn guide(extra: Value, more: Value) -> Bot {
    let mut intents = vec![
        json!({ "id": "open", "label": "Hours", "phrases": ["when do you open", "opening hours"] }),
        json!({ "id": "wc", "label": "Toilet", "phrases": ["where is the toilet"] }),
    ];
    intents.extend(more.as_array().unwrap().iter().cloned());
    let ask = json!({ "text": { "en": "Ask me." }, "suggest": [{ "en": "Opening hours" }], "intents": intents });
    bot(
        extra,
        &[("ask:route", ask), ("open:message", say("At ten.")), ("wc:message", say("Upstairs.")), ("own:message", say("Ahoy!")), ("no:message", say("I don't know."))],
        &["start > ask", "ask.open > open", "ask.wc > wc", "ask.own > own", "ask.else > no", "open > ask", "wc > ask", "own > ask", "no > ask"],
    )
}

#[test]
fn small_talk_gets_an_answer() {
    let mut c = Chat::new(guide(json!({}), json!([])));
    c.start();
    assert_eq!(c.say("Hi!"), ["Hello! How can I help you?", "[Opening hours]"]);
    for (text, want) in [
        ("good morning", "Hello! How can I help you?"),
        ("Hello Ravi", "Hello! How can I help you?"),
        ("thanks a lot", "You're welcome!"),
        ("ok thank you", "You're welcome!"),
        ("thanks, bye", "You're welcome! Goodbye!"),
        ("no thanks", "Goodbye!"),
        ("ok", "What else would you like to know?"),
        ("🙏", "You're welcome!"),
        ("helo", "Hello! How can I help you?"),
    ] {
        assert_eq!(c.say(text)[0], want, "{text}");
        assert!(!c.events.iter().any(|e| matches!(e, Event::Miss { .. })), "{text} is no question to learn from");
    }
    // Whoever is polite and asks something gets an answer to the question.
    assert_eq!(c.say("hi, when do you open?")[0], "At ten.");
    assert_eq!(c.say("Hello, toilet?")[0], "Upstairs.");
    assert_eq!(c.say("thanks, and how old is the steam engine")[0], "I don't know.");
}

#[test]
fn an_authors_own_greeting_comes_first() {
    let own = json!([{ "id": "own", "label": "Greeting", "phrases": ["hello", "hi there"] }]);
    let mut c = Chat::new(guide(json!({}), own));
    c.start();
    assert_eq!(c.say("Hello")[0], "Ahoy!");
    assert_eq!(c.say("thank you")[0], "You're welcome!");
    let mut c = Chat::new(guide(json!({ "smallTalk": false }), json!([])));
    c.start();
    assert_eq!(c.say("Hello")[0], "I don't know.");
}

#[test]
fn courtesy_in_english_changes_no_language() {
    let mut c = Chat::new(guide(json!({}), json!([])));
    c.session.lang = "kn".into();
    c.start();
    assert_eq!(c.say("Hello")[0], "ನಮಸ್ಕಾರ! ನಾನು ಹೇಗೆ ಸಹಾಯ ಮಾಡಲಿ?");
    assert_eq!(c.say("thanks")[0], "ಪರವಾಗಿಲ್ಲ!");
    assert_eq!(c.say("नमस्ते"), ["lang=hi", "नमस्ते! आपकी क्या मदद करूँ?", "[Opening hours]"]);
    c.say("asha@example.org, https://example.org/a-page-of-mine");
    assert_eq!(c.session.lang, "hi", "an address is in no language");
    let mut c = Chat::new(guide(json!({}), json!([])));
    c.start();
    for (text, want) in [("வணக்கம்", "Hello! How can I help you?"), ("Guten Tag!", "Hello! How can I help you?"), ("спасибо", "You're welcome!")] {
        assert_eq!(c.say(text)[0], want, "{text}");
    }
}

#[test]
fn choices_are_picked_by_their_place_too() {
    let ask = |labels: [&str; 3]| {
        let choices: Vec<Value> = labels.iter().enumerate().map(|(i, l)| json!({ "id": format!("c{i}"), "label": { "en": l } })).collect();
        bot(json!({}), &[("q:question", json!({ "text": { "en": "?" }, "expect": "choice", "var": "v", "choices": choices }))], &["start > q"])
    };
    let answer = |labels, lang: &str, text: &str| {
        let mut c = Chat::new(ask(labels));
        c.session.lang = lang.into();
        c.start();
        c.say(text);
        c.session.vars.get("v").map_or("nothing".into(), |v| v.as_str().unwrap().to_string())
    };
    let shows = ["Planetarium", "Science demonstration", "3D film"];
    for (lang, text, want) in [
        ("en", "the second one", "Science demonstration"),
        ("en", "the last one please", "3D film"),
        ("en", "two", "Science demonstration"),
        ("en", "number three", "3D film"),
        ("hi", "पहला वाला", "Planetarium"),
        ("hi", "दूसरी", "Science demonstration"),
        ("kn", "ಎರಡನೆಯದು", "Science demonstration"),
        ("kn", "ಕೊನೆಯದು", "3D film"),
        ("en", "the ninth one", "nothing"),
    ] {
        assert_eq!(answer(shows, lang, text), want, "{text}");
    }
    let halls = ["Hall 5", "Hall 7", "Hall 1"];
    assert_eq!(answer(halls, "en", "the second one"), "Hall 7");
    assert_eq!(answer(halls, "en", "one"), "nothing", "that may be the hall or the place");
    assert_eq!(answer(["Lost things", "First aid", "Toilets"], "en", "first aid please"), "First aid");
    assert_eq!(answer(["Three tickets", "Two tickets", "One ticket"], "en", "two"), "Two tickets");
}

/// Books shows with questions on their own: day, show and seats, again and again.
fn asks_one_by_one(skip: bool) -> Bot {
    let shows =
        json!([{ "id": "p", "label": { "en": "Planetarium" } }, { "id": "s", "label": { "en": "Science demonstration" } }, { "id": "f", "label": { "en": "3D film" } }]);
    bot(
        json!({}),
        &[
            ("ask:route", json!({ "text": { "en": "Hi" }, "intents": [{ "id": "book", "label": "Book", "phrases": ["book seats", "reserve seats for a show"] }] })),
            ("day:question", json!({ "text": { "en": "Which day?" }, "expect": "date", "var": "day", "min": "=today()", "skipKnown": skip })),
            ("show:question", json!({ "text": { "en": "Which show?" }, "expect": "choice", "var": "show", "choices": shows, "skipKnown": skip })),
            ("seats:question", json!({ "text": { "en": "How many?" }, "expect": "number", "var": "seats", "skipKnown": skip })),
            ("ok:message", say("{{seats}} for {{show}} on {{day}}.")),
            ("more:question", json!({ "text": { "en": "Another?" }, "expect": "yesno" })),
            ("help/h:start", json!({ "on": "phrases", "phrases": ["I need help", "help me"] })),
            ("help/m:message", say("Here is some help.")),
        ],
        &["start > ask", "ask.book > day", "day > show", "show.p > seats", "show.s > seats", "show.f > seats", "seats > ok", "ok > more", "more.yes > day", "h > m"],
    )
}

const SHOWS: &str = "<Planetarium|Science demonstration|3D film>";

#[test]
fn questions_use_what_was_said_before() {
    let mut c = Chat::new(asks_one_by_one(true));
    c.start();
    // "Two" is not the second show, and is still known after the show was chosen.
    assert_eq!(c.say("book two seats for tomorrow"), ["Which show?", SHOWS]);
    assert_eq!(c.var("day"), &json!("2026-12-23"));
    assert_eq!(c.say("please help me"), ["Here is some help.", "Which show?", SHOWS], "a detour loses nothing");
    assert_eq!(c.say("3D film"), ["2 for 3D film on 23 December 2026.", "Another?", "<Yes|No>"]);
    // The second round asks again, and an answer may again hold more than was asked for.
    assert_eq!(c.pick("yes"), ["Which day?"]);
    assert_eq!(c.say("on Friday, five of us for the planetarium"), ["5 for Planetarium on 25 December 2026.", "Another?", "<Yes|No>"]);
    assert_eq!(c.pick("yes"), ["Which day?"]);
    assert_eq!(c.say("Sunday"), ["Which show?", SHOWS]);
    assert_eq!(c.pick("s"), ["How many?"]);
    assert_eq!(c.say("4"), ["4 for Science demonstration on 27 December 2026.", "Another?", "<Yes|No>"]);
}

#[test]
fn only_what_is_certain_is_taken_from_before() {
    let mut c = Chat::new(asks_one_by_one(true));
    c.start();
    assert_eq!(c.say("reserve seats for the 3D film"), ["Which day?"], "3D is not a number of seats");
    assert_eq!(c.say("tomorrow"), ["How many?"]);
    assert_eq!(c.say("2"), ["2 for 3D film on 23 December 2026.", "Another?", "<Yes|No>"]);

    let mut c = Chat::new(asks_one_by_one(true));
    c.start();
    assert_eq!(c.say("book seats for yesterday"), ["Which day?"], "a day that isn't allowed is asked for");

    let mut c = Chat::new(asks_one_by_one(false));
    c.start();
    assert_eq!(c.say("book two seats for tomorrow"), ["Which day?"], "only where the author wants it");

    let seats = json!({ "text": { "en": "How many?" }, "expect": "number", "var": "seats", "skipKnown": true });
    let ask = bot(json!({}), &[("seats:question", seats), ("ok:message", say("{{seats}}"))], &["start > seats", "seats > ok"]);
    for text in ["मुझे एक शो देखना है", "we come in 3 days", "a group from the 10th standard", "at 5 pm", "for the 3D film"] {
        let mut c = Chat::new(ask.clone());
        assert_eq!(c.say(text).last().unwrap(), "How many?", "{text}");
    }
    for (text, want) in [("1 seat please", "1"), ("मुझे दो सीटें चाहिए", "2"), ("five of us in 3 days", "5")] {
        let mut c = Chat::new(ask.clone());
        assert!(c.say(text).contains(&want.to_string()), "{text}");
    }
}

#[test]
fn a_form_leaves_numbers_that_are_no_dates_or_phones() {
    let form = json!({ "fields": [
        { "id": "d", "expect": "date", "var": "day", "text": { "en": "Which day?" } },
        { "id": "p", "expect": "phone", "var": "phone", "text": { "en": "Phone?" } },
        { "id": "n", "expect": "number", "var": "n", "text": { "en": "How many?" } },
    ] });
    let mut c = Chat::new(bot(json!({}), &[("form:form", form), ("ok:message", say("{{n}} on {{day}}, {{phone}}"))], &["start > form", "form > ok"]));
    assert_eq!(c.say("I want 12 tickets"), ["Which day?"]);
    assert_eq!(c.say("on 25/12/2026 at 10:30 please"), ["Phone?"]);
    assert_eq!(c.say("98450 12345, but not after 5"), ["12 on 25 December 2026, 9845012345", "(Ended)"]);
}

#[test]
fn a_report_is_taken_from_the_message_itself() {
    let form = json!({ "fields": [
        { "id": "what", "var": "problem", "text": { "en": "What is wrong?" }, "fromMessage": true },
        { "id": "where", "var": "place", "text": { "en": "Where?" } },
        { "id": "photo", "var": "photo", "expect": "file", "optional": true, "text": { "en": "A photo?" } },
        { "id": "size", "var": "size", "expect": "number", "optional": true, "text": { "en": "How big?" } },
    ] });
    let make = || {
        Chat::new(bot(
            json!({}),
            &[
                ("ask:route", json!({ "intents": [{ "id": "bad", "label": "Problem", "phrases": ["the lift does not work", "report a problem"] }] })),
                ("form:form", form.clone()),
                ("ok:message", say("{{problem}}, {{place}}")),
            ],
            &["start > ask", "ask.bad > form", "form > ok"],
        ))
    };
    let mut c = make();
    c.start();
    assert_eq!(c.say("the lift does not work"), ["Where?"]);
    assert_eq!(c.say("in the hall of steam engines"), ["A photo?"], "the place doesn't replace the problem");
    assert_eq!(c.say("no, sorry"), ["How big?"]);
    assert_eq!(c.say("none"), ["the lift does not work, in the hall of steam engines", "(Ended)"]);
    let mut c = make();
    c.start();
    assert_eq!(c.say("report a problem"), ["What is wrong?"], "a button's text describes nothing");
}

#[test]
fn the_first_message_can_answer_too() {
    let ask = json!({ "text": { "en": "Which day?" }, "expect": "date", "var": "day", "skipKnown": true });
    let mut c = Chat::new(bot(
        json!({}),
        &[("hi:message", say("Welcome.")), ("day:question", ask), ("ok:message", say("{{day}} it is."))],
        &["start > hi", "hi > day", "day > ok"],
    ));
    assert_eq!(c.say("Hello, a table for tomorrow please"), ["Welcome.", "23 December 2026 it is.", "(Ended)"]);
    assert_eq!(c.say("Hello again"), ["Welcome.", "Which day?"]);
}

#[test]
fn a_form_after_other_questions_reads_back_what_it_took() {
    let form = |confirm| {
        json!({ "confirm": confirm, "fields": [
            { "id": "n", "expect": "number", "var": "seats", "text": { "en": "How many?" } },
            { "id": "w", "var": "name", "text": { "en": "What name?" } },
        ] })
    };
    let steps = |confirm| {
        [
            ("ask:route", json!({ "text": { "en": "Hi" }, "intents": [{ "id": "book", "label": "Book", "phrases": ["book seats"] }] })),
            ("day:question", json!({ "text": { "en": "Which day?" }, "expect": "date", "var": "day" })),
            ("form:form", form(confirm)),
        ]
    };
    let edges = ["start > ask", "ask.book > day", "day > form"];
    let mut c = Chat::new(bot(json!({}), &steps(true), &edges));
    c.start();
    assert_eq!(c.say("book two seats"), ["Which day?"]);
    assert_eq!(c.say("tomorrow"), ["What name?"]);
    assert_eq!(c.say("Asha"), ["Seats: 2\nName: Asha\nIs this correct?", "<Yes|No>"]);
    let mut c = Chat::new(bot(json!({}), &steps(false), &edges));
    c.start();
    c.say("book two seats");
    assert_eq!(c.say("tomorrow"), ["How many?"], "nobody would see it");
}

#[test]
fn a_form_starts_empty_the_second_time() {
    let form = json!({ "fields": [{ "id": "n", "expect": "number", "var": "n", "text": { "en": "How many?" } }] });
    let mut c = Chat::new(bot(json!({}), &[("form:form", form), ("ok:message", say("{{n}}"))], &["start > form", "form > ok", "ok > form"]));
    assert_eq!(c.start(), ["How many?"]);
    assert_eq!(c.say("two"), ["2", "How many?"]);
    assert_eq!(c.say("3"), ["3", "How many?"]);
}

#[test]
fn every_kind_of_question() {
    let ask = |q: Value| {
        let mut q = q;
        q["var"] = "v".into();
        q["text"] = json!({ "en": "?" });
        let mut c = Chat::new(bot(
            json!({ "entities": { "x": { "name": "exhibit", "values": [{ "value": "steam", "label": { "en": "Steam engine", "kn": "ಉಗಿ ಎಂಜಿನ್" }, "words": ["locomotive"] }, { "label": { "en": "Dome" } }] } } }),
            &[("q:question", q)],
            &["start > q"],
        ));
        c.start();
        c
    };
    let check = |q: Value, said: &str, want: Value| {
        let mut c = ask(q.clone());
        c.say(said);
        assert_eq!(c.session.vars.get("v").cloned().unwrap_or(json!("NOT ACCEPTED")), want, "{said} for {q}");
    };
    let no = || json!("NOT ACCEPTED");
    check(json!({ "expect": "rating" }), "four", json!(4));
    check(json!({ "expect": "rating" }), "★★★", json!(3));
    check(json!({ "expect": "rating" }), "9", no());
    check(json!({ "expect": "rating", "max": "10", "min": "0" }), "9", json!(9));
    check(json!({ "expect": "url" }), "it is www.example.org/a", json!("https://www.example.org/a"));
    check(json!({ "expect": "url" }), "none", no());
    check(json!({ "expect": "phone" }), "nine eight double four five six seven eight nine zero", json!("9844567890"));
    check(json!({ "expect": "email" }), "asha at example dot org", json!("asha@example.org"));
    check(json!({ "expect": "number", "min": "1", "max": "10" }), "11", no());
    check(json!({ "expect": "time" }), "half past nine", json!("09:30"));
    check(json!({ "expect": "time" }), "quarter to five in the evening", json!("16:45"));
    check(json!({ "expect": "entity:x" }), "where is the locomotive", json!("steam"));
    check(json!({ "expect": "entity:x" }), "the steem engine", json!("steam"));
    check(json!({ "expect": "entity:x" }), "dome", json!("Dome"));
    check(json!({ "expect": "entity:x" }), "the crane", no());
    check(json!({ "expect": "location" }), "Cubbon Park", json!({ "text": "Cubbon Park" }));
    check(json!({ "expect": "text", "optional": true }), "Skip", Value::Null);
    let several = json!({ "expect": "choices", "choices": [{ "id": "a", "label": { "en": "Maths" } }, { "id": "b", "label": { "en": "Physics" } }, { "id": "c", "label": { "en": "Biology" } }] });
    check(several.clone(), "physics and maths", json!(["Maths", "Physics"]));
    let mut c = ask(several);
    c.pick("a,c");
    assert_eq!(c.var("v"), &json!(["Maths", "Biology"]));
    assert_eq!(c.session.last, "Maths, Biology");
    let mut c = ask(json!({ "expect": "file" }));
    assert_eq!(c.say("here"), ["Please send a picture or a file."]);
    let file = |mime: &str| Input::File { url: "file:1".into(), name: "a".into(), mime: mime.into(), size: 9 };
    assert_eq!(c.send(file("application/pdf")).len(), 1);
    c.send(file("image/png"));
    assert_eq!(c.var("v")["url"], "file:1");
    let mut c = ask(json!({ "expect": "location" }));
    c.send(Input::Place { lat: 12.97, lon: 77.59 });
    assert_eq!(c.var("v")["lat"], 12.97);
}

#[test]
fn choices_can_come_from_a_table() {
    let host: Host = |e| match e {
        Effect::Table { table, op, filters, sort, .. } => {
            assert_eq!((table.as_str(), op.as_str(), sort.as_str()), ("shows", "find", "time"));
            assert_eq!(filters[0].value, json!("2026-12-22"));
            Outcome::Value(json!([{ "name": "Taramandal", "time": "11:00", "left": 4 }, { "name": "3D film", "time": "15:00", "left": 0 }]))
        }
        other => none(other),
    };
    let mut c = Chat::new(bot(
        json!({}),
        &[
            ("find:table", json!({ "table": "shows", "op": "find", "filters": [{ "column": "day", "is": "is", "value": "=today()" }], "sort": "time", "var": "shows" })),
            ("which:question", json!({ "text": { "en": "Which show?" }, "expect": "choice", "list": "where(shows, \"left\", 4)", "listNote": "time", "var": "show" })),
            ("ok:message", say("{{show.name}} at {{show.time}}")),
        ],
        &["start > find", "find > which", "which > ok"],
    ))
    .with(host);
    assert_eq!(c.start(), ["Which show?", "<Taramandal>"]);
    assert_eq!(c.say("taramandal"), ["Taramandal at 11:00", "(Ended)"]);
}

#[test]
fn a_number_is_a_place_in_the_list_unless_the_choices_have_numbers() {
    let ask = |labels: [&str; 2]| {
        let choices: Vec<Value> = labels.iter().enumerate().map(|(i, l)| json!({ "id": format!("c{i}"), "label": { "en": l } })).collect();
        let mut c = Chat::new(bot(
            json!({}),
            &[("q:question", json!({ "text": { "en": "Which?" }, "expect": "choice", "choices": choices, "var": "x" })), ("ok:message", say("{{x}}"))],
            &["start > q", "q.c0 > ok", "q.c1 > ok"],
        ));
        c.start();
        c.say("2")[0].clone()
    };
    assert_eq!(ask(["3D film", "Night sky"]), "Night sky");
    assert_eq!(ask(["Hall 5", "Hall 2"]), "Hall 2");
    assert_eq!(ask(["10 seats", "20 seats"]), "Please choose one of these.");
}

#[test]
fn lists_are_gone_through_one_by_one() {
    let nodes = |edges: &[&str]| {
        bot(
            json!({ "variables": { "halls": ["Engines", "Space", "Fun"] } }),
            &[("each:loop", json!({ "list": "halls", "item": "hall", "index": "i" })), ("m:message", say("{{i}}. {{hall}}")), ("end:message", say("That's all."))],
            edges,
        )
    };
    let all = ["1. Engines", "2. Space", "3. Fun", "That's all.", "(Ended)"];
    assert_eq!(Chat::new(nodes(&["start > each", "each.each > m", "each > end"])).start(), all);
    // Wiring the end of the loop back by hand does the same.
    assert_eq!(Chat::new(nodes(&["start > each", "each.each > m", "m > each", "each > end"])).start(), all);
}

#[test]
fn code_changes_variables_and_failures_take_the_other_way() {
    let host: Host = |e| match e {
        Effect::Code { code, input, .. } if code == "sum" => {
            assert_eq!(input["vars"]["n"], 2);
            Outcome::Value(json!({ "vars": { "n": 3, "new": [1] }, "result": { "total": 9 } }))
        }
        Effect::Code { .. } => Outcome::Failed("line 1: x is not defined".into()),
        other => none(other),
    };
    let mut c = Chat::new(bot(
        json!({ "variables": { "n": 2 } }),
        &[
            ("a:code", json!({ "code": "sum", "save": [{ "var": "t", "value": "=result.total" }] })),
            ("b:code", json!({ "code": "x" })),
            ("bad:message", say("{{n}} {{t}} {{new[0]}}")),
        ],
        &["start > a", "a > b", "b.else > bad"],
    ))
    .with(host);
    assert_eq!(c.start(), ["3 9 1", "(Ended)"]);
}

#[test]
fn topics_know_the_bots_own_lists() {
    let mut c = Chat::new(bot(
        json!({ "entities": { "x": { "name": "exhibit", "values": [{ "value": "steam", "label": { "en": "Steam engine", "kn": "ಉಗಿ ಎಂಜಿನ್" } }, { "value": "dome", "label": { "en": "Space dome" } }] } } }),
        &[
            (
                "t:route",
                json!({ "suggest": [{ "en": "Where is the dome?" }], "intents": [
                { "id": "where", "label": "Where", "phrases": ["where is the @exhibit", "@exhibit ಎಲ್ಲಿದೆ"] },
                { "id": "open", "label": "Hours", "phrases": ["when are you open"] },
            ] }),
            ),
            ("m:message", say("Looking for {{exhibit}}")),
            ("h:message", say("9 to 6")),
            ("no:message", say("Sorry?")),
        ],
        &["start > t", "t.where > m", "t.open > h", "t.else > no", "m > t", "h > t", "no > t"],
    ));
    assert_eq!(c.start(), ["[Where is the dome?]"]);
    assert_eq!(c.say("where can I find the steam engine?")[0], "Looking for steam");
    assert_eq!(c.say("where is space dome")[0], "Looking for dome");
    assert_eq!(c.say("ಉಗಿ ಎಂಜಿನ್ ಎಲ್ಲಿದೆ")[1], "Looking for steam");
    assert_eq!(c.say("when are you open")[1], "9 to 6");
    assert_eq!(c.say("who built the bridge")[0], "Sorry?");
    let miss = c.events.iter().find_map(|e| if let Event::Miss { text, .. } = e { Some(text.as_str()) } else { None });
    assert_eq!(miss, Some("who built the bridge"));
}

struct Knows;
impl Meaning for Knows {
    fn topics(&self, message: &str, topics: &[&[String]]) -> Option<Vec<f32>> {
        Some(topics.iter().map(|t| if message == "wann macht ihr auf" && t[0].contains("open") { 0.9 } else { 0.1 }).collect())
    }
}

#[test]
fn meaning_reaches_languages_nobody_wrote_examples_for() {
    let b = bot(
        json!({}),
        &[("t:route", json!({ "intents": [{ "id": "open", "label": "Hours", "phrases": ["when are you open"] }] })), ("h:message", say("9 to 6"))],
        &["start > t", "t.open > h"],
    );
    let packs = Packs::default();
    let engine = Engine { meaning: Some(&Knows), ..Engine::new(&b, &packs, NOW) };
    let mut s = engine.session("s", "en", 1);
    engine.advance(&mut s, Input::Start);
    let step = engine.advance(&mut s, Input::Text { text: "wann macht ihr auf".into() });
    assert!(step.events.iter().any(|e| matches!(e, Event::Message(m) if m.text == "9 to 6")));
}

#[test]
fn splits_are_fair_and_goals_are_counted() {
    let mut c = Chat::new(bot(
        json!({}),
        &[
            ("s:split", json!({ "ways": [{ "id": "a", "label": "Old", "share": 75 }, { "id": "b", "label": "New", "share": 25 }] })),
            ("a:track", json!({ "name": "old", "values": [{ "var": "n", "value": "=1 + 1" }] })),
            ("b:track", json!({ "name": "new" })),
        ],
        &["start > s", "s.a > a", "s.b > b"],
    ));
    let mut old = 0;
    for _ in 0..400 {
        c.start();
        let goal = c.events.iter().find_map(|e| if let Event::Goal { name, data } = e { Some((name.clone(), data.clone())) } else { None }).unwrap();
        if goal.0 == "old" {
            assert_eq!(goal.1, json!({ "n": 2 }));
            old += 1;
        }
    }
    assert!((260..340).contains(&old), "{old} of 400");
}

#[test]
fn opening_hours_messages_and_plans() {
    let host: Host = |e| match e {
        Effect::Pause { .. } | Effect::Later { .. } | Effect::Email { .. } => Outcome::Text(String::new()),
        other => none(other),
    };
    let make = || {
        bot(
            json!({ "hours": { "days": [[], [["09:30", "13:00"], ["14:00", "18:00"]], [], [], [], [], []], "closed": ["01-26"] }, "variables": { "visit": "2026-12-25 16:00" } }),
            &[
                ("p:pause", json!({ "seconds": 1.5 })),
                ("if:condition", json!({ "branches": [{ "id": "open", "expr": "open" }] })),
                (
                    "m:message",
                    json!({ "texts": [{ "en": "Open" }], "image": "asset:map", "links": [{ "label": { "en": "Map" }, "url": "https://example.org/?q={{bot}} 1" }, { "label": { "en": "Bad" }, "url": "javascript:alert(1)" }] }),
                ),
                ("h:handoff", json!({ "inHours": true })),
                ("closed:message", say("Closed")),
                ("l:later", json!({ "flow": "r", "at": "=visit" })),
                ("l2:later", json!({ "flow": "r", "after": 2, "unit": "hours" })),
                ("mail:email", json!({ "to": "a@example.org", "subject": { "en": "Hi\nBcc: x" }, "text": { "en": "On {{today()}}" } })),
                ("r/rs:start", json!({})),
                ("r/rm:message", say("See you soon")),
            ],
            &["start > p", "p > if", "if.open > m", "if.else > h", "h.else > closed", "m > l", "l > l2", "l2 > mail", "rs > rm"],
        )
    };
    let mut c = Chat::new(make()).with(host);
    assert_eq!(c.start(), ["Openasset:map (Map https://example.org/?q=Guide 1)", "(Ended)"]);
    assert!(matches!(c.effects[1], Effect::Later { at: Some(1_798_194_600), .. }), "{:?}", c.effects[1]);
    assert!(matches!(c.effects[2], Effect::Later { at: Some(1_797_937_200), .. }));
    let Effect::Email { subject, text, .. } = &c.effects[3] else { panic!() };
    assert_eq!((subject.as_str(), text.as_str()), ("Hi Bcc: x", "On 22 December 2026"));
    let mut c = Chat::new(make()).with(host);
    c.clock.unix += 86_400;
    assert_eq!(c.start(), ["Closed", "(Ended)"], "closed on Wednesdays, so nobody is called");
}

#[test]
fn old_files_still_open() {
    let mut old: Bot = serde_json::from_value(json!({
        "format": "openbot/1", "id": "x", "name": "Old", "languages": ["en"],
        "nodes": { "start": { "id": "start", "type": "start" }, "m": { "id": "m", "type": "message", "data": { "texts": [{ "en": "Hi" }] } } },
        "edges": { "e": { "id": "e", "from": "start", "port": "next", "to": "m" } }
    }))
    .unwrap();
    old.check().unwrap();
    old.upgrade();
    assert_eq!(Chat::new(old).start(), ["Hi", "(Ended)"]);
    let newer: Bot = serde_json::from_value(json!({ "format": "openbot/9", "languages": ["en"], "nodes": { "start": { "id": "start", "type": "start" } } })).unwrap();
    assert!(newer.check().unwrap_err().contains("newer version"));
}

#[test]
fn authors_can_stop_before_a_step() {
    let b = bot(json!({}), &[("a:message", say("one")), ("b:message", say("two"))], &["start > a", "a > b"]);
    let packs = Packs::default();
    let stop = |id: &str| id == "b";
    let engine = Engine { hold: Some(&stop), ..Engine::new(&b, &packs, NOW) };
    let mut s = engine.session("s", "en", 1);
    let step = engine.advance(&mut s, Input::Start);
    assert_eq!(step.effect, Some(Effect::Hold { node: "b".into() }));
    let step = engine.advance(&mut s, Input::Done { outcome: Outcome::Text(String::new()) });
    assert!(step.events.iter().any(|e| matches!(e, Event::Message(m) if m.text == "two")));
    engine.advance(&mut s, Input::Start);
    engine.advance(&mut s, Input::Done { outcome: Outcome::Failed("stop".into()) });
    assert_eq!(s.mode, Mode::Ended);
}

#[test]
fn parts_of_a_larger_value() {
    let mut c = Chat::new(bot(
        json!({ "variables": { "contact": { "name": "Asha" } } }),
        &[
            ("form:form", json!({ "fields": [{ "id": "c", "var": "contact.home.city", "text": { "en": "Which city?" } }] })),
            ("s:set", json!({ "items": [{ "var": "contact.visits", "value": "=default(contact.visits, 0) + 1" }] })),
            ("m:message", say("{{contact.name}} from {{contact.home.city}}, visit {{contact.visits}}")),
        ],
        &["start > form", "form > s", "s > m", "m > form"],
    ));
    assert!(lint::check(&c.bot).iter().all(|i| !i.error), "{:?}", lint::check(&c.bot));
    assert_eq!(c.start(), ["Which city?"]);
    assert_eq!(c.say("Mysuru"), ["Asha from Mysuru, visit 1", "Which city?"]);
    assert_eq!(c.say("Hubli")[0], "Asha from Hubli, visit 2");
}

#[test]
fn other_languages_are_noticed_and_kept() {
    let mut b =
        bot(json!({ "languages": ["en"] }), &[("q:question", json!({ "text": { "en": "Happy?" }, "expect": "yesno", "var": "ok" }))], &["start > q", "q.yes > q"]);
    b.translate = vec!["hi".into(), "kn".into()];
    let packs = Packs::default();
    let engine = Engine::new(&b, &packs, NOW);
    let mut s = engine.session("s", "en", 1);
    engine.advance(&mut s, Input::Start);
    assert!(!engine.notice(&mut s, "yes please"));
    assert!(engine.notice(&mut s, "ಟಿಕೆಟ್ ಬೆಲೆ ಎಷ್ಟು"));
    assert_eq!((s.lang.as_str(), s.speaks.as_str()), ("en", "kn"));
    // Its own words are known in Kannada; the author's need translating, and say so.
    let w = engine.waiting(&s);
    assert_eq!((w.choices[0].label.as_str(), w.choices[0].lang.as_str()), ("ಹೌದು", "kn"));
    let step = engine.advance(&mut s, Input::Text { text: "ಹೌದು".into() });
    assert!(step.events.iter().any(|e| matches!(e, Event::Message(m) if m.text == "Happy?" && m.lang == "en")), "{step:?}");
    let step = engine.advance(&mut s, Input::Lang { lang: "hi".into() });
    assert_eq!((step.events[0].clone(), s.speaks.as_str()), (Event::Lang { lang: "hi".into() }, "hi"));
    engine.advance(&mut s, Input::Lang { lang: "fr".into() });
    assert_eq!(s.speaks, "hi");
    engine.advance(&mut s, Input::Lang { lang: "en".into() });
    assert_eq!((s.lang.as_str(), s.speaks.as_str()), ("en", ""));
}
