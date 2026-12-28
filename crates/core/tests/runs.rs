//! Work without a visitor: runs, lists, several flows at once, colleagues who decide, and failures.

mod common;
use common::{bot, reply, say, told, Talk};
use openbot_core::engine::Outcome;
use openbot_core::{Effect, Event, Input};
use serde_json::{json, Value};

fn nothing(e: &Effect) -> Outcome {
    panic!("unexpected {e:?}")
}

#[test]
fn a_flow_runs_by_itself() {
    let b = bot(
        json!({ "flows": { "f": { "name": "Total", "inputs": [{ "name": "rows", "needed": true }, { "name": "tax", "kind": "number" }], "output": "total" } }, "variables": { "tax": 7 } }),
        &[
            ("f/s:start", json!({})),
            ("f/d:data", json!({ "list": "event.rows", "ops": [{ "what": "filter", "expr": "it.n > 1" }], "var": "kept" })),
            ("f/set:set", json!({ "items": [{ "var": "total", "value": "=sum(kept, 'n') + default(tax, 0)" }] })),
            ("f/said:message", say("Worked out {{total}}")),
        ],
        &["s > d", "d > set", "set > said"],
    );
    let mut t = Talk::new(b, nothing);
    let event = json!({ "rows": [{ "n": 1 }, { "n": 5 }, { "n": 6 }] });
    assert_eq!(t.engine().inputs("f", &json!({ "tax": "x" })), Err("\"tax\" must be a number.".into()));
    assert_eq!(t.engine().inputs("f", &json!({ "tax": "2" })), Err("\"rows\" is missing.".into()));
    let inputs = t.engine().inputs("f", &json!({ "rows": "x", "more": 1 })).unwrap();
    assert_eq!(Value::from(inputs.clone()), json!({ "rows": "x", "tax": null }), "what isn't told is empty, not old, and what isn't asked for is left out");
    assert_eq!(t.run("f", event.clone(), inputs.into()), ["Worked out 11", "(Ended)"]);
    assert_eq!((t.engine().output(&t.session), t.session.run.as_deref()), (json!(11), Some("f")));
    let set: Vec<&str> = t.events.iter().filter_map(|e| if let Event::Set { var, .. } = e { Some(var.as_str()) } else { None }).collect();
    assert_eq!(set, ["rows", "tax", "kept", "total"]);
    // Without a named result, what it said is the result.
    t.bot.flows.get_mut("f").unwrap().output.clear();
    t.run("f", event, json!({ "tax": 1 }));
    assert_eq!(t.engine().output(&t.session), json!("Worked out 12"));
    assert_eq!(t.run("gone", Value::Null, json!({})), ["failed: there is no flow \"gone\"", "(Ended)"]);
}

#[test]
fn a_step_that_fails_stops_the_run() {
    let make = |wired: bool| {
        let mut edges = vec!["s > a", "a > m"];
        if wired {
            edges.push("a.else > oh");
        }
        bot(
            json!({}),
            &[("f/s:start", json!({})), ("f/a:api", json!({ "url": "https://x.example" })), ("f/m:message", say("Fine")), ("f/oh:message", say("Oh: {{error}}"))],
            &edges,
        )
    };
    let mut t = Talk::new(make(false), |_| Outcome::Http { status: 500, body: "broken".into() });
    assert_eq!(t.run("f", Value::Null, json!({})), ["failed: HTTP 500", "(Ended)"]);
    assert_eq!((t.session.failed.as_str(), t.session.at.as_deref()), ("HTTP 500", Some("a")));
    let mut t = Talk::new(make(true), |_| Outcome::Failed("no network".into()));
    assert_eq!(t.run("f", Value::Null, json!({})), ["Oh: no network", "(Ended)"], "with somewhere to go it goes on");
    assert_eq!(t.session.failed, "");
    // The same flow in a conversation goes on instead: a visitor is waiting.
    let b = bot(json!({}), &[("a:api", json!({ "url": "https://x.example" })), ("m:message", say("Fine"))], &["start > a", "a > m"]);
    let mut t = Talk::new(b, |_| Outcome::Failed("no network".into()));
    assert_eq!(t.start(), ["Fine", "(Ended)"]);
    // Authors can say what counts as a failure.
    let b = bot(json!({}), &[("f/s:start", json!({})), ("f/e:end", json!({ "failed": "Only {{event.n}} left" }))], &["s > e"]);
    let mut t = Talk::new(b, nothing);
    assert_eq!(t.run("f", json!({ "n": 2 }), json!({})), ["failed: Only 2 left", "(Ended)"]);
}

#[test]
fn questions_need_a_visitor() {
    let b = bot(json!({}), &[("f/s:start", json!({})), ("f/q:question", json!({ "text": { "en": "Who?" }, "var": "who" }))], &["s > q"]);
    let mut t = Talk::new(b, nothing);
    assert_eq!(t.run("f", Value::Null, json!({})), ["Who?", "failed: this step needs a visitor, and nobody is there", "(Ended)"]);
}

#[test]
fn many_flows_at_once() {
    let b = bot(
        json!({ "flows": { "one": { "name": "One", "output": "double" }, "two": { "name": "Two" } }, "variables": { "keep": "me" } }),
        &[
            ("f/s:start", json!({})),
            ("f/b:batch", json!({ "flow": "one", "list": "event", "item": "n", "values": [{ "var": "who", "value": "{{keep}} {{n}}" }], "atOnce": 3, "var": "all" })),
            ("f/m:message", say("{{all}}")),
            ("f/no:message", say("{{error}} but {{all}}")),
            ("one/os:start", json!({})),
            ("two/ts:start", json!({})),
            ("g/gs:start", json!({})),
            ("g/gb:batch", json!({ "what": "all", "flows": ["one", "two", "gone"], "var": "all" })),
        ],
        &["s > b", "b > m", "b.else > no", "gs > gb"],
    );
    let host = |e: &Effect| match e {
        Effect::Flows { jobs, at_once } => {
            if jobs[0].vars.contains_key("n") {
                assert_eq!(*at_once, 3);
            }
            jobs.iter()
                .map(|j| match j.vars.get("n").and_then(Value::as_i64) {
                    Some(3) => json!({ "ok": false, "error": "three is bad" }),
                    Some(n) => {
                        assert_eq!((&j.vars["who"], &j.vars["i"]), (&json!(format!("me {n}")), &json!(n)));
                        json!({ "ok": true, "value": n * 2 })
                    }
                    None => json!({ "ok": true, "value": j.flow }),
                })
                .collect::<Value>()
        }
        other => panic!("{other:?}"),
    };
    let mut t = Talk::new(b, move |e| Outcome::Value(host(e)));
    assert_eq!(t.run("f", json!([1, 2]), json!({})), ["2, 4", "(Ended)"]);
    assert_eq!(t.run("f", json!([1, 2, 3, 4]), json!({})), ["1 of 4 failed: three is bad but 2, 4, , 8", "(Ended)"]);
    assert_eq!(t.run("f", json!([]), json!({}))[0], "(Ended)", "nothing to do is fine, and nothing is said about it");
    t.run("g", Value::Null, json!({}));
    assert_eq!(t.var("all"), &json!({ "double": "one", "Two": "two" }));
}

#[test]
fn a_colleague_decides() {
    let make = || {
        bot(
            json!({}),
            &[
                ("f/s:start", json!({})),
                (
                    "f/ok:approve",
                    json!({
                        "title": "Leave for {{event.who}}", "text": "{{event.days}} days", "var": "said", "wait": 3, "unit": "hours",
                        "fields": [{ "id": "a", "var": "until", "expect": "date", "label": { "en": "Until when" } }, { "id": "b", "var": "note", "optional": true }],
                        "ways": [{ "id": "y", "name": "Yes" }, { "id": "n", "name": "No" }],
                    }),
                ),
                ("f/yes:message", say("{{said.by}} said {{said.name}} until {{until}}")),
                ("f/no:message", say("No: {{said.note}}")),
                ("f/late:message", say("Nobody: {{error}}")),
            ],
            &["s > ok", "ok.y > yes", "ok.n > no", "ok.else > late"],
        )
    };
    let begin = || {
        let mut t = Talk::new(make(), nothing);
        assert_eq!(t.run("f", json!({ "who": "Ravi", "days": 3 }), json!({})), ["(Human)"]);
        t
    };
    let mut t = begin();
    let asks = t.engine().asks(&t.session).unwrap();
    assert_eq!(
        (&asks["title"], &asks["text"], &asks["fields"][0]["label"], &asks["fields"][1]["label"], &asks["ways"][0]["name"]),
        (&json!("Leave for Ravi"), &json!("3 days"), &json!("Until when"), &json!("Note"), &json!("Yes"))
    );
    assert_eq!(t.engine().deadline(&t.session), Some(3 * 3600));
    assert_eq!(t.decide("y", "", json!({})), Vec::<String>::new(), "something is missing, so nothing happens yet");
    assert_eq!(t.notes(), ["\"Until when\" is missing"]);
    t.decide("y", "", json!({ "until": "soon" }));
    assert_eq!(t.notes(), ["\"Until when\" doesn't fit: soon"]);
    t.decide("maybe", "", json!({}));
    assert_eq!(t.decide("y", "", json!({ "until": "2026-12-28" })), ["(Bot)", "Asha said Yes until 28 December 2026", "(Ended)"]);
    let mut t = begin();
    assert_eq!(t.decide("n", "Too many are away", json!({})), ["(Bot)", "No: Too many are away", "(Ended)"], "a no needs nothing filled in");
    let mut t = begin();
    assert_eq!(t.send(Input::Resume { replied: false }), ["(Bot)", "Nobody: nobody decided in time", "(Ended)"]);
}

#[test]
fn callers_get_answers() {
    let b = bot(
        json!({}),
        &[
            ("f/s:start", json!({})),
            (
                "f/a:answer",
                json!({ "status": 201, "headers": [{ "name": "X-Id", "value": "{{event.id}}" }], "body": "{\"id\": {{event.id}}, \"name\": \"{{event.name}}\"}" }),
            ),
            ("f/b:answer", json!({ "body": "=event" })),
            ("f/c:answer", json!({ "body": "Thanks, {{event.name}}" })),
            ("f/d:answer", json!({ "body": "{\"id\": nope}" })),
        ],
        &["s > a", "a > b", "b > c", "c > d"],
    );
    let mut t = Talk::new(b, nothing);
    let seen = t.run("f", json!({ "id": 7, "name": "A \"B\"" }), json!({}));
    assert_eq!(seen[0], "answer 201: {\"id\":7,\"name\":\"A \\\"B\\\"\"}");
    assert_eq!(seen[1], "answer 200: {\"id\":7,\"name\":\"A \\\"B\\\"\"}");
    assert_eq!(seen[2], "answer 200: \"Thanks, A \\\"B\\\"\"");
    assert!(seen[3].starts_with("failed: the answer isn't valid JSON"));
}

#[test]
fn files_databases_tools_and_waiting() {
    let b = bot(
        json!({ "tools": { "w": { "name": "Weather", "url": "https://w.example/{{input.city}}", "read": "response.t", "schema": { "type": "object", "properties": { "city": { "type": "string" } } } } } }),
        &[
            ("f/s:start", json!({})),
            ("f/r:file", json!({ "op": "read", "file": "{{event.file}}", "form": "rows", "var": "rows" })),
            ("f/q:sql", json!({ "server": "db", "query": "select * from t where n > :n", "values": [{ "var": ":n", "value": "=len(rows)" }], "var": "found" })),
            (
                "f/t:tool",
                json!({ "tool": "w", "values": [{ "var": "city", "value": "Puri" }, { "var": "x", "value": "" }], "var": "t", "save": [{ "var": "code", "value": "=status" }] }),
            ),
            ("f/w:pause", json!({ "seconds": 2, "unit": "hours", "call": true })),
            ("f/w2:pause", json!({ "at": "2026-12-24 09:00" })),
            ("f/w3:pause", json!({ "at": "2026-12-01" })),
            ("f/mk:file", json!({ "op": "make", "name": "Report {{today()}}", "kind": "csv", "data": "=found", "var": "file" })),
        ],
        &["s > r", "r > q", "q > t", "t > w", "w > w2", "w2 > w3", "w3 > mk"],
    );
    let mut t = Talk::new(b, |e| match e {
        Effect::File { op, file, form, .. } if op == "read" => {
            assert_eq!((file.as_str(), form.as_str()), ("/files/a.csv", "rows"));
            Outcome::Value(json!([{ "a": 1 }, { "a": 2 }]))
        }
        Effect::File { name, kind, data, .. } => {
            assert_eq!((name.as_str(), kind.as_str(), data), ("Report 2026-12-22", "csv", &json!([{ "n": 3 }])));
            Outcome::Value(json!({ "name": "Report 2026-12-22.csv", "url": "/files/b" }))
        }
        Effect::Sql { server, values, top, .. } => {
            assert_eq!((server.as_str(), values["n"].clone(), *top), ("db", json!(2), 1000));
            Outcome::Value(json!([{ "n": 3 }]))
        }
        Effect::Http { url, .. } => {
            assert_eq!(url, "https://w.example/Puri");
            Outcome::Http { status: 200, body: json!({ "t": 31 }) }
        }
        Effect::Wait { until, call: true } => {
            assert_eq!(*until, 1_797_930_000 + 7200);
            Outcome::Value(json!({ "paid": true }))
        }
        Effect::Wait { until, .. } => {
            assert_eq!(*until, 1_798_083_000);
            Outcome::Text(String::new())
        }
        other => panic!("{other:?}"),
    });
    assert_eq!(t.run("f", json!({ "file": { "url": "/files/a.csv", "name": "a.csv" } }), json!({})), ["(Ended)"]);
    assert_eq!((t.var("t"), t.var("code"), &t.var("file")["name"], &t.var("event")["paid"]), (&json!(31), &json!(200), &json!("Report 2026-12-22.csv"), &json!(true)));
}

#[test]
fn a_model_fills_in_a_form() {
    let make = || {
        bot(
            json!({}),
            &[
                ("f/s:start", json!({})),
                (
                    "f/ai:ai",
                    json!({ "useKnowledge": false, "input": "{{event.mail}}", "instructions": "Read the letter.", "var": "found", "model": "big", "server": "own", "pictures": "event.photo", "results": [{ "name": "topic", "needed": true }, { "name": "people", "kind": "number" }] }),
                ),
                ("f/m:message", say("{{found.topic}} {{found.people}}")),
            ],
            &["s > ai", "ai > m"],
        )
    };
    let event = json!({ "mail": "We are 40.", "photo": { "url": "/files/p.jpg" } });
    let mut answers = vec![reply("Sure: {\"people\": \"40\"}", &[]), reply("```json\n{\"topic\": \"visit\", \"people\": \"40\"}\n```", &[])].into_iter();
    let mut t = Talk::new(make(), move |_| answers.next().unwrap());
    assert_eq!(t.run("f", event.clone(), json!({})), ["visit 40", "(Ended)"]);
    assert_eq!(t.var("found"), &json!({ "topic": "visit", "people": 40 }));
    let Effect::Model { id, server, model, schema, messages, .. } = &t.effects[0] else { panic!() };
    assert_eq!((id.as_str(), server.as_str(), model.as_str(), &schema["required"]), ("", "own", "big", &json!(["topic"])));
    assert_eq!(messages[1].pictures, ["/files/p.jpg"]);
    let Effect::Model { messages, .. } = &t.effects[1] else { panic!() };
    assert_eq!(told(messages), ["user: That doesn't fit: \"topic\" is missing. Write the whole JSON object again, corrected."]);
    let mut t = Talk::new(make(), |_| reply("I can't", &[]));
    assert_eq!(t.run("f", event, json!({})), ["failed: the model's answer doesn't fit: it isn't a JSON object", "(Ended)"]);
    assert!(t.session.work.is_empty());
}

#[test]
fn steps_can_be_switched_off() {
    let b = bot(
        json!({}),
        &[
            ("a:message", json!({ "texts": [{ "en": "One" }], "_off": true, "_note": "Not yet", "_retry": { "times": 2 }, "_pin": { "status": 200 } })),
            ("c:condition", json!({ "branches": [{ "id": "x", "expr": "true" }], "_off": true })),
            ("m:message", say("Two")),
        ],
        &["start > a", "a > c", "c.x > a", "c.else > m"],
    );
    assert_eq!((b.nodes["a"].retry.times, b.nodes["a"].pin["status"].as_i64(), b.nodes["a"].note.as_str()), (2, Some(200), "Not yet"));
    let mut t = Talk::new(b, nothing);
    assert_eq!(t.start(), ["Two", "(Ended)"]);
}

#[test]
fn questions_in_automations_are_pointed_out() {
    let ask = |var: &str| json!({ "text": { "en": "Which?" }, "var": var });
    let b = bot(
        json!({
            "flows": { "f": { "name": "Report", "inputs": [{ "name": "day" }] }, "g": { "name": "More" }, "h": { "name": "Talk" } },
            "routines": { "r": { "name": "Every evening", "flow": "f", "at": "18:00" } },
        }),
        &[
            ("m:message", say("Hello")),
            ("f/fs:start", json!({})),
            ("f/known:form", json!({ "fields": [{ "id": "a", "text": { "en": "When?" }, "var": "day" }] })),
            ("f/checked:form", json!({ "fields": [{ "id": "a", "text": { "en": "When?" }, "var": "day" }], "confirm": true })),
            ("f/call:flow", json!({ "flow": "g" })),
            ("g/gs:start", json!({})),
            ("g/asks:question", ask("x")),
            ("h/hs:start", json!({})),
            ("h/talks:question", ask("y")),
        ],
        &["start > m", "fs > known", "known > checked", "checked > call", "gs > asks", "hs > talks"],
    );
    let found: Vec<String> = openbot_core::lint::check(&b).into_iter().filter(|i| i.text.starts_with("“Every evening” runs this flow")).filter_map(|i| i.node).collect();
    assert_eq!(found, ["asks", "checked"]);
}

#[test]
fn models_work_on_what_started_the_run() {
    let b = bot(
        json!({}),
        &[
            ("f/s:start", json!({})),
            ("f/a:ai", json!({ "useKnowledge": false, "var": "one" })),
            ("f/b:ai", json!({ "useKnowledge": false, "input": "Shorter: {{one}}", "var": "two" })),
            ("m:ai", json!({ "useKnowledge": false })),
        ],
        &["s > a", "a > b", "start > m"],
    );
    let told = |e: &Effect| match e {
        Effect::Model { messages, .. } => Outcome::Text(messages.last().unwrap().text.clone()),
        other => panic!("unexpected {other:?}"),
    };
    let mut t = Talk::new(b, told);
    assert_eq!(t.run("f", json!({ "text": "The lift is stuck" }), json!({})), [r#"{"text":"The lift is stuck"}"#, r#"Shorter: {"text":"The lift is stuck"}"#, "(Ended)"]);
}

#[test]
fn authors_hear_about_mistakes() {
    let b = bot(
        json!({
            "languages": ["en", "kn"],
            "agents": { "a": { "name": "Asha", "uses": [{ "id": "tool:gone" }, { "id": "flow:f" }, { "id": "ask:a" }], "results": [{ "name": "two words" }], "exits": [{ "id": "x" }] }, "b": { "name": "Ravi", "instructions": "Help {{nobody}}" } },
            "tools": { "t": { "name": "Weather", "url": "w.example", "read": "response.", "schema": { "type": "object", "properties": { "city": {} }, "required": ["city"] } }, "ok": { "name": "Fine", "about": "Is fine", "url": "https://{{secret.host}}/{{input.x}}", "read": "js: response.a?.b" } },
            "routines": { "r": { "name": "Daily", "flow": "f", "at": "25:00" }, "s": { "when": "cron", "cron": "x", "agent": "gone" }, "m": { "when": "mail", "agent": "b", "task": "Read it" } },
        }),
        &[
            ("ag:agent", json!({ "agent": "a" })),
            ("f/s:start", json!({})),
            ("f/m:email", json!({ "to": "a@example.org", "subject": { "en": "Hi" }, "text": { "en": "{{rows}}" } })),
            ("f/d:data", json!({ "list": "rows", "ops": [{ "what": "filter", "expr": "it.n >" }] })),
            ("f/q:sql", json!({ "query": "select {{x}}" })),
            ("f/t:tool", json!({ "tool": "t" })),
            ("f/b:batch", json!({ "flow": "f", "list": "rows" })),
            ("f/off:api", json!({ "_off": true })),
        ],
        &["start > ag", "s > m", "m > d", "d > q", "q > t", "t > b", "b > off"],
    );
    let issues = openbot_core::lint::check(&b);
    let all: Vec<String> =
        issues.iter().map(|i| format!("{} {}: {}", if i.error { "!" } else { "-" }, i.node.as_deref().or(i.about.as_deref()).unwrap_or(""), i.text)).collect();
    let text = all.join("\n");
    for wanted in [
        "! agent:a: Asha may use something that no longer exists (tool:gone).",
        "- agent:a: Asha hasn't been told what its job is.",
        "- agent:a: Describe what \"f\" does, so that Asha knows when to run it.",
        "! agent:a: Asha can't ask itself.",
        "! agent:a: \"two words\" can't be a name. Use letters, digits and _.",
        "! agent:a: Every way Asha's work can end needs a name.",
        "- agent:b: Nothing sets \"nobody\".",
        "! tool:t: The address must start with http:// or https://.",
        "! tool:t: \"response.\": expected a name after \".\" (at character 10)",
        "- tool:t: Describe what \"Weather\" does and when to use it. Agents decide by that.",
        "! routine:r: \"25:00\" is not a time of day, such as 09:30.",
        "! routine:s: The agent it puts to work no longer exists.",
        "! routine:m: Choose the mailbox.",
        "! d: \"it.n >\": expected a value (at character 7)",
        "! d: Name the variable that keeps the result.",
        "! q: Values don't belong into the query itself. Write :name there, and give the value below.",
        "! t: \"Weather\" needs a value for \"city\".",
        "! b: A flow can't run itself here: it would never end.",
        "- m: Nothing sets \"rows\".",
    ] {
        assert!(all.iter().any(|a| a == wanted), "{wanted} is missing in\n{text}");
    }
    assert!(!text.contains("tool:ok") && !text.contains(" off:"), "{text}");
    assert!(!text.contains("not translated"), "an automation needs no translations:\n{text}");
}

#[test]
fn a_web_page_is_no_answer() {
    let make = |read: &str| {
        bot(
            json!({ "tools": { "t": { "name": "Post", "url": "https://x.example", "read": read } }, "flows": { "f": { "name": "f", "output": "got" } } }),
            &[("f/s:start", json!({})), ("f/t:tool", json!({ "tool": "t", "var": "got" }))],
            &["s > t"],
        )
    };
    let page = "\n<!DOCTYPE HTML><html><body>Welcome! Please sign in.</body></html>";
    let run = |read: &str, body: Value| {
        let mut t = Talk::new(make(read), move |_| Outcome::Http { status: 200, body: body.clone() });
        let seen = t.run("f", Value::Null, json!({}));
        (seen[0].clone(), t.engine().output(&t.session))
    };
    let wrong = "failed: A web page came back instead of data. Check the address of this service.";
    for read in ["{id: response.id, link: response.link}", "response.id", "{sent: true}", "map(response, it.title)"] {
        assert_eq!(run(read, page.into()).0, wrong, "{read}");
    }
    // Reading web pages is fine, and so is data without anything in it.
    assert_eq!(run("cut(plain(response), 8)", page.into()).1, json!("Welcome…"));
    assert_eq!(run("{id: response.id}", json!({ "error": "" })), ("(Ended)".into(), json!({ "id": null })));
    assert_eq!(run("{sent: true}", "ok".into()).1, json!({ "sent": true }));
}
