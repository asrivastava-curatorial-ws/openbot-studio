//! Agents against stand-ins for every kind of model server, with tools, permissions, other agents and MCP.

mod help;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::Uri;
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::{Json, Router};
use help::*;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

/// A tool the bots here have: a flow that looks up a row.
fn library() -> Value {
    json!({
        "name": "Shows", "nodes": [
            { "id": "a", "type": "agent", "data": { "agent": "clerk" } },
            { "id": "f1", "type": "table", "flow": "find", "data": { "table": "shows", "op": "find", "filters": [{ "column": "hall", "is": "is", "value": "{{hall}}" }], "top": 1, "var": "row" } },
            { "id": "f2", "type": "set", "flow": "find", "data": { "items": [{ "var": "result", "value": "={show: row.name, time: row.time}" }] } },
            { "id": "f3", "type": "end", "flow": "find", "data": { "back": true } },
        ],
        "edges": ["start > a", "find_0 > f1", "f1 > f2", "f1.else > f2", "f2 > f3"],
        "flows": { "find": { "name": "Find a show", "about": "Finds what is on in a hall.", "inputs": [{ "name": "hall", "about": "The hall", "needed": true }], "output": "result" } },
        "agents": { "clerk": { "name": "Clerk", "instructions": "Help visitors.", "documents": "", "uses": [{ "id": "flow:find" }], "temperature": 0.2, "maxTokens": 500 } },
    })
}

fn shows() -> Value {
    json!([{ "id": "shows", "name": "Shows", "columns": [{ "name": "name", "kind": "text" }, { "name": "hall", "kind": "text" }, { "name": "time", "kind": "time" }],
        "rows": [{ "name": "Night sky", "hall": "Dome", "time": "11:00" }, { "name": "Beam engine", "hall": "Engine hall", "time": "14:00" }] }])
}

fn sse(events: &[Value]) -> Response {
    let text: String = events.iter().map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap_or("message"))).collect();
    ([("content-type", "text/event-stream")], text).into_response()
}

/// Asked first, it wants to use a tool; once it has the result, it answers. Each in the words of one API.
fn model(kind: &str, asked: usize) -> Response {
    let answer = "The night sky is at 11:00.";
    match (kind, asked) {
        ("ollama", 0) => {
            let call = json!({ "message": { "role": "assistant", "content": "", "tool_calls": [{ "function": { "name": "find_a_show", "arguments": { "hall": "Dome" } } }] }, "done": false });
            let end = json!({ "model": "m", "message": { "role": "assistant", "content": "" }, "done": true, "prompt_eval_count": 100, "eval_count": 10 });
            Body::from(format!("{call}\n{end}\n")).into_response()
        }
        ("ollama", _) => {
            let parts: String =
                answer.split_inclusive(' ').map(|w| json!({ "message": { "role": "assistant", "content": w }, "done": false }).to_string() + "\n").collect();
            Body::from(format!("{parts}{}\n", json!({ "message": { "content": "" }, "done": true, "prompt_eval_count": 120, "eval_count": 8 }))).into_response()
        }
        ("openai", 0) => sse(&[
            json!({ "choices": [{ "index": 0, "delta": { "role": "assistant", "content": null, "tool_calls": [{ "index": 0, "id": "call_7", "type": "function", "function": { "name": "find_a_show", "arguments": "" } }] } }] }),
            json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{ "index": 0, "function": { "arguments": "{\"hall\":" } }] } }] }),
            json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{ "index": 0, "function": { "arguments": " \"Dome\"}" } }] } }] }),
            json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": "tool_calls" }] }),
            json!({ "choices": [], "usage": { "prompt_tokens": 100, "completion_tokens": 10 } }),
        ]),
        ("openai", _) => sse(&[
            json!({ "choices": [{ "index": 0, "delta": { "content": "The night sky " } }] }),
            json!({ "choices": [{ "index": 0, "delta": { "content": "is at 11:00." } }] }),
            json!({ "choices": [], "usage": { "prompt_tokens": 120, "completion_tokens": 8 } }),
        ]),
        ("openai-responses", 0) => sse(&[
            json!({ "type": "response.created", "response": { "id": "r1" } }),
            json!({ "type": "response.output_item.done", "output_index": 0, "item": { "type": "reasoning", "id": "rs_1", "summary": [], "encrypted_content": "gAAA" } }),
            json!({ "type": "response.function_call_arguments.delta", "delta": "{\"hall\"" }),
            json!({ "type": "response.output_item.done", "output_index": 1, "item": { "type": "function_call", "id": "fc_1", "call_id": "call_7", "name": "find_a_show", "arguments": "{\"hall\":\"Dome\"}" } }),
            json!({ "type": "response.completed", "response": { "usage": { "input_tokens": 100, "output_tokens": 10 } } }),
        ]),
        ("openai-responses", _) => sse(&[
            json!({ "type": "response.output_text.delta", "delta": "The night sky " }),
            json!({ "type": "response.output_text.delta", "delta": "is at 11:00." }),
            json!({ "type": "response.output_item.done", "item": { "type": "message", "role": "assistant", "content": [{ "type": "output_text", "text": answer }] } }),
            json!({ "type": "response.completed", "response": { "usage": { "input_tokens": 120, "output_tokens": 8 } } }),
        ]),
        ("anthropic", 0) => sse(&[
            json!({ "type": "message_start", "message": { "usage": { "input_tokens": 100, "output_tokens": 1 } } }),
            json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "thinking", "thinking": "", "signature": "" } }),
            json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "thinking_delta", "thinking": "Look it up." } }),
            json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "signature_delta", "signature": "EqQB" } }),
            json!({ "type": "content_block_stop", "index": 0 }),
            json!({ "type": "content_block_start", "index": 1, "content_block": { "type": "tool_use", "id": "toolu_7", "name": "find_a_show", "input": {} } }),
            json!({ "type": "content_block_delta", "index": 1, "delta": { "type": "input_json_delta", "partial_json": "{\"hall\": " } }),
            json!({ "type": "content_block_delta", "index": 1, "delta": { "type": "input_json_delta", "partial_json": "\"Dome\"}" } }),
            json!({ "type": "content_block_stop", "index": 1 }),
            json!({ "type": "message_delta", "delta": { "stop_reason": "tool_use" }, "usage": { "output_tokens": 10 } }),
            json!({ "type": "message_stop" }),
        ]),
        ("anthropic", _) => sse(&[
            json!({ "type": "message_start", "message": { "usage": { "input_tokens": 120, "output_tokens": 1 } } }),
            json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } }),
            json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "The night sky " } }),
            json!({ "type": "ping" }),
            json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "is at 11:00." } }),
            json!({ "type": "message_delta", "delta": { "stop_reason": "end_turn" }, "usage": { "output_tokens": 8 } }),
        ]),
        (_, 0) => sse(&[
            json!({ "candidates": [{ "content": { "role": "model", "parts": [{ "functionCall": { "name": "find_a_show", "args": { "hall": "Dome" } }, "thoughtSignature": "CiQB" }] } }], "usageMetadata": { "promptTokenCount": 100, "candidatesTokenCount": 10 } }),
        ]),
        _ => sse(&[
            json!({ "candidates": [{ "content": { "role": "model", "parts": [{ "text": "The night sky " }] } }] }),
            json!({ "candidates": [{ "content": { "role": "model", "parts": [{ "text": "is at 11:00." }] } }], "usageMetadata": { "promptTokenCount": 120, "candidatesTokenCount": 8 } }),
        ]),
    }
}

/// A model server of one kind that notes what it is sent.
async fn server_of(kind: &'static str) -> (String, Log) {
    let log: Log = Arc::default();
    let handler = move |State(log): State<Log>, uri: Uri, body: Bytes| async move {
        let Ok(body) = serde_json::from_slice::<Value>(&body) else {
            return Json(json!({ "models": [{ "name": "m" }], "data": [{ "id": "m" }] })).into_response();
        };
        let nr = {
            let mut log = log.lock().unwrap();
            log.push((uri.path().to_string(), body));
            log.len() - 1
        };
        model(kind, nr)
    };
    (listen(Router::new().fallback(any(handler)).with_state(log.clone())).await, log)
}

/// A model server that says one line after the other, in Ollama's words. A line with `calls` uses tools.
async fn script(lines: Value) -> (String, Log) {
    let log: Log = Arc::default();
    let lines = Arc::new(Mutex::new(lines.as_array().unwrap().clone().into_iter()));
    let handler = move |State(log): State<Log>, uri: Uri, body: Bytes| async move {
        let Ok(body) = serde_json::from_slice::<Value>(&body) else { return Json(json!({ "models": [{ "name": "m" }] })).into_response() };
        log.lock().unwrap().push((uri.path().to_string(), body));
        let line = lines.lock().unwrap().next().unwrap_or(json!("(the script is over)"));
        let calls: Vec<Value> = line["calls"].as_array().into_iter().flatten().map(|c| json!({ "function": { "name": c[0], "arguments": c[1] } })).collect();
        let text = line.as_str().or(line["text"].as_str()).unwrap_or("");
        let said = json!({ "message": { "role": "assistant", "content": text, "tool_calls": calls }, "done": false });
        Body::from(format!("{said}\n{}\n", json!({ "message": { "content": "" }, "done": true, "prompt_eval_count": 50, "eval_count": 5 }))).into_response()
    };
    (listen(Router::new().fallback(any(handler)).with_state(log.clone())).await, log)
}

async fn begin(s: &Server, bot: &str) -> String {
    s.post(&format!("/api/v1/bots/{bot}/sessions"), json!({})).await["session"].as_str().unwrap().into()
}

async fn tell(s: &Server, session: &str, body: Value) -> Value {
    s.post(&format!("/api/v1/sessions/{session}/messages"), body).await
}

#[tokio::test(flavor = "multi_thread")]
async fn every_model_api_can_use_tools() {
    let s = Server::start(|_| {}).await;
    let result = "{\"show\":\"Night sky\",\"time\":\"11:00\"}";
    for (kind, values) in [
        ("ollama", json!({})),
        ("openai", json!({ "key": "k" })),
        ("openai-responses", json!({ "key": "k", "model": "m" })),
        ("anthropic", json!({ "key": "k", "model": "m" })),
        ("gemini", json!({ "key": "k", "model": "m" })),
    ] {
        let (url, log) = server_of(kind).await;
        let mut values = values;
        values["url"] = url.clone().into();
        let server = s.connect(kind, values).await;
        let mut bot = library();
        bot["agents"]["clerk"]["server"] = server.into();
        bot["name"] = kind.into();
        let id = s.whole(bot, shows()).await;
        let session = begin(&s, &id).await;
        let r = tell(&s, &session, json!({ "text": "What is on in the dome?" })).await;
        assert_eq!(r["reply"], "The night sky is at 11:00.", "{kind}: {r}");
        let log = log.lock().unwrap().clone();
        assert_eq!(log.len(), 2, "{kind}: {log:?}");
        let (first, second) = (&log[0].1, log[1].1.to_string());
        // The tool is described with its schema, and the result goes back in the way the API wants.
        let (tool, back) = match kind {
            "ollama" => (first["tools"][0]["function"].clone(), &log[1].1["messages"]),
            "openai" => (first["tools"][0]["function"].clone(), &log[1].1["messages"]),
            "openai-responses" => (first["tools"][0].clone(), &log[1].1["input"]),
            "anthropic" => (first["tools"][0].clone(), &log[1].1["messages"]),
            _ => (first["tools"][0]["functionDeclarations"][0].clone(), &log[1].1["contents"]),
        };
        assert_eq!(tool["name"], "find_a_show", "{kind}");
        let schema = ["parameters", "input_schema", "parametersJsonSchema"].iter().map(|k| &tool[*k]).find(|v| !v.is_null()).unwrap();
        assert_eq!((&schema["properties"]["hall"]["type"], &schema["required"]), (&json!("string"), &json!(["hall"])), "{kind}");
        let back = back.as_array().unwrap();
        let last = back.last().unwrap();
        match kind {
            "ollama" => assert_eq!((&last["role"], &last["content"], &last["tool_name"]), (&json!("tool"), &json!(result), &json!("find_a_show"))),
            "openai" => assert_eq!(
                (&last["role"], &last["content"], &last["tool_call_id"], &back[back.len() - 2]["tool_calls"][0]["id"]),
                (&json!("tool"), &json!(result), &json!("call_7"), &json!("call_7"))
            ),
            "openai-responses" => {
                assert_eq!((&last["type"], &last["output"], &last["call_id"]), (&json!("function_call_output"), &json!(result), &json!("call_7")));
                assert!(second.contains("gAAA"), "its thoughts have to come along: {second}");
            }
            "anthropic" => {
                assert_eq!(
                    (&last["content"][0]["type"], &last["content"][0]["content"], &last["content"][0]["tool_use_id"]),
                    (&json!("tool_result"), &json!(result), &json!("toolu_7"))
                );
                let before = &back[back.len() - 2]["content"];
                assert_eq!(
                    (&before[0]["type"], &before[0]["signature"], &before[1]["input"]),
                    (&json!("thinking"), &json!("EqQB"), &json!({ "hall": "Dome" })),
                    "{before}"
                );
            }
            _ => {
                assert_eq!(
                    (&last["parts"][0]["functionResponse"]["name"], &last["parts"][0]["functionResponse"]["response"]["output"]),
                    (&json!("find_a_show"), &json!(result))
                );
                assert!(second.contains("CiQB"), "its signature has to come along: {second}");
            }
        }
        // What it cost is counted by model.
        let stats = s.get(&format!("/api/bots/{id}/stats")).await;
        let tokens = stats["totals"]["tokens"].as_object().unwrap();
        let sum = |end: &str| tokens.iter().filter(|(k, _)| k.ends_with(end)).map(|(_, v)| v.as_i64().unwrap()).sum::<i64>();
        assert_eq!((sum("|in"), sum("|out")), (220, 18), "{kind}: {tokens:?}");
        assert_eq!(stats["totals"]["tool"]["Find a show"], 1, "{kind}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn visitors_and_staff_agree_first() {
    let s = Server::start(|_| {}).await;
    let call = json!({ "calls": [["add_to_shows", { "name": "Lasers", "hall": "Dome", "time": "16:00" }]] });
    let (url, log) = script(json!([call, "Noted!", call, "Then not.", call, "A colleague agreed."])).await;
    s.connect("ollama", json!({ "url": url })).await;
    let mut bot = library();
    bot["agents"]["clerk"]["uses"] = json!([{ "id": "table:shows", "may": ["add"], "ask": "visitor" }]);
    let id = s.whole(bot.clone(), shows()).await;
    let session = begin(&s, &id).await;
    let r = tell(&s, &session, json!({ "text": "Add the lasers at four" })).await;
    let wait = r["events"].as_array().unwrap().iter().find(|e| e["t"] == "wait").unwrap();
    assert_eq!(wait["choices"].as_array().unwrap().len(), 2, "{r}");
    let rows = |id: String| {
        let s = &s;
        async move { s.get(&format!("/api/bots/{id}/tables/shows/rows")).await["rows"].as_array().unwrap().len() }
    };
    assert_eq!(rows(id.clone()).await, 2, "nothing is done before they agree");
    assert_eq!(tell(&s, &session, json!({ "text": "yes" })).await["reply"], "Noted!");
    assert_eq!(rows(id.clone()).await, 3);
    tell(&s, &session, json!({ "text": "And once more" })).await;
    assert_eq!(tell(&s, &session, json!({ "text": "no" })).await["reply"], "Then not.");
    assert_eq!(rows(id.clone()).await, 3);
    assert!(log.lock().unwrap().last().unwrap().1.to_string().to_lowercase().contains("didn't agree"), "the agent is told so: {}", log.lock().unwrap().last().unwrap().1);

    // The same with a colleague, who finds it in the inbox.
    bot["agents"]["clerk"]["uses"][0]["ask"] = "staff".into();
    bot["name"] = "Asks staff".into();
    let id = s.whole(bot, shows()).await;
    let session = begin(&s, &id).await;
    tell(&s, &session, json!({ "text": "Add the lasers" })).await;
    let talk = s.get(&format!("/api/conversations/{session}")).await;
    assert!(talk["asks"]["text"].as_str().unwrap_or("").contains("Lasers") || talk["asks"].to_string().contains("Lasers"), "{talk}");
    assert_eq!(rows(id.clone()).await, 2);
    s.post(&format!("/api/conversations/{session}"), json!({ "do": "decide", "way": "yes" })).await;
    for _ in 0..200 {
        if rows(id.clone()).await == 3 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(rows(id).await, 3);
    let said = s.get(&format!("/api/v1/sessions/{session}")).await["messages"].to_string();
    assert!(said.contains("A colleague agreed."), "{said}");
}

#[tokio::test(flavor = "multi_thread")]
async fn agents_work_together_and_alone() {
    let s = Server::start(|_| {}).await;
    let lines = json!([
        { "calls": [["ask_researcher", { "task": "What is on in the dome?" }]] },
        { "calls": [["find_shows", { "hall": "Dome" }]] },
        "Night sky at 11:00.",
        { "calls": [["finish", { "summary": 12 }]] },
        { "calls": [["finish", { "summary": "Night sky at 11", "shows": 1 }]] },
    ]);
    let (url, log) = script(lines).await;
    s.connect("ollama", json!({ "url": url })).await;
    let bot = json!({
        "name": "Team", "nodes": [], "edges": [], "flows": {},
        "agents": {
            "lead": { "name": "Lead", "instructions": "Divide the work.", "documents": "", "uses": [{ "id": "ask:researcher" }], "results": [{ "name": "summary", "needed": true }, { "name": "shows", "kind": "number", "needed": true }] },
            "researcher": { "name": "Researcher", "about": "Looks things up.", "instructions": "Look it up.", "documents": "", "uses": [{ "id": "table:shows", "may": ["find"] }] },
        },
    });
    let id = s.whole(bot, shows()).await;
    // Given a task by another program, with nobody to talk to.
    let r = s.post(&format!("/api/v1/bots/{id}/agents/lead/run"), json!({ "task": "What is on?" })).await;
    assert_eq!((&r["state"], &r["output"]["summary"], &r["output"]["shows"]), (&json!("done"), &json!("Night sky at 11"), &json!(1)), "{r}");
    let run = s.get(&format!("/api/bots/{id}/runs/{}", r["run"].as_str().unwrap())).await;
    let work: Vec<&Value> = run["steps"].as_array().unwrap().iter().flat_map(|p| p["work"].as_array().into_iter().flatten()).collect();
    let agents: std::collections::BTreeSet<&str> = work.iter().filter_map(|w| w["agent"].as_str()).collect();
    assert_eq!(agents.into_iter().collect::<Vec<_>>(), ["lead", "researcher"], "{run}");
    assert_eq!(run["tokens"], json!([250, 25]));
    let log = log.lock().unwrap();
    // The researcher sees its own instructions and the task, not what the lead was told.
    let seen = log[1].1["messages"].to_string();
    assert!(seen.contains("Look it up.") && seen.contains("What is on in the dome?") && !seen.contains("Divide the work."), "{seen}");
    // A wrong ending is refused with a reason the model can act on.
    assert!(log[4].1["messages"].to_string().contains("shows"), "{}", log[4].1["messages"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn one_bot_uses_another_through_mcp() {
    let s = Server::start(|_| {}).await;
    let mut library = library();
    library["access"] = json!({ "tools": ["flow:find", "documents"], "openTools": true });
    library["name"] = "Library".into();
    let id = s.whole(library, shows()).await;
    let offers = s.get(&format!("/api/bots/{id}/offers")).await;
    assert_eq!(offers["names"], json!({ "flow:find": "find_a_show", "documents": "search_documents" }));
    let address = format!("{}/mcp/{id}/{}", s.url, offers["token"].as_str().unwrap());

    // The other one connects to it, and takes over its tool.
    let server = s.connect("mcp-http", json!({ "url": address })).await;
    let found = s.post("/api/tools/read", json!({ "server": server })).await;
    let tool = found["tools"].as_array().unwrap().iter().find(|t| t["tool"]["tool"] == "find_a_show").unwrap()["tool"].clone();
    assert_eq!(tool["schema"]["required"], json!(["hall"]), "{tool}");
    let (url, log) = script(json!([{ "calls": [["find_a_show", { "hall": "Engine hall" }]] }, "At two."])).await;
    s.connect("ollama", json!({ "url": url })).await;
    let bot = json!({ "name": "Guide", "nodes": [{ "id": "a", "type": "agent", "data": { "agent": "g" } }], "edges": ["start > a"], "tools": { "t": tool }, "agents": { "g": { "name": "Guide", "instructions": "Help.", "documents": "", "uses": [{ "id": "tool:t" }] } } });
    let guide = s.whole(bot, json!([])).await;
    let session = begin(&s, &guide).await;
    assert_eq!(tell(&s, &session, json!({ "text": "When does the engine run?" })).await["reply"], "At two.");
    assert!(log.lock().unwrap()[1].1["messages"].to_string().contains("Beam engine"));
    let runs = s.runs(&id, 1).await;
    assert_eq!((&runs[0]["by"], &runs[0]["state"]), (&json!("mcp"), &json!("done")));

    // A new address ends the old one at once.
    s.post(&format!("/api/bots/{id}/address"), json!({ "what": "mcp" })).await;
    let (status, _) = s.send("POST", "/api/tools/read", Some(json!({ "server": server }))).await;
    assert!(!status.is_success());
}

#[tokio::test(flavor = "multi_thread")]
async fn tools_from_what_a_service_publishes() {
    let s = Server::start(|_| {}).await;
    let (api, log) = fake(|path, body| if path == "/v2/shows" { json!({ "made": body["name"] }) } else { json!({ "path": path }) }).await;
    let describe = |extra: Value| {
        let mut paths = json!({ "/shows": { "post": { "operationId": "addShow", "summary": "Adds a show", "requestBody": { "required": true, "content": { "application/json": { "schema": { "type": "object", "properties": { "name": { "type": "string", "description": "Its name" } }, "required": ["name"] } } } } } } });
        if !extra.is_null() {
            paths["/shows"]["post"]["requestBody"]["content"]["application/json"]["schema"]["properties"]["hall"] = extra;
        }
        json!({ "openapi": "3.1.0", "info": { "title": "Show plan", "version": "2" }, "servers": [{ "url": format!("{api}/v2") }], "components": { "securitySchemes": { "key": { "type": "apiKey", "in": "header", "name": "X-Key" } } }, "security": [{ "key": [] }], "paths": paths }).to_string()
    };
    let read = s.post("/api/tools/read", json!({ "text": describe(Value::Null) })).await;
    let tool = &read["tools"][0]["tool"];
    assert_eq!((&read["title"], &tool["method"], &tool["url"]), (&json!("Show plan"), &json!("POST"), &json!(format!("{api}/v2/shows"))), "{read}");
    // The key it asks for is one of the stored ones, never part of the bot.
    let secret = read["secrets"][0]["name"].as_str().unwrap().to_string();
    assert!(tool["headers"].to_string().contains(&format!("secret.{secret}")), "{tool}");
    s.ok("PUT", "/api/settings", Some(json!({ "secrets": { secret: "open-sesame" } }))).await;
    let bot = s.whole(json!({ "name": "Planner", "nodes": [say("hi", "Hello")], "edges": ["start > hi"], "tools": { "add": tool } }), json!([])).await;
    let tried = s.post(&format!("/api/bots/{bot}/tools/try"), json!({ "tool": tool, "input": { "name": "Lasers" }, "vars": {} })).await;
    assert_eq!((&tried["ok"], &tried["got"]["made"]), (&json!(true), &json!("Lasers")), "{tried}");
    assert!(!tried.to_string().contains("open-sesame"), "keys never come back: {tried}");
    assert_eq!(log.lock().unwrap().last().unwrap().1, json!({ "name": "Lasers" }));
    // Without what it needs, nothing is sent.
    let n = log.lock().unwrap().len();
    let (status, e) = s.send("POST", &format!("/api/bots/{bot}/tools/try"), Some(json!({ "tool": tool, "input": {}, "vars": {} }))).await;
    assert!(status == 400 && e["error"].as_str().unwrap().contains("\"name\" is missing"), "{e}");
    assert_eq!(log.lock().unwrap().len(), n);
}

#[tokio::test(flavor = "multi_thread")]
async fn models_that_think_get_room_for_it() {
    // Up to 2000 tokens go into thinking, as with many models that can't be told not to.
    let log: Log = Arc::default();
    let handler = |State(log): State<Log>, uri: Uri, body: Bytes| async move {
        let Ok(body) = serde_json::from_slice::<Value>(&body) else { return Json(json!({ "data": [{ "id": "m" }] })).into_response() };
        let room = body["max_tokens"].as_u64().unwrap();
        log.lock().unwrap().push((uri.path().to_string(), body.clone()));
        let part = |delta: Value, end: Value| json!({ "choices": [{ "index": 0, "delta": delta, "finish_reason": end }] });
        let used = |out: u64| json!({ "choices": [], "usage": { "prompt_tokens": 30, "completion_tokens": out } });
        if room < 2000 {
            return sse(&[part(json!({ "reasoning_content": "Let me see. " }), Value::Null), part(json!({}), json!("length")), used(room)]);
        }
        let sorting = body["messages"].to_string().contains("Reply with the number only");
        let answer = if sorting { "2" } else { "It is at 11:00." };
        sse(&[
            part(json!({ "reasoning_content": "Let me see. Yes." }), Value::Null),
            part(json!({ "content": answer }), Value::Null),
            part(json!({}), json!("stop")),
            used(2010),
        ])
    };
    let url = listen(Router::new().fallback(any(handler)).with_state(log.clone())).await;
    let s = Server::start(|_| {}).await;
    s.connect("openai", json!({ "url": url })).await;
    let bot = json!({
        "name": "Thinks", "nodes": [
            { "id": "t", "type": "route", "data": { "useAi": true, "intents": [{ "id": "i1", "label": "Food", "phrases": ["Where can I eat?"] }, { "id": "i2", "label": "Shows", "phrases": ["When does it begin?"] }] } },
            { "id": "ai", "type": "ai", "data": { "useKnowledge": false, "keepGoing": false } },
            { "id": "no", "type": "message", "data": { "texts": [{ "en": "Which one?" }] } },
        ],
        "edges": ["start > t", "t.i2 > ai", "t.i1 > no", "t.else > no"],
    });
    let id = s.whole(bot, json!([])).await;
    let session = begin(&s, &id).await;
    let r = tell(&s, &session, json!({ "text": "ಪ್ರದರ್ಶನ ಯಾವಾಗ?" })).await;
    assert_eq!(r["reply"], "It is at 11:00.", "{r}");
    let asked: Vec<u64> = log.lock().unwrap().iter().map(|l| l.1["max_tokens"].as_u64().unwrap()).collect();
    assert_eq!(asked, [16, 4016, 4400], "it is learned once");
    // What went into thinking has to be paid as well.
    let stats = s.get(&format!("/api/bots/{id}/stats")).await;
    let tokens = stats["totals"]["tokens"].as_object().unwrap();
    assert_eq!(tokens.iter().filter(|(k, _)| k.ends_with("|out")).map(|(_, v)| v.as_i64().unwrap()).sum::<i64>(), 16 + 2010 + 2010, "{tokens:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn slow_models_may_take_their_time() {
    // A word every 0.4 seconds, with one second allowed. Asked about pumps, it falls silent.
    let handler = |body: Bytes| async move {
        if body.is_empty() {
            return Json(json!({ "models": [{ "name": "m" }] })).into_response();
        }
        let silent = String::from_utf8_lossy(&body).contains("pumps");
        let lines = futures_util::stream::unfold(0, move |i| async move {
            tokio::time::sleep(std::time::Duration::from_millis(if silent && i > 1 { 5000 } else { 400 })).await;
            let words = ["It ", "takes ", "a ", "while", "."];
            let line = words.get(i).map(|w| json!({ "message": { "content": w }, "done": false }))?;
            Some((Ok::<_, std::io::Error>(format!("{line}\n")), i + 1))
        });
        Body::from_stream(lines).into_response()
    };
    let url = listen(Router::new().fallback(any(handler))).await;
    let s = Server::start(|_| {}).await;
    let all = s.get("/api/settings").await;
    let mut def = all["apis"].as_array().unwrap().iter().find(|a| a["def"]["id"] == "ollama").unwrap()["def"].clone();
    def["calls"]["chat"]["timeout"] = 1.into();
    s.post("/api/apis", def).await;
    s.connect("ollama", json!({ "url": url })).await;
    let mut bot = library();
    bot["agents"]["clerk"]["uses"] = json!([]);
    bot["agents"]["clerk"]["fallback"] = json!({ "en": "Please ask at the desk." });
    let id = s.whole(bot, shows()).await;
    let session = begin(&s, &id).await;
    let began = std::time::Instant::now();
    assert_eq!(tell(&s, &session, json!({ "text": "How long?" })).await["reply"], "It takes a while.");
    assert!(began.elapsed().as_secs_f64() > 1.9);
    assert_eq!(tell(&s, &session, json!({ "text": "And the pumps?" })).await["reply"], "Please ask at the desk.");
}

#[tokio::test(flavor = "multi_thread")]
async fn models_that_go_round_in_circles_are_stopped() {
    let sent = Arc::new(Mutex::new(0));
    let handler = |State(sent): State<Arc<Mutex<u32>>>, body: Bytes| async move {
        if body.is_empty() {
            return Json(json!({ "models": [{ "name": "m" }] })).into_response();
        }
        let lines = futures_util::stream::unfold(0, move |i| {
            let sent = sent.clone();
            async move {
                tokio::time::sleep(std::time::Duration::from_millis(2)).await;
                *sent.lock().unwrap() += 1;
                let text = if i == 0 { "Whales are big. " } else { "They live in the sea. " };
                Some((Ok::<_, std::io::Error>(format!("{}\n", json!({ "message": { "content": text }, "done": false }))), i + 1))
            }
        });
        Body::from_stream(lines).into_response()
    };
    let url = listen(Router::new().fallback(any(handler)).with_state(sent.clone())).await;
    let s = Server::start(|_| {}).await;
    s.connect("ollama", json!({ "url": url })).await;
    let mut bot = library();
    bot["agents"]["clerk"]["uses"] = json!([]);
    let id = s.whole(bot, shows()).await;
    let session = begin(&s, &id).await;
    let r = tell(&s, &session, json!({ "text": "Tell me about whales" })).await;
    assert_eq!(r["reply"], "Whales are big. They live in the sea. …", "{r}");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let first = *sent.lock().unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(*sent.lock().unwrap(), first, "the model was told to stop");
    assert!(first < 200, "{first}");
}

#[tokio::test(flavor = "multi_thread")]
async fn agents_get_into_trouble_gracefully() {
    let s = Server::start(|_| {}).await;
    // It invents a tool, gives the wrong input, and then won't stop using one.
    let again = json!({ "calls": [["find_a_show", { "hall": "Dome" }]] });
    let (url, log) = script(json!([{ "calls": [["order_pizza", {}]] }, { "calls": [["find_a_show", {}]] }, again, again, again, again, again])).await;
    s.connect("ollama", json!({ "url": url })).await;
    let mut bot = library();
    bot["agents"]["clerk"]["rounds"] = 5.into();
    bot["agents"]["clerk"]["fallback"] = json!({ "en": "Please ask at the desk." });
    let id = s.whole(bot, shows()).await;
    let session = begin(&s, &id).await;
    let r = tell(&s, &session, json!({ "text": "What is on?" })).await;
    assert_eq!(r["reply"], "Please ask at the desk.", "{r}");
    let log = log.lock().unwrap();
    assert!(log.len() <= 6, "{}", log.len());
    assert!(log[1].1["messages"].to_string().contains("There is no tool"), "{}", log[1].1["messages"]);
    assert!(log[2].1["messages"].to_string().contains("hall"), "{}", log[2].1["messages"]);
    // When no more tools are left to it, it is told to answer.
    assert!(log.last().unwrap().1["tools"].is_null() || log.last().unwrap().1["messages"].to_string().contains("answer"), "{}", log.last().unwrap().1);
}
