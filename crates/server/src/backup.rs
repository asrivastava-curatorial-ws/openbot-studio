//! Backups: one file with all bots, conversations, accounts and settings.

use crate::app::App;
use crate::auth::{random_id, Owner};
use crate::db::{now, Db};
use crate::error::{Error, Result};
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path as FsPath, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

const END: &str = ".openbot-backup";
const MOST: u64 = 16 << 30;

fn folder(app: &App) -> PathBuf {
    let own = app.settings().backups.folder.trim().to_string();
    if own.is_empty() {
        app.folders().projects.join("backups")
    } else {
        PathBuf::from(own)
    }
}

/// Writes a backup and returns its name.
pub fn make(app: &App, dir: &FsPath, name: &str) -> Result<PathBuf> {
    fs::create_dir_all(dir).map_err(|e| Error::bad(format!("The backup folder {} can't be used: {e}", dir.display())))?;
    let raw = dir.join(format!(".{}.db", random_id()));
    // Never over an earlier one, even within the same second.
    let free = |n: &u32| !dir.join(format!("{name}{}{END}", if *n == 1 { String::new() } else { format!("-{n}") })).exists();
    let n = (1..).find(free).unwrap_or(1);
    let name = if n == 1 { name.to_string() } else { format!("{name}-{n}") };
    let path = dir.join(format!("{name}{END}"));
    let part = dir.join(format!(".{name}.part"));
    let work = || -> Result<()> {
        app.db().copy_to(&raw)?;
        let mut zip = zip::ZipWriter::new(fs::File::create(&part)?);
        let options = zip::write::SimpleFileOptions::default().large_file(true);
        zip.start_file("backup.json", options)?;
        zip.write_all(json!({ "app": "OpenBot Studio", "version": crate::VERSION, "at": now() }).to_string().as_bytes())?;
        zip.start_file("openbot.db", options)?;
        std::io::copy(&mut fs::File::open(&raw)?, &mut zip)?;
        zip.finish()?.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // It holds passwords and conversations.
            fs::set_permissions(&part, fs::Permissions::from_mode(0o600))?;
        }
        Ok(fs::rename(&part, &path)?)
    };
    let result = work();
    let _ = fs::remove_file(&raw);
    let _ = fs::remove_file(&part);
    result.map(|()| path)
}

pub fn stamp() -> String {
    chrono::Local::now().format("openbot-%Y-%m-%d-%H%M%S").to_string()
}

fn all(dir: &FsPath) -> Vec<(String, u64, i64)> {
    let mut out: Vec<(String, u64, i64)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok().filter(|n| n.ends_with(END) && !n.starts_with('.'))?;
            let meta = e.metadata().ok()?;
            let at = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
            Some((name, meta.len(), at))
        })
        .collect();
    out.sort_by(|a, b| b.2.cmp(&a.2).then(b.0.cmp(&a.0)));
    out
}

/// Makes the regular backup when it is time, and clears away the oldest.
pub async fn when_due(app: &App) {
    let wish = app.settings().backups.clone();
    let every = match wish.every.as_str() {
        "day" => 86_400,
        "week" => 7 * 86_400,
        _ => return,
    };
    let last = app.db().kv("backup").ok().flatten().and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
    if now() - last < every - 1800 {
        return;
    }
    let work = app.clone();
    let done = tokio::task::spawn_blocking(move || -> Result<()> {
        // An empty install has nothing worth keeping.
        if work.db().get().query_row("SELECT count(*) FROM bots", [], |r| r.get::<_, i64>(0))? == 0 {
            return Ok(());
        }
        let dir = folder(&work);
        make(&work, &dir, &stamp())?;
        work.db().set_kv("backup", &now().to_string())?;
        for (name, ..) in all(&dir).into_iter().skip(wish.keep.max(1) as usize) {
            fs::remove_file(dir.join(name))?;
        }
        Ok(())
    })
    .await;
    if let Ok(Err(e)) = done {
        tracing::warn!("backup: {e}");
        app.db().log("OpenBot", "backup failed", &e.text);
    }
}

pub async fn list(State(app): State<App>, Owner(_): Owner) -> Json<Value> {
    let dir = folder(&app);
    let files: Vec<Value> = all(&dir).into_iter().map(|(name, size, at)| json!({ "name": name, "size": size, "at": at })).collect();
    Json(json!({ "folder": dir, "files": files, "settings": app.settings().backups }))
}

pub async fn create(State(app): State<App>, Owner(me): Owner) -> Result<Json<Value>> {
    let work = app.clone();
    let path = tokio::task::spawn_blocking(move || make(&work, &folder(&work), &stamp())).await??;
    app.db().set_kv("backup", &now().to_string())?;
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    app.db().log(&me.name, "made a backup", &name);
    Ok(Json(json!({ "name": name })))
}

fn chosen(app: &App, name: &str) -> Result<PathBuf> {
    let known = all(&folder(app)).into_iter().any(|f| f.0 == name);
    known.then(|| folder(app).join(name)).ok_or_else(|| Error::missing("That backup"))
}

pub async fn download(State(app): State<App>, Owner(me): Owner, Path(name): Path<String>) -> Result<Response> {
    let file = tokio::fs::File::open(chosen(&app, &name)?).await?;
    let size = file.metadata().await?.len();
    app.db().log(&me.name, "downloaded a backup", &name);
    let stream = futures_util::stream::unfold(file, |mut f| async move {
        use tokio::io::AsyncReadExt;
        let mut buf = vec![0; 256 << 10];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok(buf), f))
            }
            Err(e) => Some((Err(e), f)),
        }
    });
    let headers = [
        (header::CONTENT_TYPE, "application/zip".to_string()),
        (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
        (header::CONTENT_LENGTH, size.to_string()),
    ];
    Ok((headers, Body::from_stream(stream)).into_response())
}

pub async fn delete(State(app): State<App>, Owner(me): Owner, Path(name): Path<String>) -> Result<Json<Value>> {
    fs::remove_file(chosen(&app, &name)?)?;
    app.db().log(&me.name, "deleted a backup", &name);
    Ok(Json(json!({ "ok": true })))
}

/// Puts everything back as it was in one of the backups on this computer.
pub async fn restore(State(app): State<App>, Owner(me): Owner, Path(name): Path<String>) -> Result<Json<Value>> {
    let path = chosen(&app, &name)?;
    back(&app, &me.name, path).await?;
    Ok(Json(json!({ "ok": true })))
}

/// The same with a file from somewhere else.
pub async fn upload(State(app): State<App>, Owner(me): Owner, body: Body) -> Result<Json<Value>> {
    let dir = app.folders().projects;
    let path = dir.join(format!(".restore-{}", random_id()));
    let save = async {
        let mut file = tokio::fs::File::create(&path).await?;
        let mut parts = body.into_data_stream();
        let mut size = 0u64;
        while let Some(part) = parts.next().await {
            let part = part.map_err(|_| Error::bad("The upload was interrupted."))?;
            size += part.len() as u64;
            if size > MOST {
                return Err(Error::bad("This file is too large."));
            }
            file.write_all(&part).await?;
        }
        file.sync_all().await?;
        Ok(())
    };
    let result = match save.await {
        Ok(()) => back(&app, &me.name, path.clone()).await,
        Err(e) => Err(e),
    };
    let _ = fs::remove_file(&path);
    result?;
    Ok(Json(json!({ "ok": true })))
}

/// Takes the database out of a backup, making sure it is sound.
pub fn open(path: &FsPath, to: &FsPath) -> Result<()> {
    let bad = || Error::bad("This isn't a backup from OpenBot Studio, or it is damaged.");
    let mut zip = zip::ZipArchive::new(fs::File::open(path)?).map_err(|_| bad())?;
    let mut db = zip.by_name("openbot.db").map_err(|_| bad())?;
    if db.size() > MOST {
        return Err(bad());
    }
    let mut file = fs::File::create(to)?;
    std::io::copy(&mut db.by_ref().take(MOST), &mut file).map_err(|_| bad())?;
    file.sync_all()?;
    Db::check(to)
}

async fn back(app: &App, who: &str, path: PathBuf) -> Result<()> {
    let dir = app.folders().projects;
    let fresh = dir.join(format!(".fresh-{}.db", random_id()));
    let (from, to) = (path, fresh.clone());
    let ready = tokio::task::spawn_blocking(move || open(&from, &to)).await?;
    if let Err(e) = ready {
        let _ = fs::remove_file(&fresh);
        return Err(e);
    }
    // One last backup of how things are now, in case this was a mistake.
    let work = app.clone();
    tokio::task::spawn_blocking(move || make(&work, &folder(&work), &format!("{}-before-restoring", stamp()))).await??;
    app.moving.store(true, Ordering::Relaxed);
    app.channels.stop();
    tokio::time::sleep(Duration::from_millis(600)).await;
    let result = app.exchange_db(&fresh);
    app.moving.store(false, Ordering::Relaxed);
    let _ = fs::remove_file(&fresh);
    app.hub.forget_all();
    app.channels.sync(app).await;
    result?;
    app.db().log(who, "restored a backup", "");
    app.tell(json!({ "t": "reload" }));
    Ok(())
}
