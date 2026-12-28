//! Work without a visitor: what starts it, what it does, who decides, and what becomes of it.

mod help;

use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::any;
use axum::{Json, Router};
use help::*;
use openbot_server::{auth::random_id, runs, serve, Options};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// A flow that doubles a number and says hello.
fn double() -> Value {
    json!({
        "name": "Sums", "nodes": [
            { "id": "a", "type": "condition", "flow": "sum", "data": { "branches": [{ "id": "neg", "label": "Below zero", "expr": "n < 0" }] } },
            { "id": "b", "type": "set", "flow": "sum", "data": { "items": [{ "var": "result", "value": "={twice: n * 2, hello: \"Hello \" + (who || \"you\")}" }] } },
            { "id": "c", "type": "end", "flow": "sum", "data": {} },
            { "id": "bad", "type": "end", "flow": "sum", "data": { "failed": "{{n}} is below zero" } },
        ],
        "edges": ["sum_0 > a", "a.else > b", "b > c", "a.neg > bad"],
        "flows": { "sum": { "name": "Sum", "output": "result", "inputs": [{ "name": "n", "about": "A number", "kind": "number", "needed": true }, { "name": "who", "about": "A name" }] } },
        "routines": {
            "call": { "name": "Called", "on": true, "when": "call", "flow": "sum", "open": true, "atOnce": 5 },
            "oops": { "name": "After a failure", "on": true, "when": "failed", "flow": "note" },
        },
    })
}

fn with_note(mut bot: Value) -> Value {
    bot["flows"]["note"] = json!({ "name": "Note", "inputs": [], "output": "" });
    bot["nodes"].as_array_mut().unwrap().push(json!({ "id": "note1", "type": "table", "flow": "note", "data": { "table": "log", "op": "add", "values": [{ "var": "text", "value": "{{event.name}}: {{event.error}}" }] } }));
    bot["edges"].as_array_mut().unwrap().push(json!("note_0 > note1"));
    bot
}

fn log_table() -> Value {
    json!([{ "id": "log", "name": "Log", "columns": [{ "name": "text", "kind": "text" }], "rows": [] }])
}

async fn rows(s: &Server, bot: &str, table: &str) -> Vec<Value> {
    s.get(&format!("/api/bots/{bot}/tables/{table}/rows")).await["rows"].as_array().unwrap().clone()
}

async fn until<F: std::future::Future<Output = bool>>(what: &str, mut check: impl FnMut() -> F) {
    for _ in 0..400 {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("timed out waiting for {what}");
}

#[tokio::test(flavor = "multi_thread")]
async fn programs_run_flows() {
    let s = Server::start(|_| {}).await;
    let id = s.whole(with_note(double()), log_table()).await;
    let run = format!("/api/v1/bots/{id}/flows/sum/run");
    let r = s.post(&run, json!({ "inputs": { "n": "21", "who": "ಅಶಾ" } })).await;
    assert_eq!((&r["state"], &r["output"]), (&json!("done"), &json!({ "twice": 42, "hello": "Hello ಅಶಾ" })), "{r}");
    // Whoever has no key gets nothing, and wrong input is refused before anything runs.
    assert_eq!(s.http.post(format!("{}{run}", s.url)).json(&json!({})).send().await.unwrap().status(), 401);
    let (status, e) = s.send("POST", &run, Some(json!({ "inputs": { "who": "x" } }))).await;
    assert!(status == 400 && e["error"].as_str().unwrap().contains("\"n\" is missing"), "{e}");
    let (status, _) = s.send("POST", &format!("/api/v1/bots/{id}/flows/nothing/run"), Some(json!({}))).await;
    assert_eq!(status, 404);
    // Without waiting, it is asked for later.
    let r = s.post(&run, json!({ "inputs": { "n": 1 }, "wait": false })).await;
    assert_eq!(s.settled(&id, r["run"].as_str().unwrap()).await["output"]["twice"], 2);
    // A failure has a reason, and starts whoever waits for failures.
    let r = s.post(&run, json!({ "inputs": { "n": -3 } })).await;
    assert_eq!((&r["state"], &r["error"]), (&json!("failed"), &json!("-3 is below zero")), "{r}");
    until("the note", || async { !rows(&s, &id, "log").await.is_empty() }).await;
    assert_eq!(rows(&s, &id, "log").await[0]["text"], "Sum: -3 is below zero");
    // A whole list, with columns of other names, in the same order.
    let many = s.post(&format!("/api/v1/bots/{id}/flows/sum/many"), json!({ "csv": "number;who\n1;a\n-1;b\n3;\n", "names": { "n": "number" }, "atOnce": 3 })).await;
    assert_eq!((&many["failed"], many["rows"].as_array().unwrap().len()), (&json!(1), 3), "{many}");
    assert_eq!((&many["rows"][0]["twice"], &many["rows"][2]["hello"]), (&json!(2), &json!("Hello you")), "{many}");
    assert!(many["rows"][1].to_string().contains("below zero") && many["csv"].as_str().unwrap().lines().count() == 4, "{many}");
    // Files that are made on the way can be fetched afterwards. A plan for later would have nobody to remember it.
    let cards = json!({
        "name": "Cards", "nodes": [
            { "id": "f", "type": "file", "flow": "card", "data": { "op": "make", "name": "card", "kind": "txt", "data": "For {{who}}", "var": "result" } },
            { "id": "l", "type": "later", "flow": "plan", "data": { "flow": "card", "after": 5, "unit": "minutes" } },
        ],
        "edges": ["card_0 > f", "plan_0 > l"],
        "flows": { "card": { "name": "Card", "output": "result", "inputs": [{ "name": "who" }] }, "plan": { "name": "Plan" } },
    });
    let cards = s.whole(cards, json!([])).await;
    let many = s.post(&format!("/api/v1/bots/{cards}/flows/card/many"), json!({ "rows": [{ "who": "Asha" }, { "who": "ರವಿ" }] })).await;
    let card = s.http.get(format!("{}{}", s.url, many["rows"][1]["url"].as_str().unwrap_or_default())).send().await.unwrap().text().await.unwrap();
    assert_eq!(card, "For ರವಿ", "{many}");
    let many = s.post(&format!("/api/v1/bots/{cards}/flows/plan/many"), json!({ "rows": [{}] })).await;
    assert!(many["rows"][0]["error"].as_str().unwrap().contains("planned for later"), "{many}");
    // What is too large to keep still reaches whoever waits for it, and isn't repeated with something else.
    let large = json!({
        "name": "Large", "nodes": [{ "id": "c", "type": "set", "flow": "f", "data": { "items": [{ "var": "result", "value": "=[text, text]" }] } }],
        "edges": ["f_0 > c"], "flows": { "f": { "name": "F", "output": "result", "inputs": [{ "name": "text" }] } },
    });
    let large = s.whole(large, json!([])).await;
    let r = s.post(&format!("/api/v1/bots/{large}/flows/f/run"), json!({ "inputs": { "text": "ಅ".repeat(400_000) } })).await;
    assert_eq!(r["output"][1].as_str().map(|t| t.chars().count()), Some(400_000), "{}", r["error"]);
    let run = s.get(&format!("/api/bots/{large}/runs/{}", r["run"].as_str().unwrap())).await;
    assert!(run["output"].is_null() && run["outputSize"].as_u64() > Some(2_000_000) && run["inputSize"].as_u64() > Some(1_000_000), "{}", run["outputSize"]);
    let (status, e) = s.send("POST", &format!("/api/bots/{large}/run"), Some(json!({ "again": r["run"] }))).await;
    assert!(status == 400 && e["error"].as_str().unwrap().contains("can't be repeated"), "{e}");
    // Every step says what went in and out.
    let runs = s.runs(&id, 4).await;
    let last = s.get(&format!("/api/bots/{id}/runs/{}", runs.last().unwrap()["run"].as_str().unwrap())).await;
    let set = last["steps"].as_array().unwrap().iter().find(|p| p["node"] == "b").unwrap();
    assert_eq!(set["sets"]["result"]["twice"], 42, "{last}");
    assert_eq!(last["input"]["values"]["who"], "ಅಶಾ");
    // What is over takes up no memory.
    until("the memory to be free", || async { s.run.app.hub.count().0 == 0 }).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn services_call_an_address() {
    let s = Server::start(|_| {}).await;
    let mut bot = with_note(double());
    bot["nodes"].as_array_mut().unwrap().push(json!({ "id": "ans", "type": "answer", "flow": "sum", "data": { "status": 201, "headers": [{ "name": "X-Made-By", "value": "OpenBot" }], "body": "{ \"number\": \"{{result.twice}}\", \"who\": \"{{who}}\" }" } }));
    bot["edges"] = json!(["sum_0 > a", "a.else > b", "b > ans", "ans > c", "a.neg > bad", "note_0 > note1"]);
    let id = s.whole(bot, log_table()).await;
    let path = s.get(&format!("/api/bots/{id}/routines")).await["call"]["path"].as_str().unwrap().to_string();
    let call = |path: String, body: &'static str, kind: &'static str| s.http.post(format!("{}{path}", s.url)).header("content-type", kind).body(body).send();
    let r = call(path.clone(), "{\"n\": 5, \"who\": \"a \\\"b\\\"\"}", "application/json").await.unwrap();
    assert_eq!((r.status(), r.headers()["x-made-by"].to_str().unwrap()), (StatusCode::CREATED, "OpenBot"));
    assert_eq!(r.json::<Value>().await.unwrap(), json!({ "number": "10", "who": "a \"b\"" }));
    // A web form, or the address alone, does as well.
    assert_eq!(call(path.clone(), "n=6&who=b", "application/x-www-form-urlencoded").await.unwrap().json::<Value>().await.unwrap()["number"], "12");
    assert_eq!(s.http.get(format!("{}{path}?n=7", s.url)).send().await.unwrap().json::<Value>().await.unwrap()["number"], "14");
    assert_eq!(call(path.clone(), "{}", "application/json").await.unwrap().status(), 400);
    // Only what the flow asks for is taken from outside.
    let r = call(format!("{path}?n=1&result=9&event=x"), "{}", "application/json").await.unwrap();
    assert_eq!(r.json::<Value>().await.unwrap()["number"], "2");
    // Who asks for a run gets the end of it, not what a step answers on the way.
    let r = s.post(&format!("/api/v1/bots/{id}/flows/sum/run"), json!({ "inputs": { "n": 4 } })).await;
    assert_eq!((&r["state"], &r["output"]["twice"]), (&json!("done"), &json!(8)), "{r}");
    // Without the secret part it takes a key, and a new address ends the old one.
    let bare = path.rsplit_once('/').unwrap().0.to_string();
    assert_eq!(call(bare.clone(), "{\"n\":1}", "application/json").await.unwrap().status(), 401);
    assert_eq!(s.http.post(format!("{}{bare}", s.url)).header("authorization", s.key()).json(&json!({ "n": 1 })).send().await.unwrap().status(), 201);
    s.post(&format!("/api/bots/{id}/address"), json!({ "what": "call" })).await;
    assert_eq!(call(path, "{\"n\":1}", "application/json").await.unwrap().status(), 401);
    s.ok("DELETE", &format!("/api/bots/{id}/publish"), None).await;
    assert_eq!(s.http.post(format!("{}{bare}", s.url)).header("authorization", s.key()).json(&json!({ "n": 1 })).send().await.unwrap().status(), 404);
}

fn asking() -> Value {
    json!({
        "name": "Requests", "languages": ["en", "kn"],
        "nodes": [
            { "id": "ask", "type": "approve", "flow": "req", "data": { "title": "{{school}}", "text": "{{pupils}} pupils", "mail": "office@example.org", "var": "decision", "wait": 2, "unit": "days",
                "fields": [{ "id": "g", "var": "guide", "expect": "text", "label": { "en": "Guide" } }], "ways": [{ "id": "yes", "name": "Agree" }, { "id": "no", "name": "Refuse" }] } },
            { "id": "yes", "type": "set", "flow": "req", "data": { "items": [{ "var": "result", "value": "={school: school, guide: guide, by: decision.by}" }] } },
            { "id": "no", "type": "set", "flow": "req", "data": { "items": [{ "var": "result", "value": "=\"No: \" + decision.note" }] } },
        ],
        "edges": ["req_0 > ask", "ask.yes > yes", "ask.no > no"],
        "flows": { "req": { "name": "Request", "output": "result", "inputs": [
            { "name": "school", "about": "School", "needed": true, "label": { "en": "Name of the school", "kn": "ಶಾಲೆಯ ಹೆಸರು" } }, { "name": "pupils", "about": "How many", "kind": "number", "needed": true },
            { "name": "class", "about": "Class", "kind": "choice", "options": ["low", "high"] }, { "name": "list", "about": "A list", "kind": "file" },
        ] } },
        "routines": { "form": { "name": "Form", "on": true, "when": "form", "flow": "req", "open": true, "reply": false, "atOnce": 20, "title": { "en": "Visit us", "kn": "ಭೇಟಿ ನೀಡಿ" }, "done": { "en": "Thank you, {{school}}!", "kn": "ಧನ್ಯವಾದ, {{school}}!" } },
            "desk": { "name": "Desk", "on": true, "when": "call", "flow": "req", "open": true, "values": [{ "var": "school", "value": "{{event.body.school}}" }, { "var": "pupils", "value": "=event.body.pupils" }] } },
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn forms_and_decisions() {
    let s = Server::start(|_| {}).await;
    let (mail, sent) = fake(|_, _| json!({ "id": "m1" })).await;
    s.connect("mail-api", json!({ "url": mail, "key": "k", "from": "museum@example.org" })).await;
    let id = s.whole(asking(), json!([])).await;
    let form = format!("{}/form/{id}/form", s.url);
    let page = s.http.get(format!("{form}?lang=kn&school=Sunrise%3Cb%3E")).send().await.unwrap();
    let policy = page.headers()["content-security-policy"].to_str().unwrap().to_string();
    let html = page.text().await.unwrap();
    assert!(html.contains("ಭೇಟಿ ನೀಡಿ") && html.contains("ಶಾಲೆಯ ಹೆಸರು") && html.contains("Sunrise&lt;b&gt;") && !html.contains("Sunrise<b>"), "{html}");
    assert!(policy.contains("nonce-") && !policy.contains("unsafe-inline' 'unsafe-eval"), "{policy}");
    let part = |t: &str| reqwest::multipart::Part::text(t.to_string());
    let filled = |school: &str, pupils: &str| {
        reqwest::multipart::Form::new()
            .part("school", part(school))
            .part("pupils", part(pupils))
            .part("class", part("high"))
            .part("list", part("a,b\n1,2\n").file_name("list.csv"))
    };
    let send = |f: reqwest::multipart::Form| s.http.post(format!("{form}?lang=kn")).multipart(f).send();
    // What is missing or wrong is asked for again, and nothing starts.
    let r = send(filled("Sunrise", "many")).await.unwrap();
    assert_eq!(r.status(), 422);
    assert!(r.text().await.unwrap().contains("Sunrise"), "what was right stays filled in");
    // A machine that fills in what people can't see is thanked and forgotten.
    assert!(send(filled("Robot", "1").part("_site", part("http://spam.example"))).await.unwrap().status().is_success());
    assert!(s.get(&format!("/api/bots/{id}/runs")).await.as_array().unwrap().is_empty());
    let r = send(filled("Sunrise", "42")).await.unwrap().text().await.unwrap();
    assert!(r.contains("ಧನ್ಯವಾದ, Sunrise!"), "{r}");

    // It waits for a colleague: in the runs, in the inbox, and by email.
    let run = s.runs(&id, 1).await[0].clone();
    assert_eq!((&run["state"], &run["by"]), (&json!("deciding"), &json!("form")), "{run}");
    let run = run["run"].as_str().unwrap();
    let asked = s.get(&format!("/api/conversations/{run}")).await;
    assert_eq!((&asked["asks"]["title"], &asked["asks"]["fields"][0]["label"]), (&json!("Sunrise"), &json!("Guide")), "{asked}");
    assert!(s.get("/api/conversations?mode=waiting").await.to_string().contains(run), "it is in the inbox");
    let letter = wait_for("the email", || sent.lock().unwrap().first().cloned()).await.1.to_string();
    let link = letter.split("/decide/").nth(1).unwrap().split(['"', ' ', '\\', ')']).next().unwrap().to_string();
    let decide = format!("{}/decide/{link}", s.url);
    let guessed = format!("{}{}", &decide[..decide.len() - 1], if decide.ends_with('0') { '1' } else { '0' });
    assert_eq!(s.http.get(guessed).send().await.unwrap().status(), 404);
    let page = s.http.get(&decide).send().await.unwrap().text().await.unwrap();
    assert!(page.contains("42 pupils") && page.contains("Agree") && page.contains("Guide"), "{page}");
    let settle = |guide: &str| {
        s.http.post(&decide).multipart(reqwest::multipart::Form::new().part("guide", part(guide)).part("_way", part("yes")).part("_name", part("Ravi"))).send()
    };
    assert_eq!(settle("").await.unwrap().status(), 422, "agreeing needs a guide");
    assert!(settle("Asha").await.unwrap().status().is_success());
    let done = s.settled(&id, run).await;
    assert_eq!((&done["output"]["guide"], &done["output"]["school"]), (&json!("Asha"), &json!("Sunrise")), "{done}");
    // Nobody decides twice.
    assert!(!settle("Meera").await.unwrap().text().await.unwrap().contains("settled"));
    let (status, _) = s.send("POST", &format!("/api/conversations/{run}"), Some(json!({ "do": "decide", "way": "no" }))).await;
    assert!(!status.is_success());

    // The file came along, and refusing needs no guide.
    send(filled("Lakeside", "7")).await.unwrap();
    let run = s.runs(&id, 2).await[0]["run"].as_str().unwrap().to_string();
    let file = s.get(&format!("/api/bots/{id}/runs/{run}")).await["input"]["values"]["list"].clone();
    assert_eq!(s.http.get(format!("{}{}", s.url, file["url"].as_str().or(file.as_str()).unwrap())).send().await.unwrap().text().await.unwrap(), "a,b\n1,2\n", "{file}");
    s.post(&format!("/api/conversations/{run}"), json!({ "do": "decide", "way": "no", "note": "Closed" })).await;
    assert_eq!(s.settled(&id, &run).await["output"], "No: Closed");
    // A program that asks for the same hears at once that it takes longer.
    let path = s.get(&format!("/api/bots/{id}/routines")).await["desk"]["path"].as_str().unwrap().to_string();
    let r = s.http.post(format!("{}{path}", s.url)).json(&json!({ "school": "Hilltop", "pupils": 9 })).send().await.unwrap();
    assert_eq!(r.status(), 202);
    assert_eq!(r.json::<Value>().await.unwrap()["state"], "deciding");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_waits_survives_a_restart() {
    let dir = std::env::temp_dir().join(format!("openbot-test-{}", random_id()));
    let options = || Options { port: 0, find_models: false, ..Default::default() };
    let http = client();
    let mut run = String::new();
    let mut bot = String::new();
    let mut before = Value::Null;
    for round in 0..2 {
        let running = serve(options(), openbot_server::storage::Folders::at(&dir)).await.unwrap();
        let s = Server { url: format!("http://127.0.0.1:{}", running.address.port()), run: running, dir: dir.clone(), http: http.clone() };
        if round == 0 {
            bot = s.whole(asking(), json!([])).await;
            // A program doesn't have to stay on the line until someone has decided.
            let r = s.post(&format!("/api/v1/bots/{bot}/flows/req/run"), json!({ "inputs": { "school": "Sunrise", "pupils": 3 } })).await;
            assert_eq!(r["state"], "deciding", "{r}");
            run = r["run"].as_str().unwrap().into();
            before = s.settled(&bot, &run).await["steps"].clone();
            assert!(!before.as_array().unwrap().is_empty());
            // The folder has to outlive this server.
            s.run.app.channels.stop();
            std::mem::forget(s);
            tokio::time::sleep(Duration::from_millis(200)).await;
        } else {
            assert_eq!(s.settled(&bot, &run).await["state"], "deciding");
            s.post(&format!("/api/conversations/{run}"), json!({ "do": "decide", "way": "yes", "values": { "guide": "Asha" } })).await;
            let done = s.settled(&bot, &run).await;
            assert_eq!(done["output"]["guide"], "Asha");
            let steps = done["steps"].as_array().unwrap();
            let nodes = |v: &[Value]| v.iter().map(|x| x["node"].as_str().unwrap().to_string()).collect::<Vec<_>>();
            let before = before.as_array().unwrap();
            assert!(
                steps.len() > before.len() && nodes(steps).starts_with(&nodes(before)),
                "what it did before is part of its record: {:?} {:?}",
                nodes(before),
                nodes(steps)
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn another_program_lets_it_go_on() {
    let s = Server::start(|_| {}).await;
    let (api, log) = fake(|_, _| json!({ "accepted": true })).await;
    let bot = json!({
        "name": "Payments", "nodes": [
            { "id": "send", "type": "api", "flow": "pay", "data": { "method": "POST", "url": format!("{api}/pay"), "headers": [], "body": "{\"back\": \"{{resume_url}}\"}", "save": [] } },
            { "id": "wait", "type": "pause", "flow": "pay", "data": { "call": true, "seconds": 2, "unit": "days" } },
            { "id": "set", "type": "set", "flow": "pay", "data": { "items": [{ "var": "result", "value": "=event.body.amount" }] } },
        ],
        "edges": ["start > hi", "pay_0 > send", "send > wait", "wait > set"], "flows": { "pay": { "name": "Pay", "output": "result" } },
    });
    let mut bot = bot;
    bot["nodes"].as_array_mut().unwrap().push(say("hi", "Hello"));
    let id = s.whole(bot, json!([])).await;
    // Two days are too long to stay on the line.
    let r = s.post(&format!("/api/v1/bots/{id}/flows/pay/run"), json!({})).await;
    assert_eq!(r["state"], "waiting", "{r}");
    let run = r["run"].as_str().unwrap();
    let back = wait_for("the request", || log.lock().unwrap().first().cloned()).await.1["back"].as_str().unwrap().to_string();
    let path = back.split_once("/go/").unwrap().1.to_string();
    assert_eq!(s.http.post(format!("{}/go/{}x", s.url, &path[..path.len() - 1])).json(&json!({ "amount": 1 })).send().await.unwrap().status(), 404);
    assert!(s.http.post(format!("{}/go/{path}", s.url)).json(&json!({ "amount": 95 })).send().await.unwrap().status().is_success());
    assert_eq!(s.settled(&id, run).await["output"], 95);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_clock_folders_and_feeds() {
    let s = Server::start(|_| {}).await;
    let feed = Arc::new(std::sync::Mutex::new(vec!["old"]));
    let shown = feed.clone();
    let server = Router::new().fallback(any(move || {
        let items: String =
            shown.lock().unwrap().iter().map(|n| format!("<item><guid>{n}</guid><title>Story {n}</title><link>https://example.org/{n}</link></item>")).collect();
        async move { ([("content-type", "application/rss+xml")], format!("<rss version=\"2.0\"><channel><title>News</title>{items}</channel></rss>")) }
    }));
    let address = listen(server).await;
    let inbox = s.dir.join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    std::fs::write(inbox.join("before.csv"), "n\n1\n").unwrap();
    s.ok("PUT", "/api/settings", Some(json!({ "folders": [inbox.display().to_string()] }))).await;
    let bot = json!({
        "name": "Watcher", "nodes": [
            { "id": "f1", "type": "file", "flow": "file", "data": { "op": "read", "file": "{{event.file.path}}", "form": "rows", "var": "rows" } },
            { "id": "f2", "type": "table", "flow": "file", "data": { "table": "log", "op": "add", "values": [{ "var": "text", "value": "{{event.file.name}} {{sum(rows, \"n\")}}" }] } },
            { "id": "n1", "type": "table", "flow": "news", "data": { "table": "log", "op": "add", "values": [{ "var": "text", "value": "{{len(event.items)}} {{event.item.title}}" }] } },
            { "id": "d1", "type": "table", "flow": "day", "data": { "table": "log", "op": "add", "values": [{ "var": "text", "value": "every day {{len(event.date)}}" }] } },
        ],
        "edges": ["file_0 > f1", "f1 > f2", "news_0 > n1", "day_0 > d1"], "flows": { "file": { "name": "File" }, "news": { "name": "News" }, "day": { "name": "Day" } },
        "routines": {
            "files": { "name": "Files", "on": true, "when": "folder", "source": inbox.display().to_string(), "only": "*.csv", "every": 60, "flow": "file" },
            "news": { "name": "News", "on": true, "when": "feed", "source": address, "every": 60, "flow": "news" },
            "day": { "name": "Day", "on": true, "when": "time", "at": "03:30", "late": true, "flow": "day" },
        },
    });
    let id = s.whole(bot, log_table()).await;
    let app = &s.run.app;
    let doc = s.get(&format!("/api/bots/{id}")).await["doc"].clone();
    let routine = |name: &str| serde_json::from_value(doc["routines"][name].clone()).unwrap();
    let texts = || async { rows(&s, &id, "log").await.iter().map(|r| r["text"].as_str().unwrap().to_string()).collect::<Vec<_>>() };
    // What is there when it is switched on is left alone.
    runs::look(app, &id, "files", &routine("files")).await;
    runs::look(app, &id, "news", &routine("news")).await;
    std::fs::write(inbox.join("new.csv"), "n\n20\n22\n").unwrap();
    std::fs::write(inbox.join("new.txt"), "not this one").unwrap();
    // Files that were changed a moment ago may not be complete yet.
    let earlier = std::time::SystemTime::now() - Duration::from_secs(60);
    std::fs::File::options().write(true).open(inbox.join("new.csv")).unwrap().set_modified(earlier).unwrap();
    feed.lock().unwrap().insert(0, "fresh");
    for _ in 0..2 {
        runs::look(app, &id, "files", &routine("files")).await;
        runs::look(app, &id, "news", &routine("news")).await;
    }
    until("both", || async { texts().await.len() >= 2 }).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut got = texts().await;
    got.sort();
    assert_eq!(got, ["1 Story fresh", "new.csv 42"], "each once, although it looked twice");
    // OpenBot wasn't running at half past three, and makes up for it, once.
    let yesterday = openbot_server::db::now() - 2 * 86_400;
    app.db().set_kv(&format!("routine:{id}/day"), &yesterday.to_string()).unwrap();
    app.runs.replan();
    until("the report", || async { texts().await.iter().any(|t| t == "every day 10") }).await;
    app.runs.replan();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(texts().await.iter().filter(|t| t.starts_with("every")).count(), 1);
    assert!(s.get(&format!("/api/bots/{id}/routines")).await["day"]["next"].as_i64().unwrap() > openbot_server::db::now());
}

/// Asks for a hall and a name, and writes down each conversation that is over.
async fn hotline(s: &Server) -> String {
    let bot = json!({
        "name": "Hotline", "nodes": [
            { "id": "q", "type": "question", "data": { "text": { "en": "Which hall?" }, "expect": "choice", "choices": [{ "id": "a", "label": { "en": "Engines" } }, { "id": "b", "label": { "en": "Dome" } }], "var": "hall" } },
            { "id": "h", "type": "handoff", "data": { "text": { "en": "Someone will be with you." }, "timeout": 600 } },
            { "id": "n", "type": "question", "data": { "text": { "en": "Your name?" }, "var": "name" } },
            { "id": "w", "type": "table", "flow": "over", "data": { "table": "log", "op": "add", "values": [{ "var": "text", "value": "{{event.vars.hall}}|{{event.text}}" }] } },
        ],
        "edges": ["start > q", "q.a > n", "q.b > h", "h > n", "h.else > n", "over_0 > w"],
        "flows": { "over": { "name": "Over" } },
        "routines": { "r": { "name": "Calls", "on": true, "when": "ended", "every": 30, "flow": "over", "atOnce": 5 } },
    });
    s.whole(bot, log_table()).await
}

#[tokio::test(flavor = "multi_thread")]
async fn conversations_are_over_when_people_leave() {
    let s = Server::start(|_| {}).await;
    let id = hotline(&s).await;
    let texts = || async { rows(&s, &id, "log").await.iter().map(|r| r["text"].as_str().unwrap().to_string()).collect::<Vec<_>>() };
    let db = || s.run.app.db();
    let due = |session: &str| db().get().execute("UPDATE timers SET at = 1 WHERE session = ?1 AND flow = '#over r'", [session]).unwrap();
    let talk = s.post(&format!("/api/v1/bots/{id}/sessions"), json!({})).await["session"].as_str().unwrap().to_string();
    assert_eq!(due(&talk), 0, "nobody has said anything yet");
    s.post(&format!("/api/v1/sessions/{talk}/messages"), json!({ "text": "Engines" })).await;
    let at: i64 = db().get().query_row("SELECT at FROM timers WHERE session = ?1", [&talk], |r| r.get(0)).unwrap();
    assert!((1790..=1800).contains(&(at - openbot_server::db::now())), "{at}");
    // Half an hour later.
    assert_eq!(due(&talk), 1);
    until("the first note", || async { texts().await.len() == 1 }).await;
    assert_eq!(texts().await, ["Engines|bot: Which hall?\nvisitor: Engines\nbot: Your name?\n"]);
    // Whoever comes back goes on where they were, and what was told before isn't told again.
    let r = s.post(&format!("/api/v1/sessions/{talk}/messages"), json!({ "text": "Asha" })).await;
    assert_eq!(r["events"][0]["mode"], "ended", "{r}");
    until("the second note", || async { texts().await.len() == 2 }).await;
    assert!(texts().await.iter().any(|t| t == "Engines|visitor: Asha\n"), "{:?}", texts().await);
    assert_eq!(due(&talk), 0, "it ended, so there is nothing left to wait for");
}

/// Someone on the phone, the way Asterisk passes them on: one byte for the kind, two for the length.
struct Caller {
    line: tokio::net::TcpStream,
}

impl Caller {
    async fn dial(port: u16, call: &str) -> Self {
        let mut line = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let id: Vec<u8> = (0..32).step_by(2).map(|i| u8::from_str_radix(&call.replace('-', "")[i..i + 2], 16).unwrap()).collect();
        line.write_all(&[&[1, 0, 16], &id[..]].concat()).await.unwrap();
        Self { line }
    }
    async fn press(&mut self, keys: &str) {
        for k in keys.bytes() {
            self.line.write_all(&[3, 0, 1, k]).await.unwrap();
        }
    }
    async fn hang_up(mut self) {
        self.line.write_all(&[0, 0, 0]).await.unwrap();
        assert!(self.cut_off(5).await);
    }
    /// Whether the other side has hung up within some seconds.
    async fn cut_off(&mut self, seconds: u64) -> bool {
        let gone = async {
            let mut head = [0u8; 3];
            while self.line.read_exact(&mut head).await.is_ok() && head[0] != 0 {
                let mut sound = vec![0; usize::from(u16::from_be_bytes([head[1], head[2]]))];
                assert_eq!(sound.len(), 320, "a steady stream of 20 ms each");
                if self.line.read_exact(&mut sound).await.is_err() {
                    break;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(seconds), gone).await.is_ok()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_from_the_greeting_to_the_end() {
    let s = Server::start(|_| {}).await;
    let id = hotline(&s).await;
    let c = json!({ "id": "", "api": "phone", "name": "Phone", "enabled": true, "bot": id, "voice": false, "values": {}, "start": "" });
    let line = s.post("/api/connections", c).await["id"].as_str().unwrap().to_string();
    let call = s.run.app.settings().connection(&line).unwrap().values["callId"].clone();
    let free = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    tokio::spawn(openbot_server::phone::serve(s.run.app.clone(), free));
    until("the line", || async { tokio::net::TcpStream::connect(("127.0.0.1", free)).await.is_ok() }).await;
    let texts = || async { rows(&s, &id, "log").await.iter().map(|r| r["text"].as_str().unwrap().to_string()).collect::<Vec<_>>() };
    let latest = || async { s.get("/api/conversations?count=1").await[0].clone() };
    let said = || async {
        let talk = latest().await["id"].as_str().unwrap_or_default().to_string();
        let all = s.get(&format!("/api/conversations/{talk}")).await["messages"].clone();
        all.as_array().unwrap().iter().map(|m| m["text"].as_str().unwrap_or_default().to_string()).collect::<Vec<_>>()
    };
    // Keys choose, and whoever hangs up has ended the conversation, with what they said last.
    let mut caller = Caller::dial(free, &call).await;
    until("the greeting", || async { !latest().await.is_null() && said().await.len() == 1 }).await;
    caller.press("1#").await;
    until("the answer", || async { said().await.len() == 3 }).await;
    caller.press("42").await;
    caller.hang_up().await;
    until("the note", || async { texts().await.len() == 1 }).await;
    assert_eq!(texts().await, ["Engines|bot: Which hall?\nvisitor: 1\nbot: Your name?\nvisitor: 42\n"]);
    assert_eq!(latest().await["mode"], "ended");
    // Whoever is waiting for a person isn't asked to speak up, and the call ends when the conversation does.
    let mut caller = Caller::dial(free, &call).await;
    until("the second greeting", || async { said().await.len() == 1 }).await;
    caller.press("2#").await;
    until("a colleague to be called", || async { latest().await["mode"] == "human" }).await;
    let talk = latest().await["id"].as_str().unwrap().to_string();
    s.post(&format!("/api/conversations/{talk}"), json!({ "do": "reply", "text": "Good morning!" })).await;
    assert!(!caller.cut_off(1).await);
    s.post(&format!("/api/conversations/{talk}"), json!({ "do": "return" })).await;
    until("the question", || async { said().await.last().is_some_and(|t| t == "Your name?") }).await;
    caller.press("7#").await;
    assert!(caller.cut_off(10).await, "the bot hangs up after the last word");
    until("both notes", || async { texts().await.len() == 2 }).await;
    let run = s.runs(&id, 2).await[0]["run"].as_str().unwrap().to_string();
    let event = s.get(&format!("/api/bots/{id}/runs/{run}")).await["input"]["event"].clone();
    assert_eq!((&event["channel"], &event["messages"][3]), (&json!("phone"), &json!({ "role": "staff", "text": "Good morning!" })), "{event}");
    // Someone who hangs up at once has said nothing worth a note.
    Caller::dial(free, &call).await.hang_up().await;
    until("the third call", || async { latest().await["id"] != talk.as_str() && latest().await["mode"] == "ended" }).await;
    assert_eq!(texts().await.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn tables_start_flows() {
    let s = Server::start(|_| {}).await;
    // It answers every new row with another row, which must not go on for ever.
    let bot = json!({
        "name": "Echo", "nodes": [
            { "id": "e1", "type": "table", "flow": "echo", "data": { "table": "log", "op": "add", "values": [{ "var": "text", "value": "{{event.change}} {{event.row.text}}" }] } },
        ],
        "edges": ["echo_0 > e1"], "flows": { "echo": { "name": "Echo" } },
        "routines": { "r": { "name": "Row", "on": true, "when": "row", "table": "log", "may": ["add"], "flow": "echo" } },
    });
    let id = s.whole(bot, log_table()).await;
    s.post(&format!("/api/bots/{id}/tables/log/rows"), json!({ "text": "x" })).await;
    until("some echoes", || async { rows(&s, &id, "log").await.len() >= 3 }).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let n = rows(&s, &id, "log").await.len();
    assert!((3..=8).contains(&n), "{n} rows");
    assert!(rows(&s, &id, "log").await.iter().any(|r| r["text"] == "add x"));
}

#[tokio::test(flavor = "multi_thread")]
async fn steps_try_again_and_work_side_by_side() {
    let s = Server::start(|_| {}).await;
    let (asked, now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (a, n, m) = (asked.clone(), now.clone(), most.clone());
    let server = Router::new().fallback(any(move |r: Request| {
        let (a, n, m) = (a.clone(), n.clone(), m.clone());
        async move {
            let path = r.uri().path().to_string();
            if path == "/shaky" {
                let nr = a.fetch_add(1, Ordering::SeqCst);
                return if nr < 2 { StatusCode::SERVICE_UNAVAILABLE.into_response() } else { Json(json!({ "nr": nr })).into_response() };
            }
            if path == "/wrong" {
                a.fetch_add(1, Ordering::SeqCst);
                return StatusCode::NOT_FOUND.into_response();
            }
            m.fetch_max(n.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(80)).await;
            n.fetch_sub(1, Ordering::SeqCst);
            Json(json!({ "path": path })).into_response()
        }
    }));
    let url = listen(server).await;
    let get = |id: &str, flow: &str, path: &str, more: Value| {
        let mut n =
            json!({ "id": id, "type": "api", "flow": flow, "data": { "url": format!("{url}/{path}"), "headers": [], "save": [{ "var": "got", "value": "=response" }] } });
        n.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap());
        n
    };
    let set = |id: &str, flow: &str, value: &str| json!({ "id": id, "type": "set", "flow": flow, "data": { "items": [{ "var": "result", "value": value }] } });
    let bot = json!({
        "name": "Side by side", "nodes": [
            get("s1", "shaky", "shaky", json!({ "retry": { "times": 3, "wait": 0.01 } })), set("s2", "shaky", "=got.nr"),
            get("w1", "wrong", "wrong", json!({ "retry": { "times": 3, "wait": 0.01 } })), set("w2", "wrong", "=\"no: \" + error"),
            { "id": "b1", "type": "batch", "flow": "all", "data": { "what": "each", "list": "[\"a\", \"b\", \"c\", \"d\", \"e\", \"f\"]", "flow": "one", "item": "x", "atOnce": 3, "var": "made" } }, set("b2", "all", "=made"),
            get("o1", "one", "{{x}}", json!({})), set("o2", "one", "=x + got.path"),
        ],
        "edges": ["shaky_0 > s1", "s1 > s2", "wrong_0 > w1", "w1.else > w2", "all_0 > b1", "b1 > b2", "one_0 > o1", "o1 > o2"],
        "flows": { "shaky": { "name": "Shaky", "output": "result" }, "wrong": { "name": "Wrong", "output": "result" }, "all": { "name": "All", "output": "result" }, "one": { "name": "One", "output": "result", "inputs": [{ "name": "x" }] } },
        "routines": { "r": { "name": "r", "on": false, "flow": "all" } },
    });
    let id = s.whole(bot, json!([])).await;
    let run = |flow: &'static str| {
        let (s, id) = (&s, &id);
        async move { s.post(&format!("/api/v1/bots/{id}/flows/{flow}/run"), json!({})).await }
    };
    let r = run("shaky").await;
    assert_eq!((&r["output"], asked.swap(0, Ordering::SeqCst)), (&json!(2), 3), "{r}");
    let steps = s.get(&format!("/api/bots/{id}/runs/{}", r["run"].as_str().unwrap())).await["steps"].clone();
    assert_eq!(steps.as_array().unwrap().iter().find(|p| p["node"] == "s1").unwrap()["tries"], 3);
    // What the service refuses it will refuse again.
    let r = run("wrong").await;
    assert!(r["output"].as_str().unwrap().contains("404") && asked.load(Ordering::SeqCst) == 1, "{r}");
    let r = run("all").await;
    assert_eq!(r["output"], json!(["a/a", "b/b", "c/c", "d/d", "e/e", "f/f"]), "{r}");
    assert_eq!(most.load(Ordering::SeqCst), 3, "three at a time");
}

#[tokio::test(flavor = "multi_thread")]
async fn files_and_databases() {
    let s = Server::start(|_| {}).await;
    let (reports, elsewhere) = (s.dir.join("reports"), s.dir.join("elsewhere"));
    std::fs::create_dir_all(&reports).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    s.ok("PUT", "/api/settings", Some(json!({ "folders": [reports.display().to_string()] }))).await;
    let base = s.connect("sqlite", json!({ "file": s.dir.join("visitors.db").display().to_string(), "readOnly": "no" })).await;
    let reader = s.connect("sqlite", json!({ "file": s.dir.join("visitors.db").display().to_string(), "readOnly": "yes" })).await;
    let sql = |id: &str, server: &str, query: &str, values: Value| json!({ "id": id, "type": "sql", "flow": "db", "data": { "server": server, "query": query, "values": values, "var": id } });
    let bot = json!({
        "name": "Files", "nodes": [
            sql("d1", &base, "create table if not exists v (name text, n integer)", json!([])),
            sql("d2", &base, "insert into v values (:name, :n)", json!([{ "var": "name", "value": "{{who}}" }, { "var": "n", "value": "=2" }])),
            sql("d3", &reader, "select name, n from v where name = :name", json!([{ "var": "name", "value": "{{who}}" }])),
            { "id": "m1", "type": "file", "flow": "db", "data": { "op": "make", "name": "list", "kind": "xlsx", "data": "{{d3}}", "folder": reports.display().to_string(), "var": "made" } },
            { "id": "m2", "type": "file", "flow": "db", "data": { "op": "read", "file": "{{made.path}}", "form": "rows", "var": "result" } },
            { "id": "x1", "type": "file", "flow": "out", "data": { "op": "make", "name": "x", "kind": "txt", "data": "no", "folder": elsewhere.display().to_string(), "var": "made" } },
            sql("x2", &reader, "delete from v", json!([])),
        ],
        "edges": ["db_0 > d1", "d1 > d2", "d2 > d3", "d3 > m1", "m1 > m2", "out_0 > x1", "x1.else > x2"],
        "flows": { "db": { "name": "Db", "output": "result", "inputs": [{ "name": "who", "needed": true }] }, "out": { "name": "Out" } },
        "routines": { "r": { "name": "r", "on": false, "flow": "db" } },
    });
    let mut bot = bot;
    bot["nodes"][6]["flow"] = "out".into();
    let id = s.whole(bot, json!([])).await;
    // A name that would be a command somewhere else is only a name.
    let who = "ರವಿ'); drop table v; --";
    let r = s.post(&format!("/api/v1/bots/{id}/flows/db/run"), json!({ "inputs": { "who": who } })).await;
    assert_eq!(r["output"], json!([{ "name": who, "n": 2 }]), "{r}");
    assert!(reports.join("list.xlsx").is_file());
    let r = s.post(&format!("/api/v1/bots/{id}/flows/out/run"), json!({})).await;
    assert!(r["state"] == "failed" && r["error"].as_str().unwrap().contains("readonly"), "{r}");
    assert!(std::fs::read_dir(&elsewhere).unwrap().next().is_none(), "nothing is written outside of the folders that are allowed");
}

#[tokio::test(flavor = "multi_thread")]
async fn every_example_works() {
    let s = Server::start(|_| {}).await;
    let all = s.get("/api/templates").await;
    let all = all.as_array().unwrap();
    assert!(all.len() >= 19);
    for e in all {
        let name = e["id"].as_str().unwrap();
        let made = s.post("/api/bots", json!({ "template": name })).await;
        let id = made["id"].as_str().unwrap();
        // Its own tests go through, although no model is anywhere near.
        let report = s.post(&format!("/api/bots/{id}/tests/run"), json!({})).await;
        assert_eq!(report["ok"], true, "{name}: {report:#}");
        assert!(!report["tests"].as_array().unwrap().is_empty(), "{name} has no tests");
        s.post(&format!("/api/bots/{id}/publish"), json!({})).await;
        // The page it opens with is one that there is.
        let doc = s.get(&format!("/api/bots/{id}")).await["doc"].clone();
        let (page, part) = made["open"].as_str().unwrap().split_once('/').unwrap_or((made["open"].as_str().unwrap(), ""));
        let group = match page {
            "agents" => "agents",
            "runs" => "routines",
            _ => continue,
        };
        assert!(doc[group][part].is_object(), "{name} opens with {page}/{part}");
    }
}

/// A workflow as n8n exports it: a webhook, fields, a condition, a request, code, and an answer.
fn n8n_workflow(service: &str) -> Value {
    let node = |name: &str, kind: &str, x: i32, parameters: Value| json!({ "name": name, "type": format!("n8n-nodes-base.{kind}"), "typeVersion": 2, "position": [x, 100], "parameters": parameters });
    let to = |names: &[&str]| json!({ "main": names.iter().map(|n| json!([{ "node": n, "type": "main", "index": 0 }])).collect::<Vec<_>>() });
    let test = json!({ "conditions": { "combinator": "and", "conditions": [{ "leftValue": "={{ $json.people }}", "rightValue": 10, "operator": { "type": "number", "operation": "gt" } }] } });
    json!({
        "name": "Group visits",
        "nodes": [
            node("Webhook", "webhook", 0, json!({ "httpMethod": "POST", "path": "visit", "responseMode": "responseNode" })),
            node("Details", "set", 200, json!({ "assignments": { "assignments": [
                { "name": "school name", "type": "string", "value": "={{ $json.body.school.trim() }}" },
                { "name": "people", "type": "number", "value": "={{ $json.body.people }}" }
            ] } })),
            node("Many?", "if", 400, test),
            node("Book a guide", "httpRequest", 600, json!({ "method": "POST", "url": format!("={service}/guides/{{{{ $json.people }}}}"), "sendBody": true, "specifyBody": "json", "jsonBody": "={\"for\": \"{{ $('Details').item.json['school name'] }}\"}" })),
            node("Label", "code", 800, json!({ "jsCode": "return $input.all().map((x) => ({ json: { guide: x.json.guide, label: `${$('Details').first().json['school name']} (${x.json.guide})` } }));" })),
            node("Answer", "respondToWebhook", 1000, json!({ "respondWith": "json", "responseBody": "={{ $json }}", "options": { "responseCode": 201 } })),
            node("Small group", "respondToWebhook", 600, json!({ "respondWith": "text", "responseBody": "=Come along, {{ $json['school name'] }}!" })),
            node("Sticky Note", "stickyNote", 0, json!({ "content": "Made by hand", "width": 200, "height": 90 }))
        ],
        "connections": { "Webhook": to(&["Details"]), "Details": to(&["Many?"]), "Many?": to(&["Book a guide", "Small group"]), "Book a guide": to(&["Label"]), "Label": to(&["Answer"]) }
    })
}

/// A workflow in Dify's language: two models side by side, a template with a loop, code, and a list.
const DIFY: &str = r##"
app: { name: Label writer, mode: workflow, icon: "🏷️" }
kind: app
workflow:
  graph:
    nodes:
      - { id: "1", position: { x: 0, y: 0 }, data: { type: start, title: Start, variables: [{ variable: object, label: Object, type: text-input, required: true }, { variable: tone, label: Tone, type: select, options: [plain, playful] }] } }
      - { id: "2", position: { x: 300, y: 0 }, data: { type: llm, title: First text, model: { name: gpt-x }, prompt_template: [{ role: system, text: "Write about {{#1.object#}}." }] } }
      - { id: "3", position: { x: 300, y: 200 }, data: { type: llm, title: Second text, model: { name: gpt-x }, prompt_template: [{ role: system, text: "Be {{#1.tone#}}." }, { role: user, text: "{{#1.object#}}" }] } }
      - { id: "4", position: { x: 600, y: 0 }, data: { type: code, title: Both, code_language: javascript, code: "function main({ a, b }) { return { texts: [a.length, b.length] }; }", variables: [{ variable: a, value_selector: ["2", text] }, { variable: b, value_selector: ["3", text] }], outputs: {} } }
      - { id: "5", position: { x: 900, y: 0 }, data: { type: iteration, title: Each length, iterator_selector: ["4", texts], output_selector: ["7", output], start_node_id: "6" } }
      - { id: "6", parentId: "5", position: { x: 0, y: 0 }, data: { type: iteration-start, title: "" } }
      - { id: "7", parentId: "5", position: { x: 100, y: 0 }, data: { type: template-transform, title: Words, template: "{{ n }} letters", variables: [{ variable: n, value_selector: ["5", item] }] } }
      - { id: "8", position: { x: 1200, y: 0 }, data: { type: template-transform, title: Sheet, template: "{% for w in all %}{{ loop.index }}. {{ w | upper }}\n{% endfor %}", variables: [{ variable: all, value_selector: ["5", output] }] } }
      - { id: "9", position: { x: 1500, y: 0 }, data: { type: if-else, title: Playful?, cases: [{ case_id: yes, logical_operator: and, conditions: [{ variable_selector: ["1", tone], comparison_operator: is, value: playful }] }] } }
      - { id: "10", position: { x: 1800, y: 0 }, data: { type: end, title: End, outputs: [{ variable: sheet, value_selector: ["8", output] }, { variable: text, value_selector: ["3", text] }] } }
      - { id: "11", position: { x: 1800, y: 200 }, data: { type: end, title: Plain, outputs: [{ variable: sheet, value_selector: ["8", output] }] } }
    edges:
      - { source: "1", target: "2", sourceHandle: source }
      - { source: "1", target: "3", sourceHandle: source }
      - { source: "2", target: "4", sourceHandle: source }
      - { source: "3", target: "4", sourceHandle: source }
      - { source: "4", target: "5", sourceHandle: source }
      - { source: "6", target: "7", sourceHandle: source }
      - { source: "5", target: "8", sourceHandle: source }
      - { source: "8", target: "9", sourceHandle: source }
      - { source: "9", target: "10", sourceHandle: "yes" }
      - { source: "9", target: "11", sourceHandle: "false" }
"##;

#[tokio::test(flavor = "multi_thread")]
async fn workflows_from_n8n_and_dify_run() {
    let s = Server::start(|_| {}).await;
    let (service, log) = fake(|_, _| json!({ "guide": "Meera" })).await;
    let bring = async |name: &str, body: String| {
        let r = s.http.post(format!("{}/api/bots/import?name={name}", s.url)).header("authorization", s.key()).body(body).send().await.unwrap();
        r.json::<Value>().await.unwrap()
    };
    let got = bring("visits.json", n8n_workflow(&service).to_string()).await;
    let id = got["id"].as_str().unwrap().to_string();
    let problems = s.get(&format!("/api/bots/{id}/problems")).await;
    assert!(problems.as_array().unwrap().iter().all(|p| p["error"] != true), "{problems}");
    let doc = s.get(&format!("/api/bots/{id}")).await["doc"].clone();
    assert_eq!((doc["notes"].as_object().unwrap().len(), doc["routines"]["r1"]["when"].as_str()), (2, Some("call")), "their note, and the list of what is left to do");
    s.post(&format!("/api/bots/{id}/publish"), json!({})).await;
    let path = s.get(&format!("/api/bots/{id}/routines")).await["r1"]["path"].as_str().unwrap().to_string();
    let call = async |body: Value| {
        let r = s.http.post(format!("{}{path}", s.url)).json(&body).send().await.unwrap();
        (r.status().as_u16(), r.text().await.unwrap())
    };
    let (status, said) = call(json!({ "school": " Sunrise ", "people": 42 })).await;
    assert_eq!((status, serde_json::from_str::<Value>(&said).unwrap()), (201, json!({ "guide": "Meera", "label": "Sunrise (Meera)" })));
    assert_eq!(log.lock().unwrap().last().unwrap().clone(), ("/guides/42".to_string(), json!({ "for": "Sunrise" })));
    assert_eq!(call(json!({ "school": "Hill School", "people": 3 })).await, (200, "Come along, Hill School!".to_string()));

    let (model, asked) = ollama().await;
    s.connect("ollama", json!({ "url": model })).await;
    let got = bring("labels.yml", DIFY.to_string()).await;
    let id = got["id"].as_str().unwrap().to_string();
    assert!(got["notes"].to_string().contains("one after the other") && got["notes"].to_string().contains("gpt-x"), "{got}");
    let flow = s.get(&format!("/api/bots/{id}")).await["doc"]["routines"]["form"]["flow"].as_str().unwrap().to_string();
    let run = async |tone: &str| {
        let r = s.post(&format!("/api/v1/bots/{id}/flows/{flow}/run"), json!({ "inputs": { "object": "Pelton wheel", "tone": tone } })).await;
        assert_eq!(r["state"], "done", "{r}");
        r["output"].clone()
    };
    s.post(&format!("/api/bots/{id}/publish"), json!({})).await;
    let text = "The dome opened in 1965. It seats three hundred people.";
    let sheet = "1. 55 LETTERS\n2. 55 LETTERS\n";
    assert_eq!(run("playful").await, json!({ "sheet": sheet, "text": text }));
    assert_eq!(run("plain").await, sheet);
    let first = asked.lock().unwrap()[0].1["messages"].to_string();
    assert!(first.contains("Write about Pelton wheel."), "{first}");
}
