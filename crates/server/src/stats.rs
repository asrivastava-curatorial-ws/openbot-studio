//! Numbers: how much a bot is used, what visitors do in it, and the server's own health.

use crate::app::App;
use crate::auth::{identify, ClientIp, Operator, Role};
use crate::error::{Error, Result};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use rusqlite::params;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::Mutex;
use std::time::Duration;

/// Things counted during one turn, saved together. Only totals per day are kept, never who did what,
/// so they stay when the conversations themselves are forgotten.
#[derive(Default)]
pub struct Tally(BTreeMap<(&'static str, String), i64>);

impl Tally {
    pub fn add(&mut self, kind: &'static str, key: &str) {
        *self.0.entry((kind, key.chars().take(160).collect())).or_default() += 1;
    }
    pub fn more(&mut self, kind: &'static str, key: &str, n: u64) {
        if n > 0 {
            *self.0.entry((kind, key.chars().take(160).collect())).or_default() += n as i64;
        }
    }
    pub fn has(&self, kind: &str) -> bool {
        self.0.keys().any(|k| k.0 == kind)
    }
}

/// Days since 1970 on this computer's calendar.
pub fn today() -> i64 {
    let c = crate::api::clock();
    (c.unix + i64::from(c.offset_min) * 60).div_euclid(86_400)
}

pub fn hour() -> i64 {
    let c = crate::api::clock();
    (c.unix + i64::from(c.offset_min) * 60).rem_euclid(86_400) / 3600
}

pub fn save(app: &App, bot: &str, tally: &Tally) {
    let write = || -> Result<()> {
        let db = app.db();
        let mut db = db.get();
        let tx = db.transaction()?;
        {
            let mut q = tx.prepare_cached("INSERT INTO counts VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT (bot, day, kind, key) DO UPDATE SET n = n + excluded.n")?;
            for ((kind, key), n) in &tally.0 {
                q.execute(params![bot, today(), kind, key, n])?;
            }
        }
        tx.commit()?;
        Ok(())
    };
    if let Err(e) = write() {
        tracing::warn!("saving statistics: {e}");
    }
}

#[derive(Deserialize)]
pub struct Span {
    #[serde(default = "month")]
    days: i64,
}

fn month() -> i64 {
    30
}

/// Everything counted for a bot in the last days: totals by kind and key, and some kinds by day.
pub async fn report(State(app): State<App>, Operator(_): Operator, Path(bot): Path<String>, Query(q): Query<Span>) -> Result<Json<Value>> {
    crate::bots::must_exist(&app, &bot)?;
    let db = app.db();
    let db = db.get();
    let days = q.days.clamp(1, 800);
    let from = today() - days + 1;
    let mut totals: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
    let mut q = db.prepare("SELECT kind, key, sum(n) FROM counts WHERE bot = ?1 AND day >= ?2 GROUP BY kind, key")?;
    let mut rows = q.query(params![bot, from])?;
    while let Some(r) = rows.next()? {
        totals.entry(r.get(0)?).or_default().insert(r.get(1)?, r.get::<_, i64>(2)?.into());
    }
    let mut daily: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    let mut q = db.prepare(
        "SELECT kind, day, sum(n) FROM counts WHERE bot = ?1 AND day >= ?2 AND kind IN ('start', 'message', 'miss', 'handoff', 'goal', 'rating', 'run', 'tokens') GROUP BY kind, day",
    )?;
    let mut rows = q.query(params![bot, from])?;
    while let Some(r) = rows.next()? {
        let day = (r.get::<_, i64>(1)? - from).clamp(0, days - 1) as usize;
        daily.entry(r.get(0)?).or_insert_with(|| vec![0; days as usize])[day] = r.get(2)?;
    }
    // The days before, to compare with.
    let mut before: Map<String, Value> = Map::new();
    let mut q = db
        .prepare("SELECT kind, sum(n) FROM counts WHERE bot = ?1 AND day >= ?2 AND day < ?3 AND kind IN ('start', 'message', 'miss', 'handoff', 'goal', 'run', 'tokens') GROUP BY kind")?;
    let mut rows = q.query(params![bot, from - days, from])?;
    while let Some(r) = rows.next()? {
        before.insert(r.get(0)?, r.get::<_, i64>(1)?.into());
    }
    let waiting: i64 = db.query_row("SELECT count(*) FROM sessions WHERE bot = ?1 AND draft = 0 AND mode = 'human'", [&bot], |r| r.get(0))?;
    let contacts: i64 = db.query_row("SELECT count(*) FROM contacts WHERE bot = ?1", [&bot], |r| r.get(0))?;
    Ok(Json(
        json!({ "from": openbot_core::values::iso(openbot_core::expr::civil(from)), "days": days, "totals": totals, "daily": daily, "before": before, "waiting": waiting, "contacts": contacts }),
    ))
}

// ---- For monitoring systems --------------------------------------------------------------------

/// Counted since the server started.
#[derive(Default)]
pub struct Metrics {
    counts: Mutex<BTreeMap<String, u64>>,
    turns: Mutex<(u64, f64)>,
    model: Mutex<(u64, u64, f64)>,
}

impl Metrics {
    pub fn add(&self, name: &str, n: u64) {
        *self.counts.lock().unwrap().entry(name.into()).or_default() += n;
    }
    pub fn turn(&self, took: Duration) {
        let mut t = self.turns.lock().unwrap();
        t.0 += 1;
        t.1 += took.as_secs_f64();
    }
    pub fn model(&self, took: Duration, ok: bool) {
        let mut m = self.model.lock().unwrap();
        m.0 += 1;
        m.1 += u64::from(!ok);
        m.2 += took.as_secs_f64();
    }
}

/// The numbers in the form Prometheus reads. For this computer, or with an API key.
pub async fn metrics(State(app): State<App>, ClientIp(ip): ClientIp, headers: HeaderMap) -> Result<Response> {
    let local = ip.is_loopback() && !app.options.trust_proxy;
    if !local && identify(&app, &headers).is_none_or(|u| u.role < Role::Operator) {
        return Err(Error::new(StatusCode::UNAUTHORIZED, "Send an API key as a bearer token."));
    }
    let mut out = String::new();
    let mut put = |name: &str, kind: &str, help: &str, lines: Vec<(String, f64)>| {
        let _ = writeln!(out, "# HELP openbot_{name} {help}\n# TYPE openbot_{name} {kind}");
        for (labels, v) in lines {
            let _ = writeln!(out, "openbot_{name}{labels} {v}");
        }
    };
    let one = |v: f64| vec![(String::new(), v)];
    let safe = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', " ");
    put("info", "gauge", "The version that is running.", vec![(format!("{{version=\"{}\"}}", crate::VERSION), 1.0)]);
    for (name, help) in [("conversations", "Conversations started."), ("step_errors", "Steps that failed.")] {
        let n = app.metrics.counts.lock().unwrap().get(name).copied().unwrap_or(0);
        put(&format!("{name}_total"), "counter", help, one(n as f64));
    }
    let (n, secs) = *app.metrics.turns.lock().unwrap();
    put("turn_seconds_count", "counter", "Messages answered.", one(n as f64));
    put("turn_seconds_sum", "counter", "Time spent answering.", one(secs));
    let (n, failed, secs) = *app.metrics.model.lock().unwrap();
    put(
        "model_requests_total",
        "counter",
        "Replies asked of the language model.",
        vec![("{ok=\"true\"}".into(), (n - failed) as f64), ("{ok=\"false\"}".into(), failed as f64)],
    );
    put("model_seconds_sum", "counter", "Time the language model took.", one(secs));
    let (memory, watched) = app.hub.count();
    put("sessions_in_memory", "gauge", "Conversations held in memory.", one(memory as f64));
    put("sessions_connected", "gauge", "Conversations with someone looking.", one(watched as f64));
    let (bots, totals) = {
        let db = app.db();
        let db = db.get();
        let bots: i64 = db.query_row("SELECT count(*) FROM bots WHERE live > 0", [], |r| r.get(0))?;
        let mut q = db.prepare("SELECT bot, kind, sum(n) FROM counts WHERE kind IN ('start', 'message', 'miss', 'handoff', 'goal') GROUP BY bot, kind")?;
        let rows = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        (bots, rows)
    };
    put("bots_published", "gauge", "Bots that are live.", one(bots as f64));
    put(
        "bot_events_total",
        "counter",
        "What happened in each bot, ever.",
        totals.iter().map(|(b, k, n)| (format!("{{bot=\"{}\",kind=\"{k}\"}}", safe(b)), *n as f64)).collect(),
    );
    let status = app.channels.status();
    let settings = app.settings();
    let name = |id: &str| settings.connection(id).map_or_else(|| id.to_string(), |c| c.name.clone());
    put(
        "connection_up",
        "gauge",
        "Whether a channel or helper program works.",
        status.iter().map(|(id, s)| (format!("{{name=\"{}\"}}", safe(&name(id))), f64::from(s.state == "ok"))).collect(),
    );
    Ok(([(header::CONTENT_TYPE, "text/plain; version=0.0.4; charset=utf-8")], out).into_response())
}
