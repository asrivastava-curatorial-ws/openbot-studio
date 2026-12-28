//! Signing in to other services: people, programs, MCP servers and mailboxes, against strict stand-ins.

mod help;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Form, Json, Router};
use base64::prelude::{Engine as _, BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD};
use help::*;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// A service that takes nothing on trust.
#[derive(Default)]
struct Office {
    /// What the person agreed to, by the code they were sent back with.
    agreed: HashMap<String, HashMap<String, String>>,
    /// The only tokens that are good right now.
    token: String,
    refresh: String,
    given: usize,
    lasts: i64,
    refuses: bool,
    /// Nobody gets in, with or without a token.
    shut: bool,
    asked: Vec<HashMap<String, String>>,
    heads: Vec<String>,
}

type Shared = Arc<Mutex<Office>>;

fn no(error: &str, text: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": error, "error_description": text }))).into_response()
}

async fn token(State(o): State<Shared>, head: HeaderMap, Form(f): Form<HashMap<String, String>>) -> Response {
    let mut o = o.lock().unwrap();
    let get = |k: &str| f.get(k).cloned().unwrap_or_default();
    o.asked.push(f.clone());
    o.heads.push(head.get("authorization").and_then(|h| h.to_str().ok()).unwrap_or("").into());
    match get("grant_type").as_str() {
        "authorization_code" => {
            let Some(a) = o.agreed.remove(&get("code")) else { return no("invalid_grant", "The code is unknown.") };
            let proof = BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(get("code_verifier")));
            if proof != a["code_challenge"]
                || get("redirect_uri") != a["redirect_uri"]
                || get("client_id") != a["client_id"]
                || get("resource") != a.get("resource").cloned().unwrap_or_default()
            {
                return no("invalid_grant", "This isn't who asked.");
            }
        }
        "refresh_token" if get("refresh_token") == o.refresh && !o.refuses => {}
        "client_credentials" if o.heads.last().unwrap() == &format!("Basic {}", BASE64_STANDARD.encode("prog:s3cret")) && !f.contains_key("client_secret") => {}
        _ => return no("invalid_grant", "Token has been expired or revoked."),
    }
    o.given += 1;
    o.token = format!("token-number-{}", o.given);
    let mut out = json!({ "access_token": o.token, "token_type": "Bearer", "expires_in": o.lasts });
    if get("grant_type") != "client_credentials" {
        o.refresh = format!("refresh-{}", o.given);
        out["refresh_token"] = o.refresh.clone().into();
        out["scope"] = "read write".into();
    }
    Json(out).into_response()
}

fn allowed(o: &Shared, head: &HeaderMap) -> bool {
    let o = o.lock().unwrap();
    !o.shut && !o.token.is_empty() && head.get("authorization").and_then(|h| h.to_str().ok()) == Some(&format!("Bearer {}", o.token))
}

async fn data(State(o): State<Shared>, head: HeaderMap) -> Response {
    if allowed(&o, &head) {
        Json(json!({ "rows": 3 })).into_response()
    } else {
        StatusCode::UNAUTHORIZED.into_response()
    }
}

async fn office() -> (String, Shared) {
    let o: Shared = Arc::new(Mutex::new(Office { lasts: 3600, ..Default::default() }));
    let app = Router::new().route("/token", post(token)).route("/data", any(data)).with_state(o.clone());
    (listen(app).await, o)
}

/// What the person's browser does: agrees at the service and comes back with a code.
async fn agree(s: &Server, o: &Shared, id: &str) -> (String, StatusCode, String) {
    let url = s.post(&format!("/api/signins/{id}"), json!({})).await["url"].as_str().unwrap().to_string();
    let asked: HashMap<String, String> = reqwest::Url::parse(&url).unwrap().query_pairs().into_owned().collect();
    assert_eq!((asked["response_type"].as_str(), asked["code_challenge_method"].as_str()), ("code", "S256"), "{url}");
    assert_eq!(asked["redirect_uri"], format!("http://localhost:{}/signin/back", s.run.address.port()));
    let (state, code) = (asked["state"].clone(), format!("code-{}", o.lock().unwrap().given));
    o.lock().unwrap().agreed.insert(code.clone(), asked);
    // No sign-in to the studio: it may be another browser.
    let r = s.http.get(format!("{}/signin/back?code={code}&state={state}", s.url)).send().await.unwrap();
    (state, r.status(), r.text().await.unwrap())
}

/// A flow that asks the service for its data.
fn asks(url: &str, key: &str) -> Value {
    json!({
        "name": "Reader", "nodes": [
            say("hi", "Hello"),
            { "id": "a", "type": "api", "flow": "read", "data": { "method": "GET", "url": format!("{url}/data"), "headers": [{ "name": "Authorization", "value": format!("Bearer {{{{secret.{key}}}}}") }], "save": [{ "var": "got", "value": "=response" }] } },
            { "id": "b", "type": "set", "flow": "read", "data": { "items": [{ "var": "result", "value": "=got.rows" }] } },
        ],
        "edges": ["start > hi", "read_0 > a", "a > b"], "flows": { "read": { "name": "Read", "output": "result", "inputs": [] } },
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_signs_in_and_stays_signed_in() {
    let s = Server::start(|_| {}).await;
    let (url, o) = office().await;
    let made = json!({ "id": "", "api": "oauth2", "name": "Museum drive", "enabled": true, "values": { "authorize": format!("{url}/authorize?x=1"), "token": format!("{url}/token"), "client": "me", "secret": "hidden-secret", "scopes": "read write", "issuer": url } });
    let id = s.post("/api/connections", made).await["id"].as_str().unwrap().to_string();
    assert_eq!(id, "museum_drive", "bots know it by its name");
    let bot = s.whole(asks(&url, &id), json!([])).await;
    let run = format!("/api/v1/bots/{bot}/flows/read/run");
    let problems = s.get(&format!("/api/bots/{bot}/problems")).await.to_string();
    assert!(problems.contains("\\\"museum_drive\\\" isn't signed in to yet"), "{problems}");
    assert!(s.get("/api/languages").await["secrets"].to_string().contains(&id));

    // Nobody gets in with a made-up state, and one is good for one time only.
    assert_eq!(s.http.get(format!("{}/signin/back?code=x&state=y", s.url)).send().await.unwrap().status(), 400);
    let (state, status, page) = agree(&s, &o, &id).await;
    assert_eq!(status, 200, "{page}");
    assert!(page.contains("Signed in to Museum drive") && !page.contains("token-number"), "{page}");
    assert_eq!(s.http.get(format!("{}/signin/back?code=x&state={state}", s.url)).send().await.unwrap().status(), 400);
    let list = s.get("/api/signins").await;
    assert_eq!((&list["list"][&id]["state"], &list["list"][&id]["renews"], &list["list"][&id]["scopes"]), (&json!("ok"), &json!(true), &json!("read write")), "{list}");
    assert!(!list.to_string().contains("token-number") && !s.get("/api/settings").await.to_string().contains("hidden-secret"));
    assert_eq!(s.get(&format!("/api/bots/{bot}/problems")).await, json!([]));

    // The flow works with it, and nobody can read it in the run.
    let r = s.post(&run, json!({})).await;
    assert_eq!((&r["state"], &r["output"]), (&json!("done"), &json!(3)), "{r}");
    let seen = s.get(&format!("/api/bots/{bot}/runs/{}", r["run"].as_str().unwrap())).await.to_string();
    assert!(seen.contains("•••") && !seen.contains("token-number"), "{seen}");

    // The service forgets it before its time: a new one is fetched, and the request goes out again.
    o.lock().unwrap().token = "something else".into();
    o.lock().unwrap().lasts = 1;
    assert_eq!(s.post(&run, json!({})).await["output"], 3);
    let asked = |n: usize, key: &str| o.lock().unwrap().asked[n][key].clone();
    assert_eq!((asked(1, "grant_type").as_str(), asked(1, "refresh_token").as_str()), ("refresh_token", "refresh-1"));
    // One that has run out is renewed before it is used, with the newest renewal key.
    tokio::time::sleep(Duration::from_millis(2100)).await;
    o.lock().unwrap().lasts = 3600;
    assert_eq!(s.post(&run, json!({})).await["output"], 3);
    assert_eq!(asked(2, "refresh_token"), "refresh-2");
    // Ten at once need one renewal, not ten.
    o.lock().unwrap().token = "something else".into();
    let all = futures_util::future::join_all((0..10).map(|_| s.post(&run, json!({})))).await;
    assert!(all.iter().all(|r| r["output"] == 3) && o.lock().unwrap().given == 4, "{all:?}");
    // When the service has had enough of it, someone has to sign in again, and the author hears of it.
    o.lock().unwrap().token = "something else".into();
    o.lock().unwrap().refuses = true;
    assert_eq!(s.post(&run, json!({})).await["state"], "failed");
    let now = s.get("/api/signins").await["list"][&id].clone();
    assert!(now["state"] == "again" && now["problem"].as_str().unwrap().contains("expired or revoked"), "{now}");
    assert!(s.get(&format!("/api/bots/{bot}/problems")).await.to_string().contains("signed in to again"));
    o.lock().unwrap().refuses = false;
    assert_eq!(agree(&s, &o, &id).await.1, 200);
    assert_eq!(s.post(&run, json!({})).await["output"], 3);

    // A service that refuses every token has another reason, and isn't asked for one after the other.
    let before = o.lock().unwrap().given;
    o.lock().unwrap().shut = true;
    for _ in 0..3 {
        s.post(&run, json!({})).await;
    }
    assert_eq!(o.lock().unwrap().given, before + 1);
    o.lock().unwrap().shut = false;
    assert_eq!(s.post(&run, json!({})).await["output"], 3);

    // Whoever says no changes nothing, and another service can't answer for this one.
    let back = |more: &str| {
        let (s, more, id) = (&s, more.to_string(), id.clone());
        async move {
            let url = s.post(&format!("/api/signins/{id}"), json!({})).await["url"].as_str().unwrap().to_string();
            let state = reqwest::Url::parse(&url).unwrap().query_pairs().find(|q| q.0 == "state").unwrap().1.into_owned();
            // A person whose browser can't open the page pastes its address.
            s.send("PUT", &format!("/api/signins/{id}"), Some(json!({ "address": format!("http://localhost/signin/back?state={state}&{more}") }))).await
        }
    };
    let (status, e) = back("error=access_denied").await;
    assert!(status == 400 && e["error"].as_str().unwrap().contains("Nothing was allowed"), "{e}");
    let (status, e) = back("code=1&iss=https://evil.example").await;
    assert!(status == 400 && e["error"].as_str().unwrap().contains("Another service"), "{e}");
    assert_eq!(s.get("/api/signins").await["list"][&id]["state"], "ok");

    // Another client needs another token, and signing out ends it all.
    s.ok("DELETE", &format!("/api/signins/{id}"), None).await;
    assert_eq!(s.get("/api/signins").await["list"][&id]["state"], "none");
    assert_eq!(s.post(&run, json!({})).await["state"], "failed");
    // A key can't take its name.
    let (status, _) = s.send("PUT", "/api/settings", Some(json!({ "secrets": { "museum_drive": "x" } }))).await;
    assert_eq!(status, 400);
}

#[tokio::test(flavor = "multi_thread")]
async fn programs_sign_in_by_themselves() {
    let s = Server::start(|_| {}).await;
    let (url, o) = office().await;
    let values = json!({ "token": format!("{url}/token"), "client": "prog", "secret": "wrong", "send": "header" });
    let id = s.connect("oauth2-program", values.clone()).await;
    let bot = s.whole(asks(&url, &id), json!([])).await;
    let run = format!("/api/v1/bots/{bot}/flows/read/run");
    let (status, e) = s.send("POST", &format!("/api/signins/{id}"), Some(json!({}))).await;
    assert!(status == 400 && e["error"].as_str().unwrap().contains("said:"), "{e}");
    let mut right = values;
    right["secret"] = "s3cret".into();
    s.post("/api/connections", json!({ "id": id, "api": "oauth2-program", "name": "Prog", "enabled": true, "values": right })).await;
    // Without anyone pressing anything, the first run gets a token, and later ones share it.
    assert_eq!(s.post(&run, json!({})).await["output"], 3);
    assert_eq!(s.post(&run, json!({})).await["output"], 3);
    assert_eq!(o.lock().unwrap().given, 1);
    assert_eq!(s.post(&format!("/api/signins/{id}"), json!({})).await["done"], true);
    // Switched off, it is gone.
    let saved = json!({ "id": id, "api": "oauth2-program", "name": "Prog", "enabled": false, "values": { "token": format!("{url}/token"), "client": "prog", "secret": "s3cret", "send": "header" } });
    s.post("/api/connections", saved).await;
    assert!(s.get(&format!("/api/bots/{bot}/problems")).await.to_string().contains("no sign-in named"));
}

/// An MCP server that only lets people in who signed in at its own office.
async fn guarded() -> (String, Shared) {
    let o: Shared = Arc::new(Mutex::new(Office { lasts: 3600, ..Default::default() }));
    let at = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", at.local_addr().unwrap());
    let (u1, u2, u3) = (url.clone(), url.clone(), url.clone());
    let mcp = move |State(o): State<Shared>, head: HeaderMap, Json(m): Json<Value>| async move {
        if !allowed(&o, &head) {
            let who = format!("Bearer error=\"invalid_token\", resource_metadata=\"{u1}/.well-known/oauth-protected-resource/mcp\", scope=\"shows:read\"");
            return (StatusCode::UNAUTHORIZED, [("www-authenticate", who)], "").into_response();
        }
        let result = match m["method"].as_str().unwrap_or("") {
            "server/discover" => {
                json!({ "resultType": "complete", "supportedVersions": ["2026-07-28"], "capabilities": { "tools": {} }, "serverInfo": { "name": "guarded", "version": "1" } })
            }
            "tools/list" => {
                json!({ "resultType": "complete", "tools": [{ "name": "shows", "description": "What is on", "inputSchema": { "type": "object", "properties": {} } }] })
            }
            _ => json!({ "resultType": "complete", "content": [{ "type": "text", "text": "Night sky" }] }),
        };
        Json(json!({ "jsonrpc": "2.0", "id": m["id"], "result": result })).into_response()
    };
    let register = |State(o): State<Shared>, Json(b): Json<Value>| async move {
        o.lock().unwrap().asked.push(HashMap::from([("registered".to_string(), b.to_string())]));
        (StatusCode::CREATED, Json(json!({ "client_id": "made-for-you", "token_endpoint_auth_method": "none", "redirect_uris": b["redirect_uris"] })))
    };
    let app = Router::new()
        .route("/mcp", post(mcp))
        .route("/tenant/token", post(token))
        .route("/tenant/register", post(register))
        .route("/.well-known/oauth-protected-resource/mcp", get(move || async move { Json(json!({ "resource": format!("{u2}/mcp"), "authorization_servers": [format!("{u2}/tenant")] })) }))
        .route(
            "/.well-known/oauth-authorization-server/tenant",
            get(move || async move {
                Json(json!({ "issuer": format!("{u3}/tenant"), "authorization_endpoint": format!("{u3}/tenant/authorize"), "token_endpoint": format!("{u3}/tenant/token"), "registration_endpoint": format!("{u3}/tenant/register"),
                    "code_challenge_methods_supported": ["S256"], "token_endpoint_auth_methods_supported": ["none", "client_secret_post"], "scopes_supported": ["shows:read", "offline_access"] }))
            }),
        )
        .with_state(o.clone());
    tokio::spawn(async move { axum::serve(at, app).await });
    (url, o)
}

#[tokio::test(flavor = "multi_thread")]
async fn mcp_servers_that_want_a_sign_in() {
    let s = Server::start(|_| {}).await;
    let (url, o) = guarded().await;
    let server = json!({ "id": "", "api": "mcp-http", "name": "Shows", "enabled": true, "values": { "url": format!("{url}/mcp"), "key": "" } });
    let (status, e) = s.send("POST", "/api/connections/test", Some(json!({ "connection": server }))).await;
    assert!(!status.is_success() && e["error"].as_str().unwrap().contains("sign in"), "{e}");
    // It says itself where to sign in, and lets us register.
    let found = s.post("/api/signins/find", json!({ "url": format!("{url}/mcp") })).await;
    assert_eq!((&found["values"]["client"], &found["values"]["scopes"], &found["note"]), (&json!("made-for-you"), &json!("shows:read"), &json!("")), "{found}");
    assert_eq!(found["values"]["resource"], format!("{url}/mcp"));
    assert!(o.lock().unwrap().asked[0]["registered"].contains("/signin/back"));
    let made = json!({ "id": "", "api": found["api"], "name": "Shows", "enabled": true, "values": found["values"] });
    let id = s.post("/api/connections", made).await["id"].as_str().unwrap().to_string();
    assert_eq!(agree(&s, &o, &id).await.1, 200);
    // The connection only has the sign-in's name.
    let mut server = server;
    server["values"]["key"] = format!("{{{{secret.{id}}}}}").into();
    let said = s.post("/api/connections/test", json!({ "connection": server })).await;
    assert!(said["text"].as_str().unwrap().contains("1 tool"), "{said}");
    let conn = s.post("/api/connections", server).await["id"].as_str().unwrap().to_string();
    assert!(s.get("/api/settings").await["settings"]["connections"].to_string().contains("{{secret.shows}}"), "a name isn't a secret");
    assert_eq!(s.post("/api/tools/read", json!({ "server": conn })).await["tools"][0]["id"], "shows");
    // Its tokens are renewed here as well.
    o.lock().unwrap().token = "something else".into();
    assert_eq!(s.post("/api/tools/read", json!({ "server": conn })).await["tools"][0]["id"], "shows");
    assert_eq!(o.lock().unwrap().asked.last().unwrap()["resource"], format!("{url}/mcp"));
    // A server that lets everyone in has nothing to sign in to.
    let (open, _) = fake(|_, _| json!({})).await;
    let (status, e) = s.send("POST", "/api/signins/find", Some(json!({ "url": open }))).await;
    assert!(status == 400 && !e.is_null(), "{e}");
}

/// Lines in, lines out: enough of a mail server to see how someone signs in.
async fn mail_server(answer: impl Fn(&str) -> Option<String> + Clone + Send + 'static, hello: &'static str) -> u16 {
    let at = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = at.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((line, _)) = at.accept().await {
            let answer = answer.clone();
            tokio::spawn(async move {
                let mut line = BufReader::new(line);
                let _ = line.get_mut().write_all(hello.as_bytes()).await;
                let mut said = String::new();
                while line.read_line(&mut said).await.is_ok_and(|n| n > 0) {
                    let Some(out) = answer(said.trim_end()) else { return };
                    let _ = line.get_mut().write_all(out.as_bytes()).await;
                    said.clear();
                }
            });
        }
    });
    port
}

#[tokio::test(flavor = "multi_thread")]
async fn mail_with_a_sign_in() {
    let s = Server::start(|_| {}).await;
    let (url, _) = office().await;
    let id = s.connect("oauth2-program", json!({ "token": format!("{url}/token"), "client": "prog", "secret": "s3cret", "send": "header" })).await;
    let good = BASE64_STANDARD.encode("user=info@example.org\u{1}auth=Bearer token-number-1\u{1}\u{1}");
    let right = good.clone();
    let imap = mail_server(
        move |said| {
            let (tag, rest) = said.split_once(' ').unwrap_or(("", said));
            Some(match rest {
                _ if said.is_empty() => "a1 NO Invalid credentials\r\n".into(),
                r if r == format!("AUTHENTICATE XOAUTH2 {right}") => format!("{tag} OK in\r\n"),
                r if r.starts_with("AUTHENTICATE") => "+ eyJzdGF0dXMiOiI0MDEifQ==\r\n".into(),
                r if r.starts_with("SELECT") => format!("* OK [UIDVALIDITY 7] ok\r\n{tag} OK\r\n"),
                r if r.starts_with("UID SEARCH") => format!("* SEARCH 4 5\r\n{tag} OK\r\n"),
                _ => format!("{tag} OK\r\n"),
            })
        },
        "* OK hello\r\n",
    )
    .await;
    let mailbox = |user: &str, key: &str| json!({ "connection": { "id": "", "api": "imap", "name": "Box", "enabled": true, "values": { "host": "127.0.0.1", "port": imap.to_string(), "tls": "off", "login": "token", "user": user, "password": key } } });
    let said = s.post("/api/connections/test", mailbox("info@example.org", &format!("{{{{secret.{id}}}}}"))).await;
    assert_eq!(said["text"], "Connected. 2 unread.");
    let (status, e) = s.send("POST", "/api/connections/test", Some(mailbox("someone@example.org", "nonsense"))).await;
    assert!(!status.is_success() && e["error"].as_str().unwrap().contains("Invalid credentials"), "{e}");

    let smtp = mail_server(
        move |said| {
            Some(match said {
                s if s.starts_with("EHLO") => "250-here\r\n250-AUTH LOGIN PLAIN XOAUTH2\r\n250 SIZE 1000000\r\n".into(),
                s if s == format!("AUTH XOAUTH2 {good}") => "235 in\r\n".into(),
                s if s.starts_with("AUTH") => "535 no\r\n".into(),
                "QUIT" => "221 bye\r\n".into(),
                _ => "250 ok\r\n".into(),
            })
        },
        "220 hello\r\n",
    )
    .await;
    let sender = |key: String| json!({ "connection": { "id": "", "api": "smtp", "name": "Out", "enabled": true, "values": { "host": "127.0.0.1", "port": smtp.to_string(), "security": "none", "login": "token", "user": "info@example.org", "password": key, "from": "info@example.org" } } });
    assert_eq!(s.post("/api/connections/test", sender(format!("{{{{secret.{id}}}}}"))).await["text"], "Connected");
    assert!(!s.send("POST", "/api/connections/test", Some(sender("nonsense".into()))).await.0.is_success());
}
