//! Runs the real server against stand-ins for the services it talks to.

mod help;

use axum::extract::{Json, State};
use axum::routing::{any, get};
use axum::Router;
use futures_util::{SinkExt, StreamExt};
use help::*;
use openbot_server::storage::Folders;
use openbot_server::{serve, Options};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

#[tokio::test(flavor = "multi_thread")]
async fn signing_in_and_roles() {
    let s = Server::start(|_| {}).await;
    let http = client();
    let post = |path: &str, body: Value| http.post(format!("{}{path}", s.url)).json(&body).send();
    assert_eq!(http.get(format!("{}/api/bots", s.url)).send().await.unwrap().status(), 401);
    assert_eq!(post("/api/login", json!({ "key": "wrong" })).await.unwrap().status(), 401);
    let r = post("/api/login", json!({ "key": s.run.app.owner_key })).await.unwrap();
    let cookie = r.headers()["set-cookie"].to_str().unwrap().to_string();
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));

    // An owner invites an editor, who sets a password.
    let made = s.post("/api/users", json!({ "name": "Asha", "role": "editor" })).await;
    let invite = made["invite"].as_str().unwrap();
    assert_eq!(post("/api/invite", json!({ "invite": invite })).await.unwrap().json::<Value>().await.unwrap()["name"], "Asha");
    assert_eq!(post("/api/invite", json!({ "invite": invite, "password": "short" })).await.unwrap().status(), 400);
    let r = post("/api/invite", json!({ "invite": invite, "password": "correct horse battery" })).await.unwrap();
    let asha = r.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    assert_eq!(post("/api/invite", json!({ "invite": invite, "password": "correct horse battery" })).await.unwrap().status(), 400, "links work once");
    let as_asha = |method: &str, path: &str| http.request(method.parse().unwrap(), format!("{}{path}", s.url)).header("cookie", &asha);
    assert_eq!(as_asha("GET", "/api/bots").send().await.unwrap().status(), 200);
    assert_eq!(as_asha("GET", "/api/settings").send().await.unwrap().status(), 403, "editors can't see settings");
    assert_eq!(as_asha("POST", "/api/storage/keep").send().await.unwrap().status(), 403);
    // Another website, or another port on this computer, can't use her cookie.
    let r = as_asha("POST", "/api/bots").header("origin", "http://127.0.0.1:3000").json(&json!({ "name": "x" })).send().await.unwrap();
    assert_eq!(r.status(), 403);
    let r = as_asha("POST", "/api/bots").header("origin", s.url.clone()).json(&json!({ "name": "x" })).send().await.unwrap();
    assert_eq!(r.status(), 200);

    assert_eq!(post("/api/login", json!({ "name": "asha", "password": "correct horse battery" })).await.unwrap().status(), 200);
    for _ in 0..5 {
        assert_eq!(post("/api/login", json!({ "name": "asha", "password": "guess" })).await.unwrap().status(), 401);
    }
    assert_eq!(post("/api/login", json!({ "name": "asha", "password": "correct horse battery" })).await.unwrap().status(), 429, "guessing is slowed down");

    // Turning an account off ends its sessions at once.
    s.ok("PUT", &format!("/api/users/{}", made["id"].as_str().unwrap()), Some(json!({ "disabled": true }))).await;
    assert_eq!(as_asha("GET", "/api/bots").send().await.unwrap().status(), 401);
    let log = s.get("/api/activity").await.to_string();
    assert!(log.contains("added account") && log.contains("failed to sign in") && log.contains("disabled account"));
}

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect(s: &Server, path: &str) -> Socket {
    let mut req = format!("{}{path}", s.url.replace("http", "ws")).into_client_request().unwrap();
    req.headers_mut().insert("authorization", s.key().parse().unwrap());
    tokio_tungstenite::connect_async(req).await.unwrap().0
}

async fn next(ws: &mut Socket, kind: &str) -> Value {
    loop {
        let m = tokio::time::timeout(Duration::from_secs(8), ws.next()).await.unwrap_or_else(|_| panic!("no {kind}")).unwrap().unwrap();
        if let Message::Text(t) = m {
            let v: Value = serde_json::from_str(&t).unwrap();
            if v["t"] == kind {
                return v;
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn two_people_edit_together() {
    let s = Server::start(|_| {}).await;
    let id = s.post("/api/bots", json!({ "template": "guide" })).await["id"].as_str().unwrap().to_string();
    assert_eq!(id, "museum-guide");
    let (mut a, mut b) = (connect(&s, "/api/ws").await, connect(&s, "/api/ws").await);
    for ws in [&mut a, &mut b] {
        ws.send(Message::text(json!({ "t": "open", "bot": id }).to_string())).await.unwrap();
        assert_eq!(next(ws, "doc").await["doc"]["name"], "Museum guide");
    }
    let edit = |path: Value, value: Value| Message::text(json!({ "t": "ops", "bot": id, "token": "t1", "ops": [{ "path": path, "value": value }] }).to_string());
    a.send(edit(json!(["nodes", "hello", "data", "texts", "0", "en"]), json!("Good morning"))).await.unwrap();
    let seen = next(&mut b, "ops").await;
    assert_eq!((seen["rev"].as_i64(), seen["ops"][0]["value"].as_str()), (Some(2), Some("Good morning")));
    // A change that would break the bot is refused, and the sender gets the true document back.
    b.send(edit(json!(["nodes", "start"]), json!({ "id": "start", "type": "teleport" }))).await.unwrap();
    let no = next(&mut b, "reject").await;
    assert_eq!((no["rev"].as_i64(), no["doc"]["nodes"]["start"]["type"].as_str()), (Some(2), Some("start")));
    b.send(Message::text(json!({ "t": "at", "node": "hello" }).to_string())).await.unwrap();
    loop {
        let people = next(&mut a, "people").await;
        if people["people"].as_array().unwrap().iter().any(|p| p["node"] == "hello") {
            break;
        }
    }
    assert_eq!(s.get(&format!("/api/bots/{id}")).await["doc"]["nodes"]["hello"]["data"]["texts"][0]["en"], "Good morning");
}

#[tokio::test(flavor = "multi_thread")]
async fn publishing_versions_and_the_public_api() {
    let s = Server::start(|_| {}).await;
    let id = s.bot("Hall helper", json!([
        { "id": "q", "type": "question", "data": { "text": { "en": "Which hall?" }, "expect": "choice", "var": "hall", "choices": [{ "id": "a", "label": { "en": "Engines" } }, { "id": "b", "label": { "en": "Space" } }] } },
        say("m", "{{hall}} is upstairs"),
    ]), &["start > q", "q.a > m", "q.b > m"]).await;
    let http = client();
    let public = |path: String, body: Value| http.post(format!("{}{path}", s.url)).json(&body).send();
    let begun: Value = public(format!("/api/v1/bots/{id}/sessions"), json!({})).await.unwrap().json().await.unwrap();
    assert_eq!(begun["reply"], "Which hall?");
    let session = begun["session"].as_str().unwrap();
    let r: Value = public(format!("/api/v1/sessions/{session}/messages"), json!({ "text": "space" })).await.unwrap().json().await.unwrap();
    assert_eq!(r["reply"], "Space is upstairs");
    assert!(!r.to_string().contains("trace"), "visitors don't see the author's notes");

    // The live bot doesn't change until it is published again.
    let v = s.get(&format!("/api/bots/{id}/versions")).await;
    assert_eq!((v["live"].as_i64(), v["changed"].as_bool()), (Some(1), Some(false)));
    let mut ws = connect(&s, "/api/ws").await;
    ws.send(Message::text(json!({ "t": "open", "bot": id }).to_string())).await.unwrap();
    ws.send(Message::text(json!({ "t": "ops", "bot": id, "token": "x", "ops": [{ "path": ["nodes", "q", "data", "text", "en"], "value": "Pick a hall" }] }).to_string()))
        .await
        .unwrap();
    next(&mut ws, "ops").await;
    let again = |id: String| public(format!("/api/v1/bots/{id}/sessions"), json!({}));
    assert_eq!(again(id.clone()).await.unwrap().json::<Value>().await.unwrap()["reply"], "Which hall?");
    // Testing the draft needs a sign-in.
    assert_eq!(public(format!("/api/v1/bots/{id}/sessions"), json!({ "draft": true })).await.unwrap().status(), 401);
    assert_eq!(s.post(&format!("/api/v1/bots/{id}/sessions"), json!({ "draft": true })).await["reply"], "Pick a hall");
    s.post(&format!("/api/bots/{id}/publish"), json!({ "note": "Friendlier" })).await;
    assert_eq!(again(id.clone()).await.unwrap().json::<Value>().await.unwrap()["reply"], "Pick a hall");
    s.post(&format!("/api/bots/{id}/revert"), json!({ "version": 1 })).await;
    assert_eq!(again(id.clone()).await.unwrap().json::<Value>().await.unwrap()["reply"], "Which hall?");

    // Mistakes stop publishing.
    ws.send(Message::text(json!({ "t": "ops", "bot": id, "token": "x", "ops": [{ "path": ["nodes", "q", "data", "choices"], "value": [] }] }).to_string()))
        .await
        .unwrap();
    next(&mut ws, "ops").await;
    let (status, e) = s.send("POST", &format!("/api/bots/{id}/publish"), Some(json!({}))).await;
    assert!(status == 400 && e["error"].as_str().unwrap().contains("at least one choice"), "{e}");
    s.ok("DELETE", &format!("/api/bots/{id}/publish"), None).await;
    assert_eq!(again(id).await.unwrap().status(), 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn documents_and_a_local_model() {
    let s = Server::start(|_| {}).await;
    let ai = json!([{ "id": "ai", "type": "ai", "data": { "keepGoing": true, "instructions": "Be brief." } }]);
    let id = s.bot("Doc bot", ai, &["start > ai"]).await;
    let add = |name: &str, body: &'static str| s.http.post(format!("{}/api/bots/{id}/docs?name={name}", s.url)).header("authorization", s.key()).body(body).send();
    assert_eq!(add("guide.md", "# Dome\nThe dome opened in 1965 and seats three hundred.\n\n# Engines\nThe steam engine runs at noon.").await.unwrap().status(), 200);
    assert_eq!(add("photo.exe", "MZ").await.unwrap().status(), 400);
    let hits = s.get(&format!("/api/bots/{id}/search?q=when%20does%20the%20steam%20engine%20run&lang=en")).await;
    assert_eq!(hits[0]["answer"], "The steam engine runs at noon.");

    // No model yet: the bot quotes the document.
    s.post(&format!("/api/bots/{id}/publish"), json!({})).await;
    let start = s.post(&format!("/api/v1/bots/{id}/sessions"), json!({})).await;
    let session = start["session"].as_str().unwrap().to_string();
    let r = s.post(&format!("/api/v1/sessions/{session}/messages"), json!({ "text": "When did the dome open?" })).await;
    assert_eq!(r["reply"], "The dome opened in 1965 and seats three hundred.");
    assert_eq!(r["events"][0]["sources"][0]["name"], "guide.md");

    let (url, log) = ollama().await;
    let values = json!({ "url": url, "embedModel": "bge-m3:latest" });
    let tried = s.post("/api/connections/test", json!({ "connection": { "api": "ollama", "values": values } })).await;
    assert_eq!(tried["models"], json!(["bge-m3:latest", "gemma:2b"]));
    s.post("/api/connections", json!({ "api": "ollama", "enabled": true, "values": values })).await;

    // Streamed over a socket: text arrives in pieces, sentences are ready to speak, thinking is hidden.
    let mut ws = connect(&s, &format!("/api/v1/sessions/{session}/ws")).await;
    assert!(next(&mut ws, "hello").await["history"].as_array().unwrap().len() >= 2);
    ws.send(Message::text(json!({ "t": "text", "text": "Tell me about the dome" }).to_string())).await.unwrap();
    let (mut typed, mut spoken) = (String::new(), vec![]);
    let done = loop {
        let Message::Text(t) = tokio::time::timeout(Duration::from_secs(8), ws.next()).await.unwrap().unwrap().unwrap() else { continue };
        let v: Value = serde_json::from_str(&t).unwrap();
        match v["t"].as_str().unwrap() {
            "delta" => typed.push_str(v["text"].as_str().unwrap()),
            "say" => spoken.push(v["text"].as_str().unwrap().to_string()),
            "message" => break v,
            _ => {}
        }
    };
    assert_eq!(typed, "The dome opened in 1965. It seats three hundred people.");
    assert_eq!(done["text"], typed);
    assert_eq!(spoken, ["The dome opened in 1965.", "It seats three hundred people."]);
    let (_, asked) = log.lock().unwrap().last().unwrap().clone();
    assert_eq!((asked["model"].as_str(), asked["think"].as_bool()), (Some("gemma:2b"), Some(false)), "it skips the embedding model");
    let system = asked["messages"][0]["content"].as_str().unwrap();
    assert!(system.contains("Be brief.") && system.contains("[1] Dome: The dome opened"), "{system}");

    // The same over plain HTTP, for other programs.
    let r = s
        .http
        .post(format!("{}/api/v1/sessions/{session}/messages", s.url))
        .header("accept", "text/event-stream")
        .json(&json!({ "text": "dome?" }))
        .send()
        .await
        .unwrap();
    let body = r.text().await.unwrap();
    assert!(body.contains("\"t\":\"delta\"") && body.trim_end().ends_with("data: {\"t\":\"idle\"}"), "{body}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_website_brings_along_only_what_visitors_need() {
    let s = Server::start(|_| {}).await;
    let step = |id: &str, flow: &str, kind: &str, data: Value| json!({ "id": id, "flow": flow, "type": kind, "data": data });
    let bot = json!({
        "id": "desk", "name": "Desk",
        "flows": { "ask": { "name": "Ask us" }, "nightly": { "name": "Nightly" } },
        "agents": {
            "guide": { "name": "Guide", "instructions": "SECRET-GUIDE", "labels": ["public"], "fallback": { "en": "No idea." } },
            "clerk": { "name": "Clerk", "instructions": "SECRET-CLERK" }
        },
        "tools": { "crm": { "name": "CRM", "url": "https://crm.internal.example/SECRET-URL" } },
        "routines": { "r": { "name": "Report", "flow": "nightly", "when": "time", "at": "02:00" } },
        "access": { "tools": ["agent:clerk"] },
        "ai": { "system": "SECRET-SYSTEM" },
        "nodes": [
            step("shows", "main", "table", json!({ "table": "shows", "op": "find" })),
            step("book", "main", "table", json!({ "table": "bookings", "op": "add", "values": [{ "var": "name", "value": "=contact.name" }] })),
            step("mail", "main", "email", json!({ "to": "SECRET-DESK@example.org", "subject": { "en": "Booking" }, "text": { "en": "New" } })),
            step("go", "main", "flow", json!({ "flow": "ask" })),
            step("guide", "ask", "agent", json!({ "agent": "guide" })),
            step("clerk", "nightly", "agent", json!({ "agent": "clerk", "input": "Write the report" })),
            step("boss", "nightly", "email", json!({ "to": "SECRET-BOSS@example.org", "subject": { "en": "Report" }, "text": { "en": "Here" } }))
        ],
        "edges": ["start > shows", "shows > book", "book > mail", "mail > go", "ask_0 > guide", "nightly_0 > clerk", "clerk > boss"]
    });
    let columns = json!([{ "name": "name" }]);
    let table = |id: &str, name: &str, row: &str| json!({ "id": id, "name": name, "columns": columns, "rows": [{ "name": row }] });
    let id = s.whole(bot, json!([table("shows", "Shows", "Dome show"), table("bookings", "Bookings", "SECRET-VISITOR"), table("staff", "Staff", "SECRET-STAFF")])).await;
    for (name, labels, text) in [("open.txt", "public", "The dome opened in 1965."), ("staff.txt", "staff", "The safe is SECRET-SAFE.")] {
        let r = s.http.post(format!("{}/api/bots/{id}/docs?name={name}&labels={labels}", s.url)).header("authorization", s.key()).body(text).send().await.unwrap();
        assert!(r.status().is_success());
    }
    s.post(&format!("/api/bots/{id}/publish"), json!({})).await;

    let told = s.get(&format!("/api/bots/{id}/site/limits")).await.to_string();
    assert!(told.contains("every row of “Shows”,") && told.contains("all of “open.txt”,") && !told.contains("staff"), "{told}");
    let bytes = s.http.get(format!("{}/api/bots/{id}/site", s.url)).header("authorization", s.key()).send().await.unwrap().bytes().await.unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut text = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("bot.json").unwrap(), &mut text).unwrap();
    let leaks: Vec<&str> = text.match_indices("SECRET").map(|(i, _)| &text[i..(i + 20).min(text.len())]).collect();
    assert!(leaks.is_empty(), "{leaks:?}");
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!((v["bot"]["agents"]["guide"]["fallback"]["en"].as_str(), v["bot"]["agents"].as_object().unwrap().len()), (Some("No idea."), 1));
    assert_eq!(
        v["tables"].as_array().unwrap().iter().map(|t| (t["id"].as_str().unwrap(), t["rows"].as_array().map_or(0, Vec::len))).collect::<Vec<_>>(),
        [("bookings", 0), ("shows", 1)]
    );
    assert_eq!(v["chunks"][0]["text"], "The dome opened in 1965.");
    assert_eq!((v["bot"]["flows"].as_object().unwrap().len(), v["docs"].as_array().unwrap().len()), (1, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn how_documents_are_searched_can_be_set() {
    let s = Server::start(|_| {}).await;
    // A model that finds the third of the passages it is shown the best, and then the first.
    let (url, log) = fake(|path, body| match path {
        "/api/tags" => json!({ "models": [{ "name": "judge" }] }),
        _ => {
            assert!(body["messages"][0]["content"].as_str().unwrap().contains("JSON Schema"), "{body}");
            json!({ "message": { "content": "{\"best\":[3,1,99]}" }, "done": true })
        }
    })
    .await;
    s.post("/api/connections", json!({ "api": "ollama", "enabled": true, "values": { "url": url } })).await;
    let id = s.bot("Reader", json!([{ "id": "k", "type": "knowledge", "data": {} }]), &["start > k"]).await;
    let set = async |reading: Value| {
        let mut doc = s.get(&format!("/api/bots/{id}")).await["doc"].clone();
        doc["reading"] = reading;
        s.ok("DELETE", &format!("/api/bots/{id}"), None).await;
        s.post("/api/bots/import", json!({ "format": "openbot-bundle/1", "bot": doc })).await;
    };
    let add = async |name: &str, text: String| {
        let r = s.http.post(format!("{}/api/bots/{id}/docs?name={name}", s.url)).header("authorization", s.key()).body(text).send().await.unwrap();
        r.json::<Value>().await.unwrap()["passages"].as_u64().unwrap()
    };
    let long: String = (0..60).map(|i| format!("Sentence number {i} is about the gears of a clock. ")).collect();
    let usual = add("long.txt", long.clone()).await;
    set(json!({ "size": 200 })).await;
    let short = add("short.txt", long).await;
    assert!(usual >= 4 && short > usual * 2, "{usual} and {short}");

    set(json!({ "sort": true })).await;
    for (name, text) in [("a.txt", "The lift is out of order today."), ("b.txt", "The lift was built in 1962."), ("c.txt", "The lift is next to the big gate.")] {
        add(name, text.into()).await;
    }
    let names = |hits: Value| hits.as_array().unwrap().iter().map(|h| h["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let before = names(s.get(&format!("/api/bots/{id}/search?q=where%20is%20the%20lift&lang=en")).await);
    let shown = log.lock().unwrap().last().unwrap().1["messages"][1]["content"].as_str().unwrap().to_string();
    let place =
        |name: &str| ["out of order", "1962", "big gate"].iter().zip(["a.txt", "b.txt", "c.txt"]).find(|(_, n)| *n == name).map(|(t, _)| shown.find(t).unwrap()).unwrap();
    // What it was shown third is now on top, and what it was shown first comes next.
    assert_eq!(before.len(), 3);
    assert!(place(&before[1]) < place(&before[2]) && place(&before[2]) < place(&before[0]), "{before:?} {shown}");
}

#[tokio::test(flavor = "multi_thread")]
async fn telegram_end_to_end_with_an_edited_api() {
    let s = Server::start(|_| {}).await;
    let id = s.bot("Tele", json!([
        { "id": "q", "type": "question", "data": { "text": { "en": "Tea or coffee?" }, "expect": "choice", "var": "d", "choices": [{ "id": "t", "label": { "en": "Tea" } }, { "id": "c", "label": { "en": "Coffee" } }] } },
        { "id": "h", "type": "handoff", "data": {} }, say("m", "One {{d}} coming up"),
    ]), &["start > q", "q.t > m", "q.c > h", "h > m"]).await;
    let queue: Arc<Mutex<Vec<Value>>> = Arc::default();
    let q = queue.clone();
    let (url, log) = fake(move |path, _| {
        if path.ends_with("/getUpdates") {
            std::thread::sleep(Duration::from_millis(30));
            return json!({ "ok": true, "result": std::mem::take(&mut *q.lock().unwrap()) });
        }
        json!({ "ok": true, "result": { "username": "vitm_test_bot" } })
    })
    .await;
    // Telegram "changes" its API: messages now go to another address, with another field name.
    let mut def = s.get("/api/settings").await["apis"].as_array().unwrap().iter().find(|a| a["def"]["id"] == "telegram").unwrap()["def"].clone();
    def["calls"]["text"]["url"] = "{{url}}/v2/bot{{token}}/send".into();
    def["calls"]["text"]["body"] = json!({ "chat": "=peer", "message": "{{text}}" });
    let shown =
        s.post("/api/apis/preview", json!({ "def": def, "call": "text", "connection": { "api": "telegram", "values": { "token": "SECRET-1", "url": url } } })).await;
    let shown = shown["request"].as_str().unwrap();
    assert!(shown.contains("/v2/bot•••/send") && shown.contains("\"message\": \"Hello!\"") && !shown.contains("SECRET"), "{shown}");
    let sample = json!({ "result": [{ "update_id": 1, "message": { "chat": { "id": 5 }, "text": "hi" } }] });
    assert_eq!(s.post("/api/apis/preview", json!({ "def": def, "sample": sample })).await["messages"][0]["text"], "hi");
    s.post("/api/apis", def.clone()).await;
    let mut broken = def;
    broken["calls"]["text"]["body"] = json!({ "chat": "=peer +" });
    assert_eq!(s.send("POST", "/api/apis", Some(broken)).await.0, 400, "mistakes are caught when saving");

    s.post("/api/connections", json!({ "api": "telegram", "enabled": true, "bot": id, "values": { "token": "SECRET-1", "url": url } })).await;
    let sent = |path: &'static str| {
        let log = log.clone();
        move || log.lock().unwrap().iter().rev().find(|(p, _)| p.ends_with(path)).map(|(_, b)| b.clone())
    };
    let update = |n: i64, v: Value| {
        let mut v = v;
        v["update_id"] = n.into();
        queue.lock().unwrap().push(v);
    };
    update(1, json!({ "message": { "chat": { "id": 5 }, "from": { "first_name": "Ravi" }, "text": "/start" } }));
    let asked = wait_for("the question", sent("/sendMessage")).await;
    assert_eq!(asked["reply_markup"]["inline_keyboard"][1][0], json!({ "text": "Coffee", "callback_data": "c" }));
    assert_eq!(asked["chat_id"], 5);
    update(2, json!({ "callback_query": { "id": "cb1", "message": { "chat": { "id": 5 } }, "data": "c" } }));
    let text = wait_for("the handoff text", sent("/v2/botSECRET-1/send")).await;
    assert_eq!(text, json!({ "chat": 5, "message": "Connecting you to one of our staff…" }));
    wait_for("the tap to be acknowledged", sent("/answerCallbackQuery")).await;

    // A colleague answers from the studio and hands back; both reach Telegram.
    let list = s.get("/api/conversations?mode=human").await;
    let chat = format!("/api/conversations/{}", list[0]["id"].as_str().unwrap());
    assert_eq!(list[0]["name"], "Ravi");
    s.post(&chat, json!({ "do": "reply", "text": "Hello Ravi, on my way" })).await;
    assert_eq!(sent("/send")().unwrap()["message"], "Hello Ravi, on my way");
    s.post(&chat, json!({ "do": "return" })).await;
    assert_eq!(sent("/send")().unwrap()["message"], "One Coffee coming up");
    // Repeats are ignored.
    let before = log.lock().unwrap().iter().filter(|(p, _)| p.ends_with("/send") || p.ends_with("/sendMessage")).count();
    update(2, json!({ "callback_query": { "id": "cb1", "message": { "chat": { "id": 5 } }, "data": "c" } }));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(log.lock().unwrap().iter().filter(|(p, _)| p.ends_with("/send") || p.ends_with("/sendMessage")).count(), before);

    let shown = s.get("/api/settings").await;
    assert!(!shown.to_string().contains("SECRET-1"), "secrets never leave the server");
    let conn = shown["settings"]["connections"][0].clone();
    assert!(shown["status"][conn["id"].as_str().unwrap()]["text"].as_str().unwrap().contains("@vitm_test_bot"));
    // Saving the form as shown keeps the hidden token.
    s.post("/api/connections", conn).await;
    assert_eq!(s.run.app.settings().connections[0].values["token"], "SECRET-1");
    s.ok("DELETE", "/api/apis/telegram", None).await;
    assert!(s.run.app.api("telegram").unwrap().calls["text"].url.ends_with("/sendMessage"));
}

#[tokio::test(flavor = "multi_thread")]
async fn quick_messages_are_answered_in_order() {
    let s = Server::start(|_| {}).await;
    let ask = json!({ "id": "q", "type": "question", "data": { "text": { "en": "Next?" }, "expect": "text", "var": "x" } });
    let id = s.bot("Echo", json!([ask, say("m", "You said {{x}}")]), &["start > q", "q > m", "m > q"]).await;
    let queue: Arc<Mutex<Vec<Value>>> = Arc::default();
    let q = queue.clone();
    let (url, log) = fake(move |path, _| {
        if path.ends_with("/getUpdates") {
            std::thread::sleep(Duration::from_millis(30));
            return json!({ "ok": true, "result": std::mem::take(&mut *q.lock().unwrap()) });
        }
        if path.ends_with("/getFile") {
            std::thread::sleep(Duration::from_millis(400));
            return json!({ "ok": true, "result": { "file_path": "photos/1.jpg" } });
        }
        json!({ "ok": true, "result": { "username": "echo_bot" } })
    })
    .await;
    s.post("/api/connections", json!({ "api": "telegram", "enabled": true, "bot": id, "values": { "token": "T", "url": url } })).await;
    let from = |n: i64, mut message: Value| {
        message["chat"] = json!({ "id": 7 });
        json!({ "update_id": n, "message": message })
    };
    let said = || log.lock().unwrap().iter().filter(|(p, _)| p.ends_with("/sendMessage")).map(|(_, b)| b["text"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    queue.lock().unwrap().push(from(1, json!({ "text": "/start" })));
    wait_for("the question", || (!said().is_empty()).then_some(())).await;
    // The picture takes a while to fetch; the words sent right after it have to wait.
    queue.lock().unwrap().extend([
        from(2, json!({ "photo": [{ "file_id": "p" }], "caption": "one" })),
        from(3, json!({ "text": "two" })),
        from(4, json!({ "text": "three" })),
    ]);
    wait_for("the last answer", || said().iter().any(|t| t.contains("three")).then_some(())).await;
    let all = said().join("\n");
    let at = |w: &str| all.find(&format!("You said {w}")).unwrap_or_else(|| panic!("no {w} in {all}"));
    assert!(at("one") < at("two") && at("two") < at("three"), "{all}");
}

#[tokio::test(flavor = "multi_thread")]
async fn whatsapp_webhook_is_verified_and_answered() {
    use hmac::Mac;
    let s = Server::start(|_| {}).await;
    let id = s.bot("Wa", json!([say("m", "Hello from the museum")]), &["start > m"]).await;
    let (url, log) = fake(|_, _| json!({ "messages": [{ "id": "x" }] })).await;
    let c = s.post("/api/connections", json!({ "api": "whatsapp", "enabled": true, "bot": id, "values": { "phoneId": "99", "token": "TOK", "appSecret": "shh", "verifyToken": "check-me", "url": url } })).await;
    let hook = format!("{}/hooks/{}", s.url, c["id"].as_str().unwrap());
    let http = client();
    let r = http.get(format!("{hook}?hub.mode=subscribe&hub.verify_token=check-me&hub.challenge=12345")).send().await.unwrap();
    assert_eq!(r.text().await.unwrap(), "12345");
    assert_eq!(http.get(format!("{hook}?hub.mode=subscribe&hub.verify_token=wrong&hub.challenge=1")).send().await.unwrap().status(), 403);
    let body = json!({ "entry": [{ "changes": [{ "value": { "messages": [{ "from_user_id": "IN.42", "id": "wamid.1", "text": { "body": "Hi" } }] } }] }] }).to_string();
    let sign = |body: &str| {
        let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(b"shh").unwrap();
        mac.update(body.as_bytes());
        format!("sha256={}", openbot_server::auth::hex(&mac.finalize().into_bytes()))
    };
    let send = |sig: String| http.post(&hook).header("x-hub-signature-256", sig).body(body.clone()).send();
    assert_eq!(send("sha256=00".into()).await.unwrap().status(), 401);
    assert_eq!(send(sign(&body)).await.unwrap().status(), 200);
    let reply = wait_for("the reply", || log.lock().unwrap().iter().find(|(_, b)| b["type"] == "text").cloned()).await;
    assert_eq!(reply.0, "/v27.0/99/messages");
    assert_eq!((reply.1["recipient"].as_str(), reply.1.get("to"), reply.1["text"]["body"].as_str()), (Some("IN.42"), None, Some("Hello from the museum")));
}

#[tokio::test(flavor = "multi_thread")]
async fn api_steps_only_reach_allowed_hosts() {
    let s = Server::start(|_| {}).await;
    let (url, log) = fake(|_, _| json!({ "seats": 12 })).await;
    let port = url.rsplit(':').next().unwrap().to_string();
    let flow = |host: &str| {
        json!([
            { "id": "a", "type": "api", "data": { "url": format!("http://{host}:{port}/seats"), "save": [{ "var": "n", "value": "=response.seats" }] } }, say("ok", "{{n}} seats"), say("no", "Not available"),
        ])
    };
    let edges = ["start > a", "a > ok", "a.else > no"];
    let good = s.bot("Good", flow("127.0.0.1"), &edges).await;
    let bad = s.bot("Bad", flow("localhost.internal.example"), &edges).await;
    assert_eq!(s.post(&format!("/api/v1/bots/{good}/sessions"), json!({})).await["reply"], "12 seats");
    assert_eq!(s.post(&format!("/api/v1/bots/{bad}/sessions"), json!({})).await["reply"], "Not available");
    assert_eq!(log.lock().unwrap().len(), 1);
    assert!(s.get(&format!("/api/bots/{bad}/problems")).await.to_string().contains("are blocked"));
}

#[tokio::test(flavor = "multi_thread")]
async fn deploying_to_another_server() {
    let token = "a-long-enough-deploy-token";
    let online = Server::start(|o| {
        o.public_only = true;
        o.studio = Some(([127, 0, 0, 1], 0).into());
        o.address = Some("https://bots.example.org/".into());
        o.deploy_token = Some(token.into());
    })
    .await;
    let s = Server::start(|_| {}).await;
    let id = s.bot("Travels", json!([say("m", "Hello, world")]), &["start > m"]).await;
    assert_eq!(s.send("POST", "/api/targets", Some(json!({ "url": online.url, "token": "wrong-token" }))).await.0, 400);
    let target = s.post("/api/targets", json!({ "url": online.url, "token": token })).await["id"].clone();
    assert!(!s.get("/api/targets").await.to_string().contains(token));
    let r = s.post(&format!("/api/bots/{id}/deploy"), json!({ "target": target })).await;
    assert_eq!(r["url"], format!("{}/b/{id}", online.url));
    assert_eq!(online.post(&format!("/api/v1/bots/{id}/sessions"), json!({})).await["reply"], "Hello, world");
    // The public server has no studio, even for someone with its key.
    for path in ["/api/bots", "/api/settings", "/api/me", "/"] {
        assert_eq!(online.send("GET", path, None).await.0, 404, "{path}");
    }
    // Deploying again replaces it.
    let r = s.post(&format!("/api/bots/{id}/deploy"), json!({ "target": target })).await;
    assert_eq!(r["missing"], json!([]));
    assert_eq!(online.get("/api/v1/bots").await.as_array().unwrap().len(), 1);
    // That studio has a door of its own, for whoever sets it up.
    let door = online.run.studio_url().unwrap();
    let places = s.http.get(format!("{}/api/places", door.split("/#").next().unwrap())).header("authorization", online.key()).send().await.unwrap();
    assert_eq!(places.json::<Value>().await.unwrap()["public"], "https://bots.example.org");
    // What a bot needs besides itself is named, because it doesn't come along.
    let helper = json!({
        "name": "Helper", "nodes": [say("m", "Hi"), { "id": "e", "type": "email", "data": { "to": "a@example.org", "subject": { "en": "S" }, "text": { "en": "T" } } }], "edges": ["start > m", "m > e"],
        "tools": { "t": { "name": "Seats", "about": "Free seats", "url": "https://api.example.net/seats", "headers": [{ "name": "X-Key", "value": "{{secret.seats}}" }] } },
        "agents": { "a": { "name": "Clerk", "about": "Books", "instructions": "Book.", "uses": [{ "id": "tool:t" }] } },
    });
    let id = s.whole(helper, json!([])).await;
    let r = s.post(&format!("/api/bots/{id}/deploy"), json!({ "target": target })).await;
    let missing: Vec<&str> = r["missing"].as_array().unwrap().iter().map(|m| m.as_str().unwrap()).collect();
    assert_eq!(missing.len(), 4, "{missing:#?}");
    for (one, wanted) in missing.iter().zip([
        "Calls to api.example.net are blocked",
        "Sending email isn't set up",
        "There is no AI model",
        "There is no key and no sign-in named \"seats\"",
    ]) {
        assert!(one.starts_with(wanted), "{one}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn moving_the_projects_folder_while_running() {
    let s = Server::start(|_| {}).await;
    let id = s.bot("Mover", json!([say("m", "Still here")]), &["start > m"]).await;
    let to = s.dir.join("other drive");
    let plan = s.post("/api/storage/plan", json!({ "kind": "projects", "to": to })).await;
    assert_eq!((plan["problem"].clone(), plan["reuse"].as_bool()), (Value::Null, Some(false)));
    s.post("/api/storage/move", json!({ "kind": "projects", "to": to })).await;
    wait_for("the move", || s.run.app.jobs().iter().find(|j| j.kind == "storage" && j.state != "running").map(|j| assert_eq!(j.state, "done", "{}", j.error))).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(s.get("/api/storage").await["projects"]["path"], json!(to));
    assert!(to.join("openbot.db").exists() && !s.dir.join("projects/openbot.db").exists());
    assert_eq!(s.post(&format!("/api/v1/bots/{id}/sessions"), json!({})).await["reply"], "Still here");
    // Moving back onto a folder with someone else's files is refused.
    std::fs::create_dir_all(s.dir.join("photos")).unwrap();
    std::fs::write(s.dir.join("photos/a.jpg"), "x").unwrap();
    assert_eq!(s.send("POST", "/api/storage/move", Some(json!({ "kind": "projects", "to": s.dir.join("photos") }))).await.0, 400);
}

#[tokio::test(flavor = "multi_thread")]
async fn embedding_is_limited_to_allowed_websites() {
    let s = Server::start(|_| {}).await;
    let id = s.bot("Shy", json!([say("m", "Hi")]), &["start > m"]).await;
    let mut ws = connect(&s, "/api/ws").await;
    ws.send(Message::text(json!({ "t": "open", "bot": id }).to_string())).await.unwrap();
    ws.send(Message::text(json!({ "t": "ops", "bot": id, "token": "x", "ops": [{ "path": ["access", "sites"], "value": ["https://good.example"] }] }).to_string()))
        .await
        .unwrap();
    next(&mut ws, "ops").await;
    s.post(&format!("/api/bots/{id}/publish"), json!({})).await;
    let page = s.http.get(format!("{}/w/{id}", s.url)).send().await.unwrap();
    let csp = page.headers()["content-security-policy"].to_str().unwrap().to_string();
    assert!(csp.contains("frame-ancestors 'self' https://good.example"), "{csp}");
    let from = |origin: &str| s.http.post(format!("{}/api/v1/bots/{id}/sessions", s.url)).header("origin", origin).json(&json!({})).send();
    assert_eq!(from("https://good.example").await.unwrap().headers()["access-control-allow-origin"], "https://good.example");
    assert!(from("https://bad.example").await.unwrap().headers().get("access-control-allow-origin").is_none());
    let studio = s.http.get(format!("{}/", s.url)).send().await.unwrap();
    assert!(studio.headers()["content-security-policy"].to_str().unwrap().contains("frame-ancestors 'none'"));
}

// ---- Version 0.2 -------------------------------------------------------------------------------

/// Starts a published conversation and returns its id.
async fn begin(s: &Server, bot: &str) -> String {
    s.post(&format!("/api/v1/bots/{bot}/sessions"), json!({})).await["session"].as_str().unwrap().to_string()
}

async fn tell(s: &Server, session: &str, body: Value) -> String {
    s.post(&format!("/api/v1/sessions/{session}/messages"), body).await["reply"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn tables_code_and_statistics() {
    let s = Server::start(|_| {}).await;
    let step = |id: &str, kind: &str, data: Value| json!({ "id": id, "type": kind, "data": data });
    let id = s
        .bot(
            "Booking",
            json!([
                step("ask", "question", json!({ "text": { "en": "How many seats?" }, "expect": "number", "var": "n" })),
                step("find", "table", json!({ "table": "shows", "op": "find", "filters": [{ "column": "left", "is": "atleast", "value": "=n" }], "sort": "left", "top": 1, "var": "found" })),
                step("any", "condition", json!({ "branches": [{ "id": "yes", "expr": "len(found) > 0" }] })),
                step("code", "code", json!({ "code": "vars.show = vars.found; return { rest: vars.show.left - vars.n }", "save": [{ "var": "rest", "value": "=result.rest" }] })),
                step("take", "table", json!({ "table": "shows", "op": "change", "filters": [{ "column": "id", "is": "is", "value": "=show.id" }], "values": [{ "var": "left", "value": "=rest" }] })),
                step("goal", "track", json!({ "name": "booked", "values": [] })),
                say("ok", "Booked {{show.name}}, {{rest}} left"),
                say("full", "Sold out"),
            ]),
            &["start > ask", "ask > find", "find > any", "any.yes > code", "any.else > full", "code > take", "take > goal", "goal > ok", "ok > ask", "full > ask"],
        )
        .await;
    // The table a step names is made by its author; here it comes as a file.
    let made = s.post(&format!("/api/bots/{id}/tables"), json!({ "name": "Shows", "columns": [{ "name": "name" }] })).await;
    let table = made["id"].as_str().unwrap().to_string();
    let csv = "Name,Left\nTaramandal,3\n3D film,1\n";
    let r = s.http.post(format!("{}/api/bots/{id}/tables/{table}/csv", s.url)).header("authorization", s.key()).body(csv).send().await.unwrap();
    assert!(r.status().is_success(), "{}", r.text().await.unwrap());
    let doc = s.get(&format!("/api/bots/{id}/tables/{table}/rows?sort=left")).await;
    assert_eq!(doc["columns"], json!([{ "name": "name", "kind": "text" }, { "name": "left", "kind": "number" }]));
    assert_eq!((doc["rows"][0]["name"].as_str(), doc["total"].as_i64()), (Some("3D film"), Some(2)));
    // Point the steps at it, publish, and talk.
    let mut bundle: Value =
        serde_json::from_slice(&s.http.get(format!("{}/api/bots/{id}/export", s.url)).header("authorization", s.key()).send().await.unwrap().bytes().await.unwrap())
            .unwrap();
    assert_eq!(bundle["tables"][0]["rows"].as_array().unwrap().len(), 2);
    for step in ["find", "take"] {
        bundle["bot"]["nodes"][step]["data"]["table"] = table.clone().into();
    }
    let id = s.post("/api/bots/import", bundle).await["id"].as_str().unwrap().to_string();
    s.post(&format!("/api/bots/{id}/publish"), json!({ "note": "first" })).await;
    let talk = begin(&s, &id).await;
    assert_eq!(tell(&s, &talk, json!({ "text": "2" })).await, "Booked Taramandal, 1 left\nHow many seats?");
    assert_eq!(tell(&s, &talk, json!({ "text": "2" })).await, "Sold out\nHow many seats?");
    let rows = s.get(&format!("/api/bots/{id}/tables/{table}/rows?q=tara")).await;
    assert_eq!(rows["rows"][0]["left"], 1);
    // Renaming a column keeps what is in it.
    let to = json!({ "columns": [{ "name": "title", "was": "name" }, { "name": "left", "kind": "number" }] });
    s.ok("PUT", &format!("/api/bots/{id}/tables/{table}"), Some(to)).await;
    assert_eq!(s.get(&format!("/api/bots/{id}/tables/{table}/rows?q=tara")).await["rows"][0]["title"], "Taramandal");
    let (status, _) = s.send("POST", &format!("/api/bots/{id}/tables/{table}/rows"), Some(json!({ "nothing": 1 }))).await;
    assert_eq!(status, 400);
    // Several at once: a new one, and a change.
    let many = json!([{ "title": "Night sky", "left": 9 }, { "id": 2, "left": 5 }]);
    let ids = s.post(&format!("/api/bots/{id}/tables/{table}/rows"), many).await;
    assert_eq!((ids[0]["id"].as_i64(), ids[1]["id"].as_i64()), (Some(3), Some(2)), "{ids}");
    assert_eq!(s.get(&format!("/api/bots/{id}/tables/{table}/rows?sort=left")).await["rows"][0]["title"], "Taramandal");
    let page = s.get(&format!("/api/bots/{id}/tables/{table}/rows?descending=true&count=1&from=1")).await;
    assert_eq!((page["rows"].as_array().unwrap().len(), page["rows"][0]["id"].as_i64(), page["total"].as_i64()), (1, Some(2), Some(3)), "{page}");
    // And it was counted, without saying who did it.
    let stats = s.get(&format!("/api/bots/{id}/stats?days=7")).await;
    assert_eq!(
        (stats["totals"]["goal"]["booked"].as_i64(), stats["totals"]["start"][""].as_i64(), stats["totals"]["message"]["text"].as_i64()),
        (Some(1), Some(1), Some(2)),
        "{stats}"
    );
    assert_eq!(stats["daily"]["message"].as_array().unwrap().len(), 7);
    let metrics = s.http.get(format!("{}/metrics", s.url)).send().await.unwrap().text().await.unwrap();
    assert!(metrics.contains("openbot_conversations_total 1") && metrics.contains(&format!("openbot_bot_events_total{{bot=\"{id}\",kind=\"goal\"}} 1")), "{metrics}");
}

#[tokio::test(flavor = "multi_thread")]
async fn saved_tests_and_learning_from_mistakes() {
    let s = Server::start(|_| {}).await;
    let route = json!({ "id": "t", "type": "route", "data": { "intents": [
        { "id": "price", "label": "Price", "phrases": ["how much is a ticket", "ticket price"] }, { "id": "open", "label": "Hours", "phrases": ["when are you open", "opening hours"] }] } });
    let post = json!({ "id": "api", "type": "api", "data": { "method": "POST", "url": "http://127.0.0.1:1/", "save": [{ "var": "x", "value": "=response.ok" }] } });
    let id = s
        .bot(
            "Learner",
            json!([route, post, say("p", "95 rupees {{x}}"), say("o", "9:30 to 6"), say("no", "Pardon?")]),
            &["start > t", "t.price > api", "api > p", "t.open > o", "t.else > no", "p > t", "o > t", "no > t"],
        )
        .await;
    let mut ws = connect(&s, "/api/ws").await;
    next(&mut ws, "hello").await;
    let change = |path: Value, value: Value| json!({ "t": "ops", "bot": id, "token": "x", "ops": [{ "path": path, "value": value }] }).to_string();
    let test = json!({ "name": "Price and hours", "steps": [
        { "say": "ticket price please", "expect": [{ "kind": "says", "value": "95 RUPEES yes" }, { "kind": "step", "value": "p" }] },
        { "say": "opening hours", "expect": [{ "kind": "says", "value": "9:30" }, { "kind": "not", "value": "Pardon" }] }], "replies": { "api": { "ok": "yes" } } });
    ws.send(Message::text(json!({ "t": "open", "bot": id }).to_string())).await.unwrap();
    next(&mut ws, "doc").await;
    ws.send(Message::text(change(json!(["tests", "one"]), test))).await.unwrap();
    next(&mut ws, "ops").await;
    let report = s.post(&format!("/api/bots/{id}/tests/run"), json!({})).await;
    assert_eq!(report["ok"], true, "{report:#}");
    assert_eq!(report["missed"], json!(["no"]));
    // A visitor asks something it doesn't know, twice; the author teaches it.
    let talk = begin(&s, &id).await;
    for _ in 0..2 {
        assert_eq!(tell(&s, &talk, json!({ "text": "Entry fee?" })).await, "Pardon?");
    }
    let list = s.get(&format!("/api/bots/{id}/misses")).await;
    assert_eq!((list[0]["text"].as_str(), list[0]["count"].as_i64(), list[0]["node"].as_str()), (Some("Entry fee?"), Some(2), Some("t")));
    s.post(&format!("/api/bots/{id}/misses"), json!({ "ids": [list[0]["n"]], "action": "teach", "node": "t", "topic": "price" })).await;
    let ops = next(&mut ws, "ops").await;
    assert_eq!(ops["ops"][0]["value"], json!(["how much is a ticket", "ticket price", "Entry fee?"]));
    assert_eq!(s.get(&format!("/api/bots/{id}/misses")).await[0]["state"], "taught");
    let tried = s.post(&format!("/api/bots/{id}/understanding"), json!({ "node": "t", "text": "the entry fee" })).await;
    assert_eq!(tried["topics"][0]["label"], "Price");
    assert_eq!(s.get(&format!("/api/bots/{id}/understanding")).await[0]["phrases"], 5);
    // Every state is kept; going back brings the old phrases with it.
    let history = s.get(&format!("/api/bots/{id}/history")).await;
    assert!(history.as_array().unwrap().iter().any(|h| h["note"].as_str().unwrap().starts_with("Published as version 1")), "{history}");
    let first = history.as_array().unwrap().last().unwrap()["n"].clone();
    s.post(&format!("/api/bots/{id}/history/{first}"), json!({ "restore": true })).await;
    assert_eq!(s.get(&format!("/api/bots/{id}")).await["doc"]["nodes"]["t"]["data"]["intents"][0]["phrases"].as_array().unwrap().len(), 2);
    // Comments reach everyone who has the bot open.
    s.post(&format!("/api/bots/{id}/comments"), json!({ "node": "t", "text": "More phrases?" })).await;
    next(&mut ws, "comments").await;
    assert_eq!(s.get(&format!("/api/bots/{id}/comments")).await[0]["text"], "More phrases?");
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_at_a_step() {
    let s = Server::start(|_| {}).await;
    let set = json!({ "id": "set", "type": "set", "data": { "items": [{ "var": "n", "value": "=1" }] } });
    let id = s.bot("Steps", json!([set, say("a", "n is {{n}}")]), &["start > set", "set > a"]).await;
    let talk = s.post(&format!("/api/v1/bots/{id}/sessions"), json!({ "draft": true, "quiet": true })).await["session"].as_str().unwrap().to_string();
    let mut ws = connect(&s, &format!("/api/v1/sessions/{talk}/ws")).await;
    next(&mut ws, "hello").await;
    for m in [json!({ "t": "debug", "stops": ["a"] }), json!({ "t": "start" })] {
        ws.send(Message::text(m.to_string())).await.unwrap();
    }
    let held = next(&mut ws, "vars").await;
    assert_eq!((held["held"].as_str(), held["vars"]["vars"]["n"].as_i64()), (Some("a"), Some(1)));
    ws.send(Message::text(json!({ "t": "go", "sets": { "n": 7 } }).to_string())).await.unwrap();
    assert_eq!(next(&mut ws, "message").await["text"], "n is 7");
}

#[tokio::test(flavor = "multi_thread")]
async fn files_ratings_and_the_people_behind_them() {
    let s = Server::start(|_| {}).await;
    let ask = json!({ "id": "f", "type": "question", "data": { "text": { "en": "Send a photo" }, "expect": "file", "var": "photo" } });
    let set = json!({ "id": "s", "type": "set", "data": { "items": [{ "var": "contact.visits", "value": "=default(contact.visits, 0) + 1" }] } });
    let id = s.bot("People", json!([set, ask, say("a", "Visit {{contact.visits}}, {{photo.name}}")]), &["start > s", "s > f", "f > a"]).await;
    let new = s.post(&format!("/api/v1/bots/{id}/sessions"), json!({ "channel": "page" })).await;
    let (talk, token) = (new["session"].as_str().unwrap(), new["visitor"].as_str().unwrap());
    assert_eq!(token.len(), 64);
    let png = b"\x89PNG\r\n\x1a\nrest";
    let send = |name: &str, body: Vec<u8>| s.http.post(format!("{}/api/v1/sessions/{talk}/files?name={name}", s.url)).body(body).send();
    let r: Value = send("me.png", png.to_vec()).await.unwrap().json().await.unwrap();
    assert_eq!(r["reply"], "Visit 1, me.png", "{r}");
    // The file can be fetched by its address, but never runs as a page.
    let history = s.get(&format!("/api/v1/sessions/{talk}")).await;
    let image = history["messages"].as_array().unwrap().iter().find_map(|m| m["image"].as_str()).unwrap().to_string();
    let r = s.http.get(format!("{}{image}", s.url)).send().await.unwrap();
    assert_eq!((r.headers()["content-type"].to_str().unwrap(), r.headers()["content-security-policy"].to_str().unwrap()), ("image/png", "default-src 'none'; sandbox"));
    assert_eq!(&r.bytes().await.unwrap()[..], png);
    // The same browser comes back; another one can't pretend to be it.
    let again: Value =
        s.http.post(format!("{}/api/v1/bots/{id}/sessions", s.url)).json(&json!({ "channel": "page", "visitor": token })).send().await.unwrap().json().await.unwrap();
    let talk2 = again["session"].as_str().unwrap().to_string();
    let r: Value = s.http.post(format!("{}/api/v1/sessions/{talk2}/files?name=b.png", s.url)).body(png.to_vec()).send().await.unwrap().json().await.unwrap();
    assert_eq!(r["reply"], "Visit 2, b.png");
    let people = s.get(&format!("/api/bots/{id}/people")).await;
    assert_eq!((people["total"].as_i64(), people["people"][0]["data"]["visits"].as_i64(), people["people"][0]["conversations"].as_i64()), (Some(1), Some(2), Some(2)));
    // A rating keeps the question and the answer for the author.
    let last = r["events"].as_array().unwrap().iter().rev().find(|e| e["t"] == "message").unwrap()["id"].clone();
    s.post(&format!("/api/v1/sessions/{talk2}/rating"), json!({ "id": last, "up": false })).await;
    let miss = &s.get(&format!("/api/bots/{id}/misses")).await[0];
    assert_eq!((miss["kind"].as_str(), miss["answer"].as_str()), (Some("unhelpful"), Some("Visit 2, b.png")));
    // Everything about a person can be taken away or removed.
    let person = people["people"][0]["id"].as_str().unwrap();
    let data = s.get(&format!("/api/bots/{id}/people/{person}/data")).await;
    assert_eq!(data["conversations"].as_array().unwrap().len(), 2);
    s.ok("DELETE", &format!("/api/bots/{id}/people/{person}"), None).await;
    assert_eq!(s.send("GET", &format!("/api/v1/sessions/{talk}"), None).await.0, 404);
    assert_eq!(s.http.get(format!("{}{image}", s.url)).send().await.unwrap().status(), 404);
    assert_eq!(s.get(&format!("/api/bots/{id}/misses")).await, json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_for_other_programs() {
    let s = Server::start(|_| {}).await;
    let wait = json!({ "id": "q", "type": "question", "data": { "text": { "en": "Pay at the desk" } } });
    let id = s.bot("Shop", json!([wait, { "id": "s", "flow": "paid", "type": "start", "data": { "on": "event", "event": "paid" } }, { "id": "m", "flow": "paid", "type": "message", "data": { "texts": [{ "en": "Thanks for {{event.amount}}" }] } }]), &["start > q", "s > m"]).await;
    let make = |body: Value| s.post("/api/keys", body);
    let key = make(json!({ "name": "Till", "role": "operator" })).await["key"].as_str().unwrap().to_string();
    let read = make(json!({ "name": "Screen", "role": "editor", "readonly": true })).await["key"].as_str().unwrap().to_string();
    let one = make(json!({ "name": "One bot", "role": "editor", "bots": [id] })).await["key"].as_str().unwrap().to_string();
    let ask = |key: &str, method: &str, path: &str, body: Value| {
        let r = s.http.request(method.parse().unwrap(), format!("{}{path}", s.url)).bearer_auth(key).json(&body);
        async move {
            let r = r.send().await.unwrap();
            (r.status().as_u16(), r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    let talk = begin(&s, &id).await;
    let path = format!("/api/v1/sessions/{talk}/events");
    let (status, r) = ask(&key, "POST", &path, json!({ "event": "paid", "data": { "amount": 95 } })).await;
    assert_eq!((status, r["reply"].as_str()), (200, Some("Thanks for 95\nPay at the desk")), "{r}");
    assert_eq!(s.http.post(format!("{}{path}", s.url)).json(&json!({ "event": "paid" })).send().await.unwrap().status(), 401);
    assert_eq!(ask(&key, "GET", &format!("/api/bots/{id}"), json!({})).await.0, 403, "operators can't edit");
    assert_eq!(ask(&read, "GET", &format!("/api/bots/{id}"), json!({})).await.0, 200);
    assert_eq!(ask(&read, "DELETE", &format!("/api/bots/{id}"), json!({})).await.0, 403);
    assert_eq!(ask(&one, "GET", "/api/bots", json!({})).await.0, 403);
    assert_eq!(ask(&one, "GET", &format!("/api/bots/{id}/stats"), json!({})).await.0, 200);
    assert_eq!(ask("obk_wrong", "GET", "/api/bots", json!({})).await.0, 401);
    let list = s.get("/api/keys").await;
    assert_eq!(list.as_array().unwrap().len(), 3);
    assert!(!list.to_string().contains(&key));
    let till = list.as_array().unwrap().iter().find(|k| k["name"] == "Till").unwrap()["id"].as_str().unwrap();
    s.ok("DELETE", &format!("/api/keys/{till}"), None).await;
    assert_eq!(ask(&key, "POST", &path, json!({ "event": "paid" })).await.0, 401);
}

#[tokio::test(flavor = "multi_thread")]
async fn one_message_is_misunderstood_once() {
    let s = Server::start(|_| {}).await;
    let route = json!({ "id": "t", "type": "route", "data": { "intents": [{ "id": "price", "label": "Price", "phrases": ["ticket price"] }] } });
    let ai = json!({ "id": "ai", "type": "ai", "data": { "fallback": { "en": "No idea." } } });
    let id = s.bot("Puzzled", json!([route, ai, say("p", "95 rupees")]), &["start > t", "t.price > p", "t.else > ai", "ai > t", "p > t"]).await;
    let talk = begin(&s, &id).await;
    // No topic fits, and there is no model to ask either: two steps, but one question.
    assert_eq!(tell(&s, &talk, json!({ "text": "Can I bring my dog?" })).await, "No idea.");
    tell(&s, &talk, json!({ "text": "?!" })).await;
    let list = s.get(&format!("/api/bots/{id}/misses")).await;
    assert_eq!((list.as_array().unwrap().len(), list[0]["count"].as_i64(), list[0]["node"].as_str()), (1, Some(1), Some("t")), "{list}");
}

#[tokio::test(flavor = "multi_thread")]
async fn those_who_wait_come_first_in_the_inbox() {
    let s = Server::start(|_| {}).await;
    let ask = json!({ "id": "q", "type": "question", "data": { "text": { "en": "How can I help?" }, "expect": "text", "var": "x" } });
    let id = s.bot("Desk", json!([ask, { "id": "h", "type": "handoff", "data": {} }]), &["start > q", "q > h"]).await;
    let mut talks = Vec::new();
    for at in 1..=4 {
        let talk = begin(&s, &id).await;
        if at == 1 {
            tell(&s, &talk, json!({ "text": "My umbrella is lost" })).await;
        }
        s.run.app.db().get().execute("UPDATE sessions SET seen = ?1 WHERE id = ?2", (at * 100, &talk)).unwrap();
        talks.push(talk);
    }
    let list = |query: &str| {
        let (path, talks, s) = (format!("/api/conversations?{query}"), talks.clone(), &s);
        async move {
            let rows = s.get(&path).await;
            rows.as_array().unwrap().iter().map(|r| talks.iter().position(|t| r["id"] == **t).unwrap() + 1).collect::<Vec<_>>()
        }
    };
    assert_eq!(list("").await, [1, 4, 3, 2]);
    assert_eq!(list("count=2").await, [1, 4]);
    assert_eq!(list("before=300").await, [2, 1], "reading on goes by time alone");
    assert_eq!(list("mode=waiting").await, [1]);
    assert_eq!(list("mode=bot").await, [4, 3, 2]);
    assert_eq!(list("mode=nonsense").await, [0; 0]);
    assert_eq!(list("q=umbrella").await, [1]);
    assert_eq!(list("q=how%20can&bot=desk").await, [1, 4, 3, 2]);
    assert_eq!(list("bot=another").await, [0; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_answers_has_the_conversation() {
    let s = Server::start(|_| {}).await;
    let id = s.bot("Desk", json!([{ "id": "h", "type": "handoff", "data": { "text": { "en": "One moment" } } }, say("a", "Bye")]), &["start > h", "h > a"]).await;
    let talk = begin(&s, &id).await;
    assert_eq!(s.get("/api/conversations?mode=waiting").await[0]["id"], talk);
    s.post(&format!("/api/conversations/{talk}"), json!({ "do": "reply", "text": "How can I help?" })).await;
    assert_eq!(s.get("/api/conversations?mode=waiting").await, json!([]));
    let mine = s.get("/api/conversations?mode=human").await;
    assert_ne!(mine[0]["staff"], "");
    let last = |v: &Value| v["messages"].as_array().unwrap().last().unwrap().clone();
    let seen = last(&s.get(&format!("/api/conversations/{talk}")).await);
    assert_eq!((seen["text"].as_str(), &seen["who"]), (Some("How can I help?"), &mine[0]["staff"]));
    assert!(last(&s.get(&format!("/api/v1/sessions/{talk}")).await).get("who").is_none(), "visitors aren't told who");
    s.post(&format!("/api/conversations/{talk}"), json!({ "do": "return" })).await;
    assert_eq!(s.get(&format!("/api/conversations/{talk}")).await["row"]["staff"], "");
}

#[tokio::test(flavor = "multi_thread")]
async fn templates_pass_their_own_tests() {
    let s = Server::start(|_| {}).await;
    for t in ["guide", "booking", "quiz", "desk", "faq", "feedback"] {
        let id = s.post("/api/bots", json!({ "name": t, "template": t })).await["id"].as_str().unwrap().to_string();
        let report = s.post(&format!("/api/bots/{id}/tests/run"), json!({})).await;
        assert_eq!(report["ok"], true, "{t}: {report:#}");
        s.post(&format!("/api/bots/{id}/publish"), json!({})).await;
        assert!(s.get(&format!("/api/v1/bots/{id}/button")).await.is_object());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn other_systems_are_told() {
    let s = Server::start(|_| {}).await;
    let (url, log) = fake(|_, _| json!({})).await;
    let made = s.post("/api/hooks", json!({ "name": "CRM", "url": format!("{url}/hook"), "events": ["goal", "ended"], "enabled": true })).await;
    let secret = made["secret"].as_str().unwrap().to_string();
    assert_eq!(secret.len(), 32);
    let id = s.bot("Goals", json!([{ "id": "g", "type": "track", "data": { "name": "visit", "values": [{ "var": "n", "value": "=2" }] } }]), &["start > g"]).await;
    begin(&s, &id).await;
    let sent = wait_for("two hooks", || Some(log.lock().unwrap().clone()).filter(|l| l.len() == 2)).await;
    let goal = sent.iter().find(|m| m.1["event"] == "goal").unwrap();
    assert_eq!((goal.1["bot"].as_str(), goal.1["data"]["goal"].as_str(), goal.1["data"]["data"]["n"].as_i64()), (Some(id.as_str()), Some("visit"), Some(2)));
    let hook = made["id"].as_str().unwrap();
    let list = wait_for("the result", || {
        Some(s.run.app.db().get().query_row("SELECT count(*) FROM deliveries WHERE state = 'sent'", [], |r| r.get::<_, i64>(0)).unwrap()).filter(|n| *n == 2)
    })
    .await;
    assert_eq!(list, 2);
    assert_eq!(s.get(&format!("/api/hooks/{hook}")).await[0]["reply"], "Answered 200 OK");
    // Every message, with what the bot said to it.
    let (url, log) = fake(|_, _| json!({})).await;
    s.post("/api/hooks", json!({ "name": "Log", "url": url, "events": ["message"], "enabled": true })).await;
    let ask = json!({ "id": "q", "type": "question", "data": { "text": { "en": "Your name?" }, "var": "who" } });
    let id = s.bot("Greeter", json!([ask, say("a", "Hello {{who}}")]), &["start > q", "q > a"]).await;
    let talk = begin(&s, &id).await;
    tell(&s, &talk, json!({ "text": "Asha" })).await;
    let sent = wait_for("both messages", || Some(log.lock().unwrap().clone()).filter(|l| l.len() == 2)).await;
    let words: Vec<_> = sent.iter().map(|m| (m.1["data"]["text"].as_str().unwrap(), m.1["data"]["reply"][0].as_str().unwrap())).collect();
    assert!(words.contains(&("", "Your name?")) && words.contains(&("Asha", "Hello Asha")), "{words:?}");
    assert!(!s.get("/api/settings").await.to_string().contains(&secret));
}

#[tokio::test(flavor = "multi_thread")]
async fn silence_and_reminders() {
    let s = Server::start(|_| {}).await;
    let flow = |id: &str, flow: &str, kind: &str, data: Value| json!({ "id": id, "flow": flow, "type": kind, "data": data });
    let id = s
        .bot(
            "Patient",
            json!([
                flow("l", "main", "later", json!({ "flow": "remind", "after": 0.02, "unit": "minutes" })),
                flow("q", "main", "question", json!({ "text": { "en": "Your name?" } })),
                flow("i", "nudge", "start", json!({ "on": "idle", "after": 5 })),
                flow("im", "nudge", "message", json!({ "texts": [{ "en": "Still there?" }] })),
                flow("r", "remind", "start", json!({})),
                flow("rm", "remind", "message", json!({ "texts": [{ "en": "Time to go" }] })),
            ]),
            &["start > l", "l > q", "i > im", "r > rm"],
        )
        .await;
    let talk = begin(&s, &id).await;
    let said = || {
        let db = s.run.app.db();
        let db = db.get();
        let mut q = db.prepare("SELECT text FROM messages WHERE session = ?1 ORDER BY n").unwrap();
        let rows = q.query_map([&talk], |r| r.get::<_, String>(0)).unwrap();
        rows.collect::<Result<Vec<_>, _>>().unwrap()
    };
    let all = wait_for("both messages", || Some(said()).filter(|m| m.len() >= 5)).await;
    assert_eq!(all, ["Your name?", "Time to go", "Your name?", "Still there?", "Your name?"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn backups_bring_everything_back() {
    let s = Server::start(|_| {}).await;
    let id = s.bot("Keep me", json!([say("a", "Hi")]), &["start > a"]).await;
    let name = s.post("/api/backups", json!({})).await["name"].as_str().unwrap().to_string();
    let file = s.http.get(format!("{}/api/backups/{name}", s.url)).header("authorization", s.key()).send().await.unwrap().bytes().await.unwrap();
    s.ok("DELETE", &format!("/api/bots/{id}"), None).await;
    assert_eq!(s.get("/api/bots").await, json!([]));
    s.post(&format!("/api/backups/{name}"), json!({})).await;
    assert_eq!(s.get("/api/bots").await[0]["id"], id);
    assert_eq!(s.post(&format!("/api/v1/bots/{id}/sessions"), json!({})).await["reply"], "Hi");
    // From a file as well, and never from something else.
    s.ok("DELETE", &format!("/api/bots/{id}"), None).await;
    let put = |body: Vec<u8>| s.http.put(format!("{}/api/backups", s.url)).header("authorization", s.key()).body(body).send();
    assert_eq!(put(b"PK not a backup".to_vec()).await.unwrap().status(), 400);
    assert_eq!(s.get("/api/bots").await, json!([]));
    assert!(put(file.to_vec()).await.unwrap().status().is_success());
    assert_eq!(s.get("/api/bots").await[0]["id"], id);
    let list = s.get("/api/backups").await;
    assert_eq!(list["files"].as_array().unwrap().iter().filter(|f| f["name"].as_str().unwrap().contains("before-restoring")).count(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn other_languages_through_translation() {
    let s = Server::start(|_| {}).await;
    // Marks what it was asked to translate, so the test can see every step.
    let (url, log) = fake(|_, body| {
        let to = body["target"].as_str().unwrap_or("");
        let one = |t: &Value| match (to, t.as_str().unwrap_or("")) {
            ("en", "ಟಿಕೆಟ್ ಬೆಲೆ ಎಷ್ಟು") => "how much is a ticket".to_string(),
            (_, t) => format!("[{to}] {t}"),
        };
        json!({ "translatedText": body["q"].as_array().map(|a| a.iter().map(one).collect::<Vec<_>>()) })
    })
    .await;
    s.post("/api/connections", json!({ "api": "libretranslate", "name": "", "enabled": true, "values": { "url": url } })).await;
    let route = json!({ "id": "t", "type": "route", "data": { "text": { "en": "Ask me" }, "suggest": [{ "en": "Ticket price" }], "intents": [{ "id": "price", "label": "Price", "phrases": ["how much is a ticket"] }] } });
    let id = s.bot("Polyglot", json!([route, say("p", "95 rupees"), say("no", "Pardon?")]), &["start > t", "t.price > p", "t.else > no", "p > t", "no > t"]).await;
    let mut bundle: Value =
        serde_json::from_slice(&s.http.get(format!("{}/api/bots/{id}/export", s.url)).header("authorization", s.key()).send().await.unwrap().bytes().await.unwrap())
            .unwrap();
    bundle["bot"]["translate"] = json!(["*"]);
    bundle["bot"]["id"] = "polyglot2".into();
    let id = s.post("/api/bots/import", bundle).await["id"].as_str().unwrap().to_string();
    s.post(&format!("/api/bots/{id}/publish"), json!({})).await;
    let config = s.get(&format!("/api/v1/bots/{id}")).await;
    let kn = config["languages"].as_array().unwrap().iter().find(|l| l["code"] == "kn").unwrap();
    assert_eq!((kn["translated"].as_bool(), kn["native"].as_str()), (Some(true), Some("ಕನ್ನಡ")));
    let talk = begin(&s, &id).await;
    let r = s.post(&format!("/api/v1/sessions/{talk}/messages"), json!({ "text": "ಟಿಕೆಟ್ ಬೆಲೆ ಎಷ್ಟು" })).await;
    assert_eq!(r["reply"], "[kn] 95 rupees\n[kn] Ask me", "{r:#}");
    let wait = r["events"].as_array().unwrap().iter().rev().find(|e| e["t"] == "wait").unwrap();
    assert_eq!(wait["suggest"], json!(["[kn] Ticket price"]));
    // Staff can read what was meant, and correct a translation for good.
    let seen = s.get(&format!("/api/conversations/{talk}")).await;
    assert!(seen["messages"].as_array().unwrap().iter().any(|m| m["role"] == "user" && m["meant"] == "how much is a ticket"), "{seen:#}");
    assert!(!s.get(&format!("/api/v1/sessions/{talk}")).await.to_string().contains("meant"));
    let memory = s.get("/api/memory?q=95").await;
    let fix = json!({ "from": "en", "to": "kn", "id": memory[0]["id"], "result": "95 ರೂಪಾಯಿ" });
    s.ok("PUT", "/api/memory", Some(fix)).await;
    let before = log.lock().unwrap().len();
    let r = tell(&s, &talk, json!({ "text": "ಟಿಕೆಟ್ ಬೆಲೆ ಎಷ್ಟು" })).await;
    assert_eq!(r, "95 ರೂಪಾಯಿ\n[kn] Ask me");
    assert_eq!(log.lock().unwrap().len(), before, "nothing is translated twice");
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_services_that_keep_a_line_open() {
    // A stand-in for Discord: a gateway that wants to be greeted and hear a heartbeat, and its web API.
    let log: Log = Arc::default();
    let (tx, rx) = tokio::sync::watch::channel(Value::Null);
    let gateway = {
        let (log, rx) = (log.clone(), rx.clone());
        move |ws: axum::extract::ws::WebSocketUpgrade| async move {
            ws.on_upgrade(move |mut ws| async move {
                use axum::extract::ws::Message as M;
                let mut rx = rx;
                ws.send(M::Text(json!({ "op": 10, "d": { "heartbeat_interval": 600 } }).to_string().into())).await.unwrap();
                loop {
                    tokio::select! {
                        m = ws.recv() => {
                            let Some(Ok(M::Text(t))) = m else { return };
                            let v: Value = serde_json::from_str(&t).unwrap();
                            if v["op"] == 2 {
                                ws.send(M::Text(json!({ "op": 0, "t": "READY", "s": 1, "d": { "user": { "id": "99" } } }).to_string().into())).await.unwrap();
                            }
                            log.lock().unwrap().push((format!("op {}", v["op"]), v));
                        }
                        _ = rx.changed() => {
                            let event = rx.borrow().clone();
                            ws.send(M::Text(event.to_string().into())).await.unwrap();
                        }
                    }
                }
            })
        }
    };
    let rest = |State(log): State<Log>, uri: axum::http::Uri, body: axum::body::Bytes| async move {
        log.lock().unwrap().push((uri.path().to_string(), serde_json::from_slice(&body).unwrap_or(Value::Null)));
        Json(json!({ "username": "guide" }))
    };
    let app = Router::new().route("/gateway", get(gateway)).fallback(any(rest)).with_state(log.clone());
    let url = listen(app).await;
    let s = Server::start(|_| {}).await;
    let ask = json!({ "id": "q", "type": "question", "data": { "text": { "en": "**Which** hall?" }, "expect": "choice", "var": "hall", "choices": [{ "id": "eng", "label": { "en": "Engines" } }, { "id": "dome", "label": { "en": "Dome" } }] } });
    let bot = s.bot("Halls", json!([ask, say("a", "Off to {{hall}}")]), &["start > q", "q.eng > a", "q.dome > a"]).await;
    let values = json!({ "token": "T", "url": url, "gateway": format!("{}/gateway", url.replace("http", "ws")) });
    s.post("/api/connections", json!({ "api": "discord", "name": "Server", "bot": bot, "enabled": true, "values": values })).await;
    let greeted = wait_for("the greeting", || log.lock().unwrap().iter().find(|l| l.0 == "op 2").cloned()).await;
    assert_eq!((greeted.1["d"]["token"].as_str(), greeted.1["d"]["intents"].as_i64()), (Some("T"), Some(4609)));
    let beat = wait_for("a heartbeat", || log.lock().unwrap().iter().find(|l| l.0 == "op 1").cloned()).await;
    assert_eq!(beat.1["d"], 1, "it says what it heard last");
    tx.send(json!({ "op": 0, "t": "MESSAGE_CREATE", "s": 2, "d": { "id": "m1", "channel_id": "c7", "author": { "id": "5", "username": "asha" }, "content": "hello" } }))
        .unwrap();
    let sent = wait_for("the question", || log.lock().unwrap().iter().find(|l| l.0 == "/channels/c7/messages").cloned()).await;
    assert_eq!(sent.1["content"], "**Which** hall?");
    assert_eq!(sent.1["components"][0]["components"][1]["custom_id"], "dome");
    tx.send(json!({ "op": 0, "t": "INTERACTION_CREATE", "s": 3, "d": { "id": "i1", "token": "tok", "type": 3, "channel_id": "c7", "user": { "username": "asha" }, "data": { "custom_id": "dome" } } })).unwrap();
    let last = wait_for("the answer", || log.lock().unwrap().iter().find(|l| l.1["content"] == "Off to Dome").cloned()).await;
    assert_eq!(last.0, "/channels/c7/messages");
    assert!(log.lock().unwrap().iter().any(|l| l.0 == "/interactions/i1/tok/callback" && l.1["type"] == 6));
}

#[tokio::test(flavor = "multi_thread")]
async fn services_that_ask_and_services_that_wait() {
    let s = Server::start(|_| {}).await;
    let bot = s
        .bot(
            "Echo",
            json!([say("h", "Hello"), { "id": "q", "type": "question", "data": { "text": { "en": "And **you**?" }, "var": "x" } }, say("a", "You said {{x}}")]),
            &["start > h", "h > q", "q > a"],
        )
        .await;
    let ask = json!({ "id": "t", "type": "route", "data": { "intents": [{ "id": "ok", "label": "Ok", "phrases": ["ok"] }] } });
    let open = s.bot("Open", json!([say("h", "Hello"), ask, say("a", "You said {{last}}")]), &["start > h", "h > t", "t.ok > a", "t.else > a"]).await;
    // Rocket.Chat takes the reply from the answer to its own request.
    let conn = s.post("/api/connections", json!({ "api": "rocketchat", "name": "RC", "bot": bot, "enabled": true, "values": { "token": "sesame" } })).await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let hook = |body: Value| s.http.post(format!("{}/hooks/{conn}", s.url)).json(&body).send();
    let msg = |id: &str, token: &str, text: &str| json!({ "token": token, "channel_id": "R", "user_id": "U", "user_name": "asha", "message_id": id, "text": text });
    assert_eq!(hook(msg("1", "wrong", "hi")).await.unwrap().status(), 401);
    let r: Value = hook(msg("1", "sesame", "hi")).await.unwrap().json().await.unwrap();
    assert_eq!(r["text"], "Hello\n\nAnd **you**?", "a greeting isn't taken for the answer");
    let r: Value = hook(msg("1", "sesame", "hi")).await.unwrap().json().await.unwrap();
    assert_eq!(r, json!({}), "a repeated message isn't answered twice");
    let r: Value = hook(msg("2", "sesame", "fine")).await.unwrap().json().await.unwrap();
    assert_eq!(r["text"], "You said fine");
    // It has no buttons, so choices are numbered, and a number is an answer whatever the choices say.
    let halls = json!([{ "id": "a", "label": { "en": "Hall 2" } }, { "id": "b", "label": { "en": "Hall 7" } }]);
    let halls = json!({ "id": "q", "type": "question", "data": { "text": { "en": "Which hall?" }, "expect": "choice", "choices": halls, "var": "x" } });
    let menu = s.bot("Menu", json!([halls, say("a", "{{x}} it is")]), &["start > q", "q.a > a", "q.b > a"]).await;
    let conn = s.post("/api/connections", json!({ "api": "rocketchat", "name": "RC 2", "bot": menu, "enabled": true, "values": { "token": "sesame" } })).await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let hook = |body: Value| s.http.post(format!("{}/hooks/{conn}", s.url)).json(&body).send();
    let r: Value = hook(msg("8", "sesame", "hi")).await.unwrap().json().await.unwrap();
    assert_eq!(r["text"], "Which hall?\n1. Hall 2\n2. Hall 7");
    let r: Value = hook(msg("9", "sesame", "2")).await.unwrap().json().await.unwrap();
    assert_eq!(r["text"], "Hall 7 it is");

    // A bot that says hello by itself doesn't do it twice.
    let conn = s.post("/api/connections", json!({ "api": "rocketchat", "name": "RC 3", "bot": open, "enabled": true, "values": { "token": "sesame" } })).await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let hook = |body: Value| s.http.post(format!("{}/hooks/{conn}", s.url)).json(&body).send();
    for (id, text, want) in [("20", "hi", "Hello"), ("21", "thanks", "You're welcome!"), ("22", "news", "You said news")] {
        let r: Value = hook(msg(id, "sesame", text)).await.unwrap().json().await.unwrap();
        assert_eq!(r["text"], want);
    }

    // LINE: signed in its own way, and several messages go out in one free reply.
    let (url, log) = fake(|_, _| json!({ "displayName": "Guide" })).await;
    let conn = s
        .post("/api/connections", json!({ "api": "line", "name": "LINE", "bot": open, "enabled": true, "values": { "token": "T", "channelSecret": "S", "url": url } }))
        .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let body = json!({ "events": [{ "type": "message", "webhookEventId": "e1", "replyToken": "r1", "source": { "type": "user", "userId": "U1" }, "message": { "id": "1", "type": "text", "text": "ok" } }] }).to_string();
    use base64::prelude::{Engine as _, BASE64_STANDARD};
    let sign = BASE64_STANDARD.encode(openbot_server::api::hmac256(b"S", body.as_bytes()));
    let send = |sign: String| {
        s.http.post(format!("{}/hooks/{conn}", s.url)).header("content-type", "application/json").header("x-line-signature", sign).body(body.clone()).send()
    };
    assert_eq!(send("AAAA".into()).await.unwrap().status(), 401);
    assert!(send(sign).await.unwrap().status().is_success());
    let reply = wait_for("the reply", || log.lock().unwrap().iter().find(|l| l.0 == "/v2/bot/message/reply").cloned()).await;
    assert_eq!(reply.1, json!({ "replyToken": "r1", "messages": [{ "type": "text", "text": "Hello" }, { "type": "text", "text": "You said ok" }] }));

    // Matrix: asks for news, accepts an invitation, and skips what was said before it came.
    let (url, log) = fake(|path, _| {
        if path.ends_with("/sync") {
            json!({ "next_batch": "s1", "rooms": { "invite": { "!r:x": {} }, "join": { "!r:x": { "timeline": { "events": [{ "type": "m.room.message", "event_id": "$1", "sender": "@asha:x", "content": { "msgtype": "m.text", "body": "news" } }] } } } } })
        } else {
            json!({ "user_id": "@bot:x" })
        }
    })
    .await;
    s.post("/api/connections", json!({ "api": "matrix", "name": "Element", "bot": open, "enabled": true, "values": { "token": "T", "user": "@bot:x", "url": url } }))
        .await;
    let said = wait_for("its words", || {
        Some(log.lock().unwrap().iter().filter(|l| l.0.contains("/send/m.room.message/")).cloned().collect::<Vec<_>>()).filter(|l| l.len() >= 2)
    })
    .await;
    assert_eq!((said[0].1["body"].as_str(), said[1].1["body"].as_str()), (Some("Hello"), Some("You said news")));
    let log = log.lock().unwrap();
    assert!(log.iter().any(|l| l.0 == "/_matrix/client/v3/rooms/%21r%3Ax/join"));
    assert!(
        log.iter().position(|l| l.0.contains("/send/")).unwrap() > log.iter().enumerate().filter(|(_, l)| l.0.ends_with("/sync")).nth(1).unwrap().0,
        "the first look only finds out where to begin"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn files_from_version_one_still_open() {
    let dir = std::env::temp_dir().join(format!("openbot-old-{}", openbot_server::auth::random_id()));
    std::fs::create_dir_all(dir.join("projects")).unwrap();
    let path = dir.join("projects/openbot.db");
    {
        // The tables as version 0.1 made them, with a bot and a conversation in them.
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE kv (k TEXT PRIMARY KEY, v TEXT NOT NULL);
             CREATE TABLE users (id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE, role TEXT NOT NULL, hash TEXT NOT NULL DEFAULT '', invite TEXT NOT NULL DEFAULT '', invite_until INTEGER NOT NULL DEFAULT 0, disabled INTEGER NOT NULL DEFAULT 0, created INTEGER NOT NULL, seen INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE bots (id TEXT PRIMARY KEY, name TEXT NOT NULL, rev INTEGER NOT NULL, doc TEXT NOT NULL, live INTEGER NOT NULL DEFAULT 0, live_rev INTEGER NOT NULL DEFAULT 0, updated INTEGER NOT NULL, editor TEXT NOT NULL DEFAULT '');
             CREATE TABLE docs (id TEXT PRIMARY KEY, bot TEXT NOT NULL REFERENCES bots ON DELETE CASCADE, name TEXT NOT NULL, size INTEGER NOT NULL, pages INTEGER NOT NULL, added INTEGER NOT NULL, note TEXT NOT NULL DEFAULT '');
             CREATE TABLE sessions (id TEXT PRIMARY KEY, bot TEXT NOT NULL REFERENCES bots ON DELETE CASCADE, draft INTEGER NOT NULL, channel TEXT NOT NULL, peer TEXT NOT NULL DEFAULT '', name TEXT NOT NULL DEFAULT '', mode TEXT NOT NULL, state TEXT NOT NULL, started INTEGER NOT NULL, seen INTEGER NOT NULL, preview TEXT NOT NULL DEFAULT '');
             CREATE TABLE messages (n INTEGER PRIMARY KEY, session TEXT NOT NULL REFERENCES sessions ON DELETE CASCADE, at INTEGER NOT NULL, role TEXT NOT NULL, text TEXT NOT NULL, event TEXT NOT NULL DEFAULT '');
             PRAGMA user_version = 1;",
        )
        .unwrap();
        let doc = json!({ "format": "openbot/1", "id": "old", "name": "Old guide", "languages": ["en"], "defaultLanguage": "en",
            "nodes": { "start": { "id": "start", "type": "start", "x": 0, "y": 0, "data": {} }, "m": { "id": "m", "type": "message", "data": { "texts": [{ "en": "Hello from before" }], "image": "" } } },
            "edges": { "e": { "id": "e", "from": "start", "port": "next", "to": "m" } } });
        db.execute("INSERT INTO bots VALUES ('old', 'Old guide', 4, ?1, 0, 0, 1, 'me')", [doc.to_string()]).unwrap();
        db.execute("INSERT INTO sessions VALUES ('s', 'old', 0, 'kiosk', '', '', 'ended', '{}', ?1, ?1, 'hi')", [openbot_server::db::now()]).unwrap();
    }
    let run = serve(Options { port: 0, ..Default::default() }, Folders::at(&dir)).await.unwrap();
    let s = Server { url: format!("http://127.0.0.1:{}", run.address.port()), run, dir: dir.clone(), http: client() };
    let doc = s.get("/api/bots/old").await;
    assert_eq!((doc["rev"].as_i64(), doc["doc"]["format"].as_str()), (Some(4), Some("openbot/3")));
    s.post("/api/bots/old/publish", json!({})).await;
    assert_eq!(s.post("/api/v1/bots/old/sessions", json!({})).await["reply"], "Hello from before");
    assert_eq!(s.get("/api/conversations").await.as_array().unwrap().len(), 2);
    assert!(dir.join("projects/openbot-before-version-3.db").exists(), "the old file is kept");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_comes_from_its_second_address_when_the_first_is_gone() {
    let s = Server::start(|_| {}).await;
    let url = listen(Router::new().route("/there/noise.onnx", axum::routing::get(|| async { vec![7u8; 5000] }))).await;
    let model = openbot_server::models::Model {
        id: "quiet".into(),
        kind: "denoise".into(),
        name: "Quiet".into(),
        url: format!("{url}/gone/noise.onnx"),
        also: vec![format!("{url}/there/noise.onnx")],
        ..Default::default()
    };
    let mut job = s.run.app.start_job("model-quiet", "model", "Quiet").unwrap();
    openbot_server::models::fetch(&s.run.app, &model, &mut job).await.unwrap();
    let dir = s.run.app.models_dir();
    assert_eq!(std::fs::read(dir.join("quiet/model.onnx")).unwrap().len(), 5000);
    assert!(!std::fs::read_dir(&dir).unwrap().any(|f| f.unwrap().file_name().to_string_lossy().ends_with(".part")));
    // When neither has it, the answer is about the usual place.
    let model = openbot_server::models::Model { also: vec![format!("{url}/nor/there.onnx")], ..model };
    let e = openbot_server::models::fetch(&s.run.app, &model, &mut job).await.unwrap_err();
    assert!(e.text.contains("This download isn't there"), "{}", e.text);
}

#[test]
fn every_address_is_described() {
    let doc: Value = serde_json::from_str(include_str!("../openapi.json")).unwrap();
    let pages = [
        "/",
        "/b/{bot}",
        "/k/{bot}",
        "/w/{bot}",
        "/test/{bot}",
        "/hooks/{id}",
        "/go/{id}/{token}",
        "/form/{bot}/{routine}",
        "/decide/{id}/{token}",
        "/signin/back",
        "/api/storage/repair",
    ];
    let mut have = std::collections::BTreeSet::new();
    for route in include_str!("../src/web.rs").lines().filter_map(|l| l.trim().strip_prefix(".route(\"")) {
        let (path, methods) = route.split_once('"').unwrap();
        for m in ["get", "post", "put", "delete"] {
            if !pages.contains(&path) && [" ", "."].iter().any(|before| methods.contains(&format!("{before}{m}("))) {
                have.insert(format!("{m} {path}"));
            }
        }
    }
    let described: std::collections::BTreeSet<String> =
        doc["paths"].as_object().unwrap().iter().flat_map(|(p, ms)| ms.as_object().unwrap().keys().map(move |m| format!("{m} {p}"))).collect();
    let differ: Vec<&String> = have.symmetric_difference(&described).collect();
    assert!(differ.is_empty(), "run tools/openapi.py after changing it: {differ:?}");
}
