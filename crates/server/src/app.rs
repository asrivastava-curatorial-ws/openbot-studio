//! Shared state: settings, database, background jobs and everything the handlers need.

use crate::api::{self, ApiDef};
use crate::auth;
use crate::db::Db;
use crate::error::{Error, Result};
use crate::settings::{Connection, Settings};
use crate::storage::{Folders, Kind};
use crate::{bots, channels, jwt, llm, mcp, meaning, runs, runtime, signin, stats, voice};
use openbot_core::Packs;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, Semaphore};

#[derive(Clone, Debug)]
pub struct Options {
    pub host: IpAddr,
    pub port: u16,
    /// Serve only the public bot pages and channels, never the studio.
    pub public_only: bool,
    /// Where such a server shows its studio all the same, away from the public.
    pub studio: Option<SocketAddr>,
    /// The address others reach it at, such as `https://bots.example.org`.
    pub address: Option<String>,
    /// Take visitors' addresses from `X-Forwarded-For`.
    pub trust_proxy: bool,
    /// Lets another OpenBot deploy bots here.
    pub deploy_token: Option<String>,
    /// Bot files to import and publish at start.
    pub import: Option<PathBuf>,
    /// Running inside the desktop app.
    pub desktop: bool,
    /// Use a model server that runs on this computer when none has been chosen.
    pub find_models: bool,
}

impl Options {
    /// The port the studio is on, if this server shows it at all.
    pub fn studio_port(&self) -> Option<u16> {
        if self.public_only {
            self.studio.map(|at| at.port())
        } else {
            Some(self.port)
        }
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            host: IpAddr::from([127, 0, 0, 1]),
            port: 7788,
            public_only: false,
            studio: None,
            address: None,
            trust_proxy: false,
            deploy_token: None,
            import: None,
            desktop: false,
            find_models: true,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub done: u64,
    pub total: u64,
    /// running, done, failed or cancelled
    pub state: String,
    pub error: String,
    #[serde(skip)]
    cancel: Arc<AtomicBool>,
}

#[derive(Clone)]
pub struct App(Arc<Inner>);

pub struct Inner {
    pub options: Options,
    pub owner_key: String,
    pub guard: auth::Guard,
    pub dummy_hash: String,
    pub http: api::Clients,
    pub rooms: bots::Rooms,
    pub hub: runtime::Hub,
    pub engines: voice::Engines,
    pub channels: channels::Manager,
    pub meaning: meaning::Meanings,
    pub metrics: stats::Metrics,
    pub keys: jwt::Keys,
    pub llm: llm::Known,
    pub mcp: mcp::Links,
    pub runs: runs::Runs,
    pub signins: signin::SignIns,
    /// Limits how many replies the model writes at once.
    pub model_slots: Semaphore,
    /// Messages for everyone in the studio, as JSON.
    pub news: broadcast::Sender<Arc<str>>,
    /// Files are being moved; requests wait.
    pub moving: AtomicBool,
    folders: RwLock<Folders>,
    db: RwLock<Arc<Db>>,
    settings: RwLock<Arc<Settings>>,
    packs: RwLock<Arc<Packs>>,
    jobs: Mutex<BTreeMap<String, Job>>,
    found_chat: tokio::sync::Mutex<Option<(Instant, Option<Connection>)>>,
}

impl Deref for App {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl App {
    pub fn open(options: Options, folders: Folders) -> Result<Self> {
        folders.open(Kind::Projects)?;
        // A missing models drive only costs voices; bots still run.
        if let Err(e) = folders.open(Kind::Models) {
            tracing::warn!("{e}");
        }
        let db = Db::open(&folders.projects.join("openbot.db"))?;
        let owner_key = owner_key(&folders)?;
        let mut settings: Settings = match db.kv("settings")? {
            Some(s) => serde_json::from_str(&s).map_err(|e| Error::bad(format!("The saved settings can't be read: {e}")))?,
            None => Settings::default(),
        };
        if let Some(at) = &options.address {
            settings.public_url = at.trim_end_matches('/').into();
        }
        let packs = packs_with(&settings);
        db.tidy(settings.keep_days)?;
        bots::upgrade_all(&db)?;
        let app = Self(Arc::new(Inner {
            options,
            owner_key,
            guard: auth::Guard::default(),
            dummy_hash: auth::dummy_hash(),
            http: api::Clients::default(),
            rooms: bots::Rooms::default(),
            hub: runtime::Hub::default(),
            engines: voice::Engines::default(),
            channels: channels::Manager::default(),
            meaning: meaning::Meanings::default(),
            metrics: stats::Metrics::default(),
            keys: jwt::Keys::default(),
            llm: llm::Known::default(),
            mcp: mcp::Links::default(),
            runs: runs::Runs::default(),
            signins: signin::SignIns::default(),
            model_slots: Semaphore::new(settings.parallel.clamp(1, 64)),
            news: broadcast::channel(1024).0,
            moving: AtomicBool::new(false),
            folders: RwLock::new(folders),
            db: RwLock::new(Arc::new(db)),
            settings: RwLock::new(Arc::new(settings)),
            packs: RwLock::new(Arc::new(packs)),
            jobs: Mutex::default(),
            found_chat: tokio::sync::Mutex::default(),
        }));
        signin::sync(&app);
        Ok(app)
    }

    pub fn db(&self) -> Arc<Db> {
        self.db.read().unwrap().clone()
    }

    pub fn folders(&self) -> Folders {
        self.folders.read().unwrap().clone()
    }

    pub fn models_dir(&self) -> PathBuf {
        self.folders.read().unwrap().models.clone()
    }

    pub fn settings(&self) -> Arc<Settings> {
        self.settings.read().unwrap().clone()
    }

    pub fn packs(&self) -> Arc<Packs> {
        self.packs.read().unwrap().clone()
    }

    /// Changes the settings, saves them, and restarts whatever depends on them.
    pub async fn change(&self, edit: impl FnOnce(&mut Settings) -> Result<()>) -> Result<Arc<Settings>> {
        let new = {
            let mut slot = self.settings.write().unwrap();
            let mut new = (**slot).clone();
            edit(&mut new)?;
            self.db().set_kv("settings", &serde_json::to_string(&new)?)?;
            *slot = Arc::new(new);
            slot.clone()
        };
        *self.packs.write().unwrap() = Arc::new(packs_with(&new));
        *self.found_chat.lock().await = None;
        signin::sync(self);
        self.engines.forget();
        self.llm.forget();
        self.runs.replan();
        self.channels.sync(self).await;
        self.tell(json!({ "t": "settings" }));
        Ok(new)
    }

    /// Points the app at moved folders.
    pub fn switch(&self, folders: Folders) -> Result<()> {
        let db = Db::open(&folders.projects.join("openbot.db"))?;
        *self.db.write().unwrap() = Arc::new(db);
        *self.folders.write().unwrap() = folders;
        self.engines.forget();
        self.meaning.forget();
        Ok(())
    }

    /// Puts another database in the place of this one. The old file is kept under another name.
    pub fn exchange_db(&self, fresh: &std::path::Path) -> Result<()> {
        let path = self.folders().projects.join("openbot.db");
        self.db().flush()?;
        let old = std::mem::replace(&mut *self.db.write().unwrap(), Arc::new(Db::placeholder()?));
        // Whoever still holds the old connection finishes first; Windows can't move an open file.
        for _ in 0..50 {
            if Arc::strong_count(&old) == 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        drop(old);
        for end in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(path.with_file_name(format!("openbot.db{end}")));
        }
        let moved = std::fs::rename(fresh, &path);
        // Whatever happened, there has to be a database again.
        let db = Db::open(&path)?;
        bots::upgrade_all(&db)?;
        let settings: Settings = db.kv("settings")?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        *self.packs.write().unwrap() = Arc::new(packs_with(&settings));
        *self.settings.write().unwrap() = Arc::new(settings);
        *self.db.write().unwrap() = Arc::new(db);
        signin::sync(self);
        self.engines.forget();
        self.meaning.forget();
        Ok(moved?)
    }

    /// An API definition: the user's edited copy, or the built-in one.
    pub fn api(&self, id: &str) -> Result<ApiDef> {
        if let Some(def) = self.settings().apis.get(id) {
            return Ok(def.clone());
        }
        api::builtin().iter().find(|d| d.id == id).cloned().ok_or_else(|| Error::missing("That API"))
    }

    pub fn apis(&self) -> Vec<Value> {
        let settings = self.settings();
        let shipped = api::builtin();
        let mut all: Vec<Value> = shipped
            .iter()
            .map(|d| match settings.apis.get(&d.id) {
                Some(own) => json!({ "def": own, "builtin": true, "edited": true }),
                None => json!({ "def": d, "builtin": true, "edited": false }),
            })
            .collect();
        let own = settings.apis.values().filter(|d| !shipped.iter().any(|s| s.id == d.id));
        all.extend(own.map(|d| json!({ "def": d, "builtin": false, "edited": false })));
        all
    }

    /// Published bots, by id.
    pub fn live_bots(&self) -> Vec<String> {
        let db = self.db();
        let db = db.get();
        let list = db.prepare("SELECT id FROM bots WHERE live > 0 ORDER BY updated DESC").and_then(|mut q| q.query_map([], |r| r.get(0))?.collect());
        list.unwrap_or_default()
    }

    /// Whether anyone beyond this computer's own window relies on the server.
    pub fn is_shared(&self) -> bool {
        let s = self.settings();
        s.lan || s.public_port != 0 || s.connections.iter().any(|c| c.enabled && self.api(&c.api).is_ok_and(|d| d.kind == "channel"))
    }

    /// The model server to use: the chosen one, or a local one that answers. `off` uses none.
    pub async fn chat_connection(&self) -> Option<Connection> {
        let settings = self.settings();
        if settings.chat == "off" {
            return None;
        }
        if let Some(c) = settings.connection(&settings.chat).filter(|c| c.enabled) {
            return Some(c.clone());
        }
        if !self.options.find_models {
            return None;
        }
        let mut found = self.found_chat.lock().await;
        if let Some((at, c)) = &*found {
            // Look again sooner when nothing was there.
            if at.elapsed() < Duration::from_secs(if c.is_some() { 300 } else { 15 }) {
                return c.clone();
            }
        }
        let mut hit = None;
        let mut places = vec![("ollama", "http://127.0.0.1:11434"), ("openai", "http://127.0.0.1:8080/v1"), ("openai", "http://127.0.0.1:1234/v1")];
        if std::path::Path::new("/.dockerenv").exists() {
            // Beside this container, or on the computer that it runs on.
            places.extend([("ollama", "http://ollama:11434"), ("ollama", "http://host.docker.internal:11434")]);
        }
        for (api, url) in places {
            let conn = Connection {
                id: "auto".into(),
                api: api.into(),
                name: "Found on this computer".into(),
                enabled: true,
                values: BTreeMap::from([("url".into(), url.into())]),
                ..Default::default()
            };
            if api::models(self, &conn).await.is_ok_and(|m| !m.is_empty()) {
                hit = Some(conn);
                break;
            }
        }
        *found = Some((Instant::now(), hit.clone()));
        hit
    }

    /// Sends a message to everyone with the studio open.
    pub fn tell(&self, message: Value) {
        let _ = self.news.send(message.to_string().into());
    }

    // ---- Jobs ----------------------------------------------------------------------------------

    pub fn jobs(&self) -> Vec<Job> {
        self.jobs.lock().unwrap().values().cloned().collect()
    }

    pub fn start_job(&self, id: &str, kind: &str, title: &str) -> Result<JobHandle> {
        let job = Job { id: id.into(), kind: kind.into(), title: title.into(), done: 0, total: 0, state: "running".into(), error: String::new(), cancel: Arc::default() };
        let mut jobs = self.jobs.lock().unwrap();
        if jobs.get(id).is_some_and(|j| j.state == "running") {
            return Err(Error::bad("That is already running."));
        }
        jobs.insert(id.into(), job.clone());
        drop(jobs);
        self.tell(json!({ "t": "job", "job": job }));
        Ok(JobHandle { app: self.clone(), job, told: Instant::now() })
    }

    pub fn cancel_job(&self, id: &str) {
        if let Some(j) = self.jobs.lock().unwrap().get(id) {
            j.cancel.store(true, Ordering::Relaxed);
        }
    }
}

pub struct JobHandle {
    app: App,
    job: Job,
    told: Instant,
}

impl JobHandle {
    /// Reports progress a few times a second. False means the user cancelled.
    pub fn progress(&mut self, done: u64, total: u64) -> bool {
        (self.job.done, self.job.total) = (done, total);
        if self.told.elapsed() > Duration::from_millis(250) {
            self.publish();
        }
        !self.job.cancel.load(Ordering::Relaxed)
    }

    /// Whether nobody has stopped it.
    pub fn going(&self) -> bool {
        !self.job.cancel.load(Ordering::Relaxed)
    }

    pub fn finish(mut self, result: &Result<()>) {
        match result {
            Ok(()) => self.job.state = "done".into(),
            Err(_) if self.job.cancel.load(Ordering::Relaxed) => self.job.state = "cancelled".into(),
            Err(e) => {
                self.job.state = "failed".into();
                self.job.error.clone_from(&e.text);
            }
        }
        self.publish();
    }

    fn publish(&mut self) {
        self.told = Instant::now();
        self.app.jobs.lock().unwrap().insert(self.job.id.clone(), self.job.clone());
        self.app.tell(json!({ "t": "job", "job": self.job }));
    }
}

fn packs_with(settings: &Settings) -> Packs {
    let mut packs = Packs::default();
    settings.languages.iter().filter(|p| !p.code.is_empty()).for_each(|p| packs.add(p.clone()));
    packs
}

fn owner_key(folders: &Folders) -> Result<String> {
    let path = folders.projects.join("owner.key");
    if let Ok(key) = std::fs::read_to_string(&path) {
        if key.trim().len() >= 32 {
            return Ok(key.trim().to_string());
        }
    }
    let key = auth::random_id() + &auth::random_id();
    std::fs::write(&path, &key)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(key)
}
