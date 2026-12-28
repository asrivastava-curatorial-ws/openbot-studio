//! The database: one SQLite file in the projects folder.

use crate::error::{Error, Result};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::Serialize;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

pub struct Db(Mutex<Connection>);

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS kv (k TEXT PRIMARY KEY, v TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS users (
  id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE, role TEXT NOT NULL, hash TEXT NOT NULL DEFAULT '',
  invite TEXT NOT NULL DEFAULT '', invite_until INTEGER NOT NULL DEFAULT 0, disabled INTEGER NOT NULL DEFAULT 0,
  created INTEGER NOT NULL, seen INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS logins (token TEXT PRIMARY KEY, user TEXT NOT NULL, until INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS audit (at INTEGER NOT NULL, who TEXT NOT NULL, what TEXT NOT NULL, detail TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS audit_at ON audit (at);
CREATE TABLE IF NOT EXISTS bots (
  id TEXT PRIMARY KEY, name TEXT NOT NULL, rev INTEGER NOT NULL, doc TEXT NOT NULL, live INTEGER NOT NULL DEFAULT 0, live_rev INTEGER NOT NULL DEFAULT 0,
  updated INTEGER NOT NULL, editor TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS docs (
  id TEXT PRIMARY KEY, bot TEXT NOT NULL REFERENCES bots ON DELETE CASCADE, name TEXT NOT NULL, size INTEGER NOT NULL,
  pages INTEGER NOT NULL, added INTEGER NOT NULL, note TEXT NOT NULL DEFAULT '');
CREATE INDEX IF NOT EXISTS docs_bot ON docs (bot);
CREATE TABLE IF NOT EXISTS chunks (
  doc TEXT NOT NULL REFERENCES docs ON DELETE CASCADE, n INTEGER NOT NULL, page INTEGER, head TEXT NOT NULL,
  text TEXT NOT NULL, vec BLOB, PRIMARY KEY (doc, n)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS assets (
  bot TEXT NOT NULL REFERENCES bots ON DELETE CASCADE, id TEXT NOT NULL, mime TEXT NOT NULL, data BLOB NOT NULL,
  PRIMARY KEY (bot, id));
CREATE TABLE IF NOT EXISTS releases (
  bot TEXT NOT NULL REFERENCES bots ON DELETE CASCADE, version INTEGER NOT NULL, at INTEGER NOT NULL, who TEXT NOT NULL,
  note TEXT NOT NULL, bundle BLOB NOT NULL, PRIMARY KEY (bot, version));
CREATE TABLE IF NOT EXISTS sessions (
  id TEXT PRIMARY KEY, bot TEXT NOT NULL REFERENCES bots ON DELETE CASCADE, draft INTEGER NOT NULL, channel TEXT NOT NULL,
  peer TEXT NOT NULL DEFAULT '', name TEXT NOT NULL DEFAULT '', mode TEXT NOT NULL, state TEXT NOT NULL,
  started INTEGER NOT NULL, seen INTEGER NOT NULL, preview TEXT NOT NULL DEFAULT '');
CREATE INDEX IF NOT EXISTS sessions_seen ON sessions (seen);
CREATE INDEX IF NOT EXISTS sessions_peer ON sessions (channel, peer);
CREATE TABLE IF NOT EXISTS messages (
  n INTEGER PRIMARY KEY, session TEXT NOT NULL REFERENCES sessions ON DELETE CASCADE, at INTEGER NOT NULL,
  role TEXT NOT NULL, text TEXT NOT NULL, event TEXT NOT NULL DEFAULT '');
CREATE INDEX IF NOT EXISTS messages_session ON messages (session, n);

CREATE TABLE IF NOT EXISTS tables (
  bot TEXT NOT NULL REFERENCES bots ON DELETE CASCADE, id TEXT NOT NULL, name TEXT NOT NULL, columns TEXT NOT NULL,
  created INTEGER NOT NULL, next INTEGER NOT NULL DEFAULT 1, PRIMARY KEY (bot, id));
CREATE TABLE IF NOT EXISTS rows (
  bot TEXT NOT NULL, tbl TEXT NOT NULL, n INTEGER NOT NULL, at INTEGER NOT NULL, doc TEXT NOT NULL,
  PRIMARY KEY (bot, tbl, n), FOREIGN KEY (bot, tbl) REFERENCES tables ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS timers (
  n INTEGER PRIMARY KEY, session TEXT NOT NULL REFERENCES sessions ON DELETE CASCADE, flow TEXT NOT NULL, at INTEGER NOT NULL,
  UNIQUE (session, flow));
CREATE INDEX IF NOT EXISTS timers_at ON timers (at);
CREATE TABLE IF NOT EXISTS files (
  id TEXT PRIMARY KEY, session TEXT NOT NULL REFERENCES sessions ON DELETE CASCADE, name TEXT NOT NULL, mime TEXT NOT NULL,
  size INTEGER NOT NULL, at INTEGER NOT NULL, data BLOB NOT NULL);
CREATE INDEX IF NOT EXISTS files_session ON files (session);
CREATE TABLE IF NOT EXISTS contacts (
  id TEXT PRIMARY KEY, bot TEXT NOT NULL REFERENCES bots ON DELETE CASCADE, channel TEXT NOT NULL, peer TEXT NOT NULL,
  name TEXT NOT NULL DEFAULT '', lang TEXT NOT NULL DEFAULT '', data TEXT NOT NULL DEFAULT '{}', tags TEXT NOT NULL DEFAULT '',
  muted INTEGER NOT NULL DEFAULT 0, created INTEGER NOT NULL, seen INTEGER NOT NULL, UNIQUE (bot, channel, peer));
CREATE TABLE IF NOT EXISTS history (
  n INTEGER PRIMARY KEY, bot TEXT NOT NULL REFERENCES bots ON DELETE CASCADE, rev INTEGER NOT NULL, began INTEGER NOT NULL,
  at INTEGER NOT NULL, who TEXT NOT NULL, note TEXT NOT NULL DEFAULT '', doc BLOB NOT NULL);
CREATE INDEX IF NOT EXISTS history_bot ON history (bot, n);
CREATE TABLE IF NOT EXISTS comments (
  id TEXT PRIMARY KEY, bot TEXT NOT NULL REFERENCES bots ON DELETE CASCADE, node TEXT NOT NULL, parent TEXT NOT NULL DEFAULT '',
  at INTEGER NOT NULL, who TEXT NOT NULL, text TEXT NOT NULL, done INTEGER NOT NULL DEFAULT 0);
CREATE INDEX IF NOT EXISTS comments_bot ON comments (bot, at);
CREATE TABLE IF NOT EXISTS misses (
  n INTEGER PRIMARY KEY, bot TEXT NOT NULL REFERENCES bots ON DELETE CASCADE, kind TEXT NOT NULL, node TEXT NOT NULL,
  fold TEXT NOT NULL, text TEXT NOT NULL, lang TEXT NOT NULL, best TEXT NOT NULL, score REAL NOT NULL, answer TEXT NOT NULL DEFAULT '',
  count INTEGER NOT NULL DEFAULT 1, created INTEGER NOT NULL, at INTEGER NOT NULL, state TEXT NOT NULL DEFAULT '',
  session TEXT NOT NULL DEFAULT '', UNIQUE (bot, kind, node, fold));
CREATE TABLE IF NOT EXISTS counts (
  bot TEXT NOT NULL REFERENCES bots ON DELETE CASCADE, day INTEGER NOT NULL, kind TEXT NOT NULL, key TEXT NOT NULL,
  n INTEGER NOT NULL, PRIMARY KEY (bot, day, kind, key)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS keys (
  id TEXT PRIMARY KEY, name TEXT NOT NULL, hash TEXT NOT NULL UNIQUE, tail TEXT NOT NULL, role TEXT NOT NULL,
  readonly INTEGER NOT NULL, bots TEXT NOT NULL, created INTEGER NOT NULL, until INTEGER NOT NULL, seen INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS deliveries (
  n INTEGER PRIMARY KEY, hook TEXT NOT NULL, at INTEGER NOT NULL, event TEXT NOT NULL, body TEXT NOT NULL,
  tries INTEGER NOT NULL DEFAULT 0, next INTEGER NOT NULL, state TEXT NOT NULL DEFAULT 'waiting', reply TEXT NOT NULL DEFAULT '');
CREATE INDEX IF NOT EXISTS deliveries_next ON deliveries (state, next);
CREATE TABLE IF NOT EXISTS memory (
  src TEXT NOT NULL, dst TEXT NOT NULL, hash TEXT NOT NULL, text TEXT NOT NULL, result TEXT NOT NULL,
  fixed INTEGER NOT NULL DEFAULT 0, at INTEGER NOT NULL, PRIMARY KEY (src, dst, hash)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS vectors (hash TEXT PRIMARY KEY, vec BLOB NOT NULL, at INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS runs (
  id TEXT PRIMARY KEY, bot TEXT NOT NULL REFERENCES bots ON DELETE CASCADE, draft INTEGER NOT NULL, routine TEXT NOT NULL DEFAULT '',
  flow TEXT NOT NULL DEFAULT '', agent TEXT NOT NULL DEFAULT '', started_by TEXT NOT NULL, state TEXT NOT NULL, started INTEGER NOT NULL,
  ended INTEGER NOT NULL DEFAULT 0, error TEXT NOT NULL DEFAULT '', input TEXT NOT NULL DEFAULT '', output TEXT NOT NULL DEFAULT '',
  steps TEXT NOT NULL DEFAULT '', tokens_in INTEGER NOT NULL DEFAULT 0, tokens_out INTEGER NOT NULL DEFAULT 0, ms INTEGER NOT NULL DEFAULT 0, mail TEXT NOT NULL DEFAULT '');
CREATE INDEX IF NOT EXISTS runs_bot ON runs (bot, started);
CREATE INDEX IF NOT EXISTS runs_routine ON runs (bot, routine, started);
CREATE TABLE IF NOT EXISTS seen (
  bot TEXT NOT NULL REFERENCES bots ON DELETE CASCADE, routine TEXT NOT NULL, id TEXT NOT NULL, at INTEGER NOT NULL,
  PRIMARY KEY (bot, routine, id)) WITHOUT ROWID;
";

/// Ways into columns that older files only get below.
const INDEXES: &str = "
CREATE INDEX IF NOT EXISTS sessions_contact ON sessions (contact);
CREATE INDEX IF NOT EXISTS sessions_human ON sessions (seen) WHERE mode = 'human';
";

/// The layout this version writes, stored in the file itself.
const VERSION: i64 = 3;

/// Columns that tables from version 1 don't have yet.
const ADDED: [(&str, &str, &str); 12] = [
    ("sessions", "lang", "TEXT NOT NULL DEFAULT ''"),
    ("sessions", "contact", "TEXT NOT NULL DEFAULT ''"),
    ("sessions", "team", "TEXT NOT NULL DEFAULT ''"),
    ("sessions", "staff", "TEXT NOT NULL DEFAULT ''"),
    ("sessions", "tags", "TEXT NOT NULL DEFAULT ''"),
    ("messages", "mid", "TEXT NOT NULL DEFAULT ''"),
    ("messages", "rating", "INTEGER NOT NULL DEFAULT 0"),
    ("docs", "labels", "TEXT NOT NULL DEFAULT ''"),
    ("docs", "source", "TEXT NOT NULL DEFAULT ''"),
    ("docs", "embedder", "TEXT NOT NULL DEFAULT ''"),
    ("users", "totp", "TEXT NOT NULL DEFAULT ''"),
    ("users", "codes", "TEXT NOT NULL DEFAULT ''"),
];

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRow {
    pub id: String,
    pub bot: String,
    pub draft: bool,
    pub channel: String,
    pub peer: String,
    pub name: String,
    pub mode: String,
    pub started: i64,
    pub seen: i64,
    pub preview: String,
    pub lang: String,
    pub contact: String,
    pub team: String,
    /// The colleague who is looking after it.
    pub staff: String,
    pub tags: String,
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path).map_err(|e| Error::bad(format!("Can't open the database {}: {e}", path.display())))?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        db.pragma_update(None, "foreign_keys", true)?;
        let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > VERSION {
            return Err(Error::bad("These files were made by a newer version of OpenBot Studio. Please update the app."));
        }
        if version > 0 && version < VERSION {
            // Keep the files as they were, in case someone has to go back.
            let copy = path.with_file_name(format!("openbot-before-version-{VERSION}.db"));
            if !copy.exists() {
                db.execute("VACUUM INTO ?1", [copy.to_string_lossy()])?;
            }
        }
        db.execute_batch(SCHEMA)?;
        if version < VERSION {
            for (table, column, kind) in ADDED {
                let there: bool = db.query_row("SELECT count(*) FROM pragma_table_info(?1) WHERE name = ?2", [table, column], |r| r.get(0))?;
                if !there {
                    db.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {kind}"))?;
                }
            }
            db.pragma_update(None, "user_version", VERSION)?;
        }
        db.execute_batch(INDEXES)?;
        Ok(Self(Mutex::new(db)))
    }

    /// An empty database that holds the place while the real file is exchanged.
    pub fn placeholder() -> Result<Self> {
        Ok(Self(Mutex::new(Connection::open_in_memory()?)))
    }

    /// Whether a file is one of our databases, and one this version can open.
    pub fn check(path: &Path) -> Result<()> {
        let bad = || Error::bad("This isn't a backup from OpenBot Studio, or it is damaged.");
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|_| bad())?;
        let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0)).map_err(|_| bad())?;
        let sound: String = db.query_row("PRAGMA quick_check(1)", [], |r| r.get(0)).map_err(|_| bad())?;
        db.query_row("SELECT count(*) FROM bots", [], |_| Ok(())).map_err(|_| bad())?;
        if version > VERSION {
            return Err(Error::bad("This backup was made by a newer version of OpenBot Studio. Please update the app."));
        }
        (sound == "ok" && version > 0).then_some(()).ok_or_else(bad)
    }

    /// The connection. Statements here are short, so handlers use it directly.
    pub fn get(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Another connection to the same file, for long reading that visitors shouldn't wait for.
    pub fn aside(&self) -> Result<Connection> {
        let path = self.get().path().map(ToString::to_string).unwrap_or_default();
        let db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        Ok(db)
    }

    /// Writes a clean, complete copy.
    pub fn copy_to(&self, to: &Path) -> Result<()> {
        self.aside()?.execute("VACUUM INTO ?1", [to.to_string_lossy()])?;
        Ok(())
    }

    /// Everything on disk in the main file, so the folder can be copied.
    pub fn flush(&self) -> Result<()> {
        self.get().query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        Ok(())
    }

    pub fn kv(&self, key: &str) -> Result<Option<String>> {
        Ok(self.get().query_row("SELECT v FROM kv WHERE k = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_kv(&self, key: &str, value: &str) -> Result<()> {
        self.get().execute("INSERT INTO kv VALUES (?1, ?2) ON CONFLICT (k) DO UPDATE SET v = excluded.v", [key, value])?;
        Ok(())
    }

    pub fn log(&self, who: &str, what: &str, detail: &str) {
        let result = self.get().execute("INSERT INTO audit VALUES (?1, ?2, ?3, ?4)", params![now(), who, what, detail]);
        if let Err(e) = result {
            tracing::error!("activity log: {e}");
        }
    }

    pub fn session_row(r: &Row) -> rusqlite::Result<SessionRow> {
        Ok(SessionRow {
            id: r.get("id")?,
            bot: r.get("bot")?,
            draft: r.get("draft")?,
            channel: r.get("channel")?,
            peer: r.get("peer")?,
            name: r.get("name")?,
            mode: r.get("mode")?,
            started: r.get("started")?,
            seen: r.get("seen")?,
            preview: r.get("preview")?,
            lang: r.get("lang")?,
            contact: r.get("contact")?,
            team: r.get("team")?,
            staff: r.get("staff")?,
            tags: r.get("tags")?,
        })
    }

    /// Forgets old conversations, expired sign-ins and old activity.
    pub fn tidy(&self, keep_days: u32) -> Result<()> {
        let db = self.get();
        let cut = now() - i64::from(keep_days) * 86_400;
        // A conversation with a message still to come has to wait for it.
        db.execute("DELETE FROM sessions WHERE seen < ?1 AND id NOT IN (SELECT session FROM timers)", [if keep_days == 0 { now() - 3600 } else { cut }])?;
        db.execute("DELETE FROM sessions WHERE draft = 1 AND seen < ?1", [now() - 86_400])?;
        db.execute("DELETE FROM logins WHERE until < ?1", [now()])?;
        db.execute("DELETE FROM audit WHERE at < ?1", [now() - 400 * 86_400])?;
        db.execute("DELETE FROM deliveries WHERE at < ?1", [now() - 14 * 86_400])?;
        db.execute("DELETE FROM vectors WHERE at < ?1", [now() - 60 * 86_400])?;
        // Misunderstood questions are visitors' words, so they go with the conversations.
        db.execute("DELETE FROM misses WHERE at < ?1 AND state = ''", [cut])?;
        db.execute("DELETE FROM misses WHERE at < ?1", [now() - 400 * 86_400])?;
        // Named and published versions stay.
        db.execute("DELETE FROM history WHERE note = '' AND n NOT IN (SELECT n FROM history h WHERE h.bot = history.bot ORDER BY n DESC LIMIT 300)", [])?;
        Ok(())
    }
}
