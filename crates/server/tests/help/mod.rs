//! What the tests share: a real server in a folder of its own, and stand-ins for services.
#![allow(dead_code)]

use axum::extract::{Json, State};
use axum::routing::{any, get, post};
use axum::Router;
use openbot_server::storage::Folders;
use openbot_server::{serve, Options, Running};
use reqwest::StatusCode;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub struct Server {
    pub run: Running,
    pub dir: PathBuf,
    pub url: String,
    pub http: reqwest::Client,
}

impl Server {
    pub async fn start(edit: impl FnOnce(&mut Options)) -> Self {
        let dir = std::env::temp_dir().join(format!("openbot-test-{}", openbot_server::auth::random_id()));
        // Whatever model runs on the developer's computer must not take part.
        let mut options = Options { port: 0, find_models: false, ..Default::default() };
        edit(&mut options);
        let run = serve(options, Folders::at(&dir)).await.unwrap();
        let url = format!("http://127.0.0.1:{}", run.address.port());
        Self { run, dir, url, http: client() }
    }
    pub fn key(&self) -> String {
        format!("Bearer {}", self.run.app.owner_key)
    }
    pub async fn send(&self, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut r = self.http.request(method.parse().unwrap(), format!("{}{path}", self.url)).header("authorization", self.key());
        if let Some(b) = body {
            r = r.json(&b);
        }
        let r = r.send().await.unwrap();
        (r.status(), r.json().await.unwrap_or(Value::Null))
    }
    pub async fn ok(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let (status, v) = self.send(method, path, body).await;
        assert!(status.is_success(), "{method} {path}: {status} {v}");
        v
    }
    pub async fn get(&self, path: &str) -> Value {
        self.ok("GET", path, None).await
    }
    pub async fn post(&self, path: &str, body: Value) -> Value {
        self.ok("POST", path, Some(body)).await
    }
    /// Saves a flow as a new bot and publishes it.
    pub async fn bot(&self, name: &str, nodes: Value, edges: &[&str]) -> String {
        let id = self.post("/api/bots", json!({ "name": name })).await["id"].as_str().unwrap().to_string();
        let mut doc = self.get(&format!("/api/bots/{id}")).await["doc"].clone();
        let mut map = json!({ "start": { "id": "start", "type": "start" } });
        for n in nodes.as_array().unwrap() {
            map[n["id"].as_str().unwrap()] = n.clone();
            if let Some(flow) = n["flow"].as_str().filter(|f| *f != "main") {
                doc["flows"][flow] = json!({ "name": flow });
            }
        }
        let edges: Value = edges
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let (a, to) = e.split_once(" > ").unwrap();
                let (from, port) = a.split_once('.').unwrap_or((a, "next"));
                (format!("e{i}"), json!({ "id": format!("e{i}"), "from": from, "port": port, "to": to }))
            })
            .collect::<serde_json::Map<_, _>>()
            .into();
        doc["nodes"] = map;
        doc["edges"] = edges;
        let bundle = json!({ "format": "openbot-bundle/1", "bot": doc });
        self.ok("DELETE", &format!("/api/bots/{id}"), None).await;
        assert_eq!(self.post("/api/bots/import", bundle).await["id"], id);
        self.post(&format!("/api/bots/{id}/publish"), json!({})).await;
        id
    }
    /// Saves a whole bot as it is written, with its tables, and publishes it.
    pub async fn whole(&self, mut bot: Value, tables: Value) -> String {
        for (k, v) in [("format", json!("openbot/3")), ("languages", json!(["en"])), ("defaultLanguage", json!("en"))] {
            if bot[k].is_null() {
                bot[k] = v;
            }
        }
        // Steps are written as a list, and each flow gets its beginning.
        let mut nodes = json!({});
        for n in bot["nodes"].as_array().cloned().unwrap_or_default() {
            nodes[n["id"].as_str().unwrap()] = n.clone();
        }
        let flows: Vec<String> = bot["flows"].as_object().into_iter().flatten().map(|(k, _)| k.clone()).chain(["main".into()]).collect();
        for f in flows {
            let id = if f == "main" { "start".to_string() } else { format!("{f}_0") };
            nodes[&id] = json!({ "id": id, "type": "start", "flow": f });
        }
        bot["nodes"] = nodes;
        let mut edges = json!({});
        for (i, e) in bot["edges"].as_array().cloned().unwrap_or_default().iter().enumerate() {
            let (a, to) = e.as_str().unwrap().split_once(" > ").unwrap();
            let (from, port) = a.split_once('.').unwrap_or((a, "next"));
            edges[format!("e{i}")] = json!({ "id": format!("e{i}"), "from": from, "port": port, "to": to });
        }
        bot["edges"] = edges;
        let id = self.post("/api/bots/import", json!({ "format": "openbot-bundle/2", "bot": bot, "tables": tables })).await["id"].as_str().unwrap().to_string();
        self.post(&format!("/api/bots/{id}/publish"), json!({})).await;
        id
    }
    /// Waits until a run has come to rest, and gives it with all its steps.
    pub async fn settled(&self, bot: &str, run: &str) -> Value {
        for _ in 0..600 {
            let r = self.get(&format!("/api/bots/{bot}/runs/{run}")).await;
            if !["running", "waiting"].contains(&r["state"].as_str().unwrap()) {
                return r;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("run {run} never ended: {}", self.get(&format!("/api/bots/{bot}/runs/{run}")).await);
    }
    /// The runs of a bot, the latest first, once there are as many as expected and all have come to rest.
    pub async fn runs(&self, bot: &str, n: usize) -> Vec<Value> {
        for _ in 0..600 {
            let all = self.get(&format!("/api/bots/{bot}/runs")).await.as_array().unwrap().clone();
            if all.len() >= n && all.iter().all(|r| !["running", "waiting"].contains(&r["state"].as_str().unwrap())) {
                return all;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("there were never {n} runs: {}", self.get(&format!("/api/bots/{bot}/runs")).await);
    }
    pub async fn connect(&self, api: &str, values: Value) -> String {
        self.post("/api/connections", json!({ "id": "", "api": api, "name": api, "enabled": true, "bot": "", "voice": false, "values": values, "start": "" })).await["id"]
            .as_str()
            .unwrap()
            .to_string()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.run.app.channels.stop();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).build().unwrap()
}

pub fn say(id: &str, text: &str) -> Value {
    json!({ "id": id, "type": "message", "data": { "texts": [{ "en": text }] } })
}

pub type Log = Arc<Mutex<Vec<(String, Value)>>>;

/// A service that records what it is asked and answers from a function.
pub async fn fake(answer: impl Fn(&str, &Value) -> Value + Clone + Send + Sync + 'static) -> (String, Log) {
    let log: Log = Arc::default();
    let handler = move |State(log): State<Log>, uri: axum::http::Uri, body: axum::body::Bytes| {
        let answer = answer.clone();
        async move {
            let body: Value = serde_json::from_slice(&body).unwrap_or_else(|_| String::from_utf8_lossy(&body).into_owned().into());
            log.lock().unwrap().push((uri.path().to_string(), body.clone()));
            Json(answer(uri.path(), &body))
        }
    };
    let app = Router::new().fallback(any(handler)).with_state(log.clone());
    (listen(app).await, log)
}

pub async fn listen(app: Router) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await });
    url
}

/// Speaks enough of Ollama's API: lists a model, streams a reply in pieces, and embeds.
pub async fn ollama() -> (String, Log) {
    let log: Log = Arc::default();
    let chat = |State(log): State<Log>, Json(body): Json<Value>| async move {
        log.lock().unwrap().push(("chat".into(), body));
        let parts = ["<think>let me", " see</think>", "The dome ", "opened in 19", "65. It seats ", "three hundred people."];
        let lines: String = parts
            .iter()
            .map(|p| json!({ "message": { "role": "assistant", "content": p }, "done": false }).to_string() + "\n")
            .chain([json!({ "message": { "content": "" }, "done": true }).to_string() + "\n"])
            .collect();
        lines
    };
    let embed = |Json(body): Json<Value>| async move {
        let one = |t: &Value| {
            let t = t.as_str().unwrap().to_lowercase();
            ["dome", "engine", "ticket"].iter().map(|w| f32::from(t.contains(w))).chain([0.1]).collect::<Vec<f32>>()
        };
        Json(json!({ "embeddings": body["input"].as_array().unwrap().iter().map(one).collect::<Vec<_>>() }))
    };
    let app = Router::new()
        .route("/api/tags", get(|| async { Json(json!({ "models": [{ "name": "bge-m3:latest" }, { "name": "gemma:2b" }] })) }))
        .route("/api/chat", post(chat))
        .route("/api/embed", post(embed))
        .with_state(log.clone());
    (listen(app).await, log)
}

pub async fn wait_for<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    for _ in 0..600 {
        if let Some(v) = check() {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("timed out waiting for {what}");
}
