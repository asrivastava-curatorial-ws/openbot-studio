//! Telling other systems what happens, as signed web requests that are repeated until they arrive.

use crate::api::hmac256;
use crate::app::App;
use crate::auth::{hex, random_id, Owner};
use crate::db::now;
use crate::error::{Error, Result};
use crate::settings::Hook;
use axum::extract::{Path, State};
use axum::Json;
use openbot_core::engine::clip;
use rusqlite::params;
use serde_json::{json, Value};
use std::time::Duration;

pub const EVENTS: [&str; 8] = ["started", "message", "handoff", "ended", "goal", "miss", "rating", "run"];
/// Minutes to wait before each new attempt.
const AGAIN: [i64; 6] = [1, 5, 30, 120, 480, 1440];

fn wants(h: &Hook, event: &str, bot: &str) -> bool {
    h.enabled && (h.events.is_empty() || h.events.iter().any(|e| e == event)) && (h.bots.is_empty() || h.bots.iter().any(|b| b == bot))
}

/// Puts an event in line for every system that wants it.
pub fn tell(app: &App, event: &str, bot: &str, data: Value) {
    let settings = app.settings();
    for h in settings.hooks.iter().filter(|h| wants(h, event, bot)) {
        let body = json!({ "id": random_id(), "event": event, "bot": bot, "at": now(), "data": data }).to_string();
        let saved = app.db().get().execute("INSERT INTO deliveries (hook, at, event, body, next) VALUES (?1, ?2, ?3, ?4, ?2)", params![h.id, now(), event, body]);
        if let Err(e) = saved {
            tracing::warn!("saving a webhook: {e}");
        }
    }
}

type Due = (i64, String, String, i64);

/// Sends what is waiting. Called every second.
pub async fn send_due(app: &App) {
    if app.settings().hooks.is_empty() {
        return;
    }
    let due: Vec<Due> = {
        let db = app.db();
        let db = db.get();
        // Taken out of line while they are being sent; a crash leaves them for the next attempt.
        let sql = "UPDATE deliveries SET tries = tries + 1, next = ?1 + 120 WHERE n IN (SELECT n FROM deliveries WHERE state = 'waiting' AND next <= ?1 ORDER BY n LIMIT 8) RETURNING n, hook, body, tries";
        let found = db.prepare_cached(sql).and_then(|mut q| q.query_map([now()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect());
        found.unwrap_or_default()
    };
    for (n, hook, body, tries) in due {
        let app = app.clone();
        tokio::spawn(async move {
            let settings = app.settings();
            let result = match settings.hooks.iter().find(|h| h.id == hook) {
                Some(h) => send(&app, h, body).await,
                None => Ok("It was removed.".into()),
            };
            let (state, reply, next) = match result {
                Ok(text) => ("sent", text, 0),
                Err(e) => match AGAIN.get(tries as usize - 1) {
                    Some(minutes) => ("waiting", e.text, now() + minutes * 60),
                    None => ("failed", e.text, 0),
                },
            };
            let _ = app.db().get().execute("UPDATE deliveries SET state = ?1, reply = ?2, next = ?3 WHERE n = ?4", params![state, clip(&reply, 300), next, n]);
        });
    }
}

async fn send(app: &App, h: &Hook, body: String) -> Result<String> {
    let url = reqwest::Url::parse(&h.url).map_err(|_| Error::bad("The address isn't valid."))?;
    let at = now().to_string();
    // The time is signed too, so an old message can't be played back.
    let signature = hex(&hmac256(h.secret.as_bytes(), format!("{at}.{body}").as_bytes()));
    let req = app.http.pick(&url).post(url).timeout(Duration::from_secs(15));
    let res = req
        .header("content-type", "application/json")
        .header("x-openbot-timestamp", at)
        .header("x-openbot-signature", format!("sha256={signature}"))
        .body(body)
        .send()
        .await
        .map_err(|e| Error::bad(if e.is_timeout() { "It took too long to answer." } else { "It isn't reachable." }))?;
    let status = res.status();
    if status.is_success() {
        Ok(format!("Answered {status}"))
    } else {
        Err(Error::bad(format!("Answered {status}")))
    }
}

// ---- Handlers ----------------------------------------------------------------------------------

pub async fn save(State(app): State<App>, Owner(me): Owner, Json(mut h): Json<Hook>) -> Result<Json<Value>> {
    let url = reqwest::Url::parse(h.url.trim()).map_err(|_| Error::bad("Enter the full address, starting with https://."))?;
    if !["http", "https"].contains(&url.scheme()) {
        return Err(Error::bad("The address must start with https:// or http://."));
    }
    h.url = h.url.trim().into();
    h.events.retain(|e| EVENTS.contains(&e.as_str()));
    if h.name.trim().is_empty() {
        h.name = url.host_str().unwrap_or("Webhook").into();
    }
    if h.id.is_empty() {
        h.id = random_id()[..12].into();
    }
    if h.secret.trim().is_empty() {
        h.secret = random_id();
    }
    app.db().log(&me.name, "saved webhook", &h.name);
    let saved = h.clone();
    app.change(|s| {
        // The mark stands for "as before".
        if h.secret == crate::web::KEPT {
            h.secret = s.hooks.iter().find(|x| x.id == h.id).map(|x| x.secret.clone()).unwrap_or_else(random_id);
        }
        s.hooks.retain(|x| x.id != h.id);
        s.hooks.push(h);
        Ok(())
    })
    .await?;
    Ok(Json(json!({ "id": saved.id, "secret": saved.secret })))
}

pub async fn remove(State(app): State<App>, Owner(me): Owner, Path(id): Path<String>) -> Result<Json<Value>> {
    app.change(|s| {
        s.hooks.retain(|h| h.id != id);
        Ok(())
    })
    .await?;
    app.db().get().execute("DELETE FROM deliveries WHERE hook = ?1", [&id])?;
    app.db().log(&me.name, "removed webhook", &id);
    Ok(Json(json!({ "ok": true })))
}

/// What was sent lately, and how it went.
pub async fn deliveries(State(app): State<App>, Owner(_): Owner, Path(id): Path<String>) -> Result<Json<Value>> {
    let db = app.db();
    let db = db.get();
    let mut q = db.prepare("SELECT n, at, event, body, tries, next, state, reply FROM deliveries WHERE hook = ?1 ORDER BY n DESC LIMIT 60")?;
    let rows = q.query_map([id], |r| {
        Ok(json!({
            "n": r.get::<_, i64>(0)?, "at": r.get::<_, i64>(1)?, "event": r.get::<_, String>(2)?, "body": r.get::<_, String>(3)?,
            "tries": r.get::<_, i64>(4)?, "next": r.get::<_, i64>(5)?, "state": r.get::<_, String>(6)?, "reply": r.get::<_, String>(7)?,
        }))
    })?;
    Ok(Json(rows.collect::<rusqlite::Result<Vec<_>>>()?.into()))
}

/// Sends a sample now, and says what came back.
pub async fn test(State(app): State<App>, Owner(_): Owner, Path(id): Path<String>) -> Result<Json<Value>> {
    let settings = app.settings();
    let h = settings.hooks.iter().find(|h| h.id == id).ok_or_else(|| Error::missing("That webhook"))?;
    let body = json!({ "id": random_id(), "event": "test", "bot": "", "at": now(), "data": { "text": "Hello from OpenBot Studio" } });
    Ok(Json(json!({ "text": send(&app, h, body.to_string()).await? })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hooks_choose_their_events() {
        let mut h = Hook { enabled: true, events: vec!["goal".into()], ..Default::default() };
        assert!(wants(&h, "goal", "b") && !wants(&h, "ended", "b"));
        h.bots = vec!["other".into()];
        assert!(!wants(&h, "goal", "b"));
        h.enabled = false;
        assert!(!wants(&h, "goal", "other"));
    }
}
