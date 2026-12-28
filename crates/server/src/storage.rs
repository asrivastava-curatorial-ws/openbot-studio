//! Where the app keeps its files.
//!
//! Two folders, each changeable at any time:
//! * **projects** – everything made here: bots, documents, conversations, accounts (small, precious)
//! * **models** – everything downloaded: speech and voice models (large, can be downloaded again)
//!
//! A small file in the user's configuration folder remembers the choice, so the app still starts,
//! and says so, when a drive is unplugged.

use crate::error::{Error, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const PROJECTS_MARK: &str = ".openbot-projects";
const MODELS_MARK: &str = ".openbot-models";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Projects,
    Models,
}

impl Kind {
    fn mark(self) -> &'static str {
        match self {
            Kind::Projects => PROJECTS_MARK,
            Kind::Models => MODELS_MARK,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Kind::Projects => "projects",
            Kind::Models => "models",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Folders {
    pub projects: PathBuf,
    pub models: PathBuf,
    /// Where the choice is remembered. None for tests and `--data`, which never save it.
    pub config: Option<PathBuf>,
    /// Someone has confirmed the folders (or set them on the command line).
    pub chosen: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    projects: Option<PathBuf>,
    models: Option<PathBuf>,
}

fn env_dir(key: &str) -> Option<PathBuf> {
    std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn home() -> PathBuf {
    env_dir(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_else(|| PathBuf::from("."))
}

fn config_file() -> PathBuf {
    if let Some(dir) = env_dir("OPENBOT_CONFIG") {
        return dir.join("storage.json");
    }
    let dir = if cfg!(windows) {
        env_dir("APPDATA").unwrap_or_else(home).join("OpenBot Studio")
    } else if cfg!(target_os = "macos") {
        home().join("Library/Application Support/OpenBot Studio")
    } else {
        env_dir("XDG_CONFIG_HOME").unwrap_or_else(|| home().join(".config")).join("openbot-studio")
    };
    dir.join("storage.json")
}

pub fn default_root() -> PathBuf {
    if cfg!(windows) {
        env_dir("LOCALAPPDATA").unwrap_or_else(home).join("OpenBot Studio")
    } else if cfg!(target_os = "macos") {
        home().join("Library/Application Support/OpenBot Studio/data")
    } else {
        env_dir("XDG_DATA_HOME").unwrap_or_else(|| home().join(".local/share")).join("openbot-studio")
    }
}

impl Folders {
    /// The remembered folders, or the defaults. `OPENBOT_PROJECTS` and `OPENBOT_MODELS` win.
    pub fn load() -> Self {
        let config = config_file();
        let saved: Saved = fs::read(&config).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let env = (env_dir("OPENBOT_PROJECTS"), env_dir("OPENBOT_MODELS"));
        let chosen = saved.projects.is_some() || env.0.is_some();
        Self {
            projects: env.0.or(saved.projects).unwrap_or_else(|| default_root().join("projects")),
            models: env.1.or(saved.models).unwrap_or_else(|| default_root().join("models")),
            config: Some(config),
            chosen,
        }
    }

    /// Both folders under one directory, without remembering it.
    pub fn at(root: &Path) -> Self {
        Self { projects: root.join("projects"), models: root.join("models"), config: None, chosen: true }
    }

    pub fn get(&self, kind: Kind) -> &Path {
        match kind {
            Kind::Projects => &self.projects,
            Kind::Models => &self.models,
        }
    }

    pub fn save(&mut self) -> Result<()> {
        self.chosen = true;
        if let Some(file) = &self.config {
            let saved = Saved { projects: Some(self.projects.clone()), models: Some(self.models.clone()) };
            write_atomic(file, &serde_json::to_vec_pretty(&saved)?)?;
        }
        Ok(())
    }

    /// Makes a folder ready to use. A folder that was chosen before but has vanished is an unplugged
    /// drive, not a reason to start again empty.
    pub fn open(&self, kind: Kind) -> Result<()> {
        let dir = self.get(kind);
        // The default folder is simply made, even when the other one was moved.
        let default = dir == default_root().join(kind.name());
        if self.chosen && self.config.is_some() && !default && !dir.exists() {
            return Err(Error::bad(format!("The {} folder {} isn't available. Connect its drive, or choose another folder.", kind.name(), dir.display())));
        }
        prepare(dir, kind)
    }
}

/// What to do about a folder that can't be made or written to.
fn refused(dir: &Path, e: &std::io::Error) -> String {
    let mut text = format!("Can't write to {}: {e}", dir.display());
    if e.kind() == std::io::ErrorKind::PermissionDenied && cfg!(unix) {
        // The outermost folder that is missing, so that nothing of anyone else's changes hands.
        let top = dir.ancestors().filter(|a| !a.exists()).last().unwrap_or(dir).display().to_string();
        let top = if top.contains(|c: char| !(c.is_alphanumeric() || "/._-".contains(c))) { format!("'{}'", top.replace('\'', "'\\''")) } else { top };
        text += &format!("\nAllow it once, in a terminal, with: sudo mkdir -p {top} && sudo chown \"$USER\": {top}");
    }
    text
}

pub fn prepare(dir: &Path, kind: Kind) -> Result<()> {
    let fail = |e: std::io::Error| Error::bad(refused(dir, &e));
    fs::create_dir_all(dir).map_err(fail)?;
    let mark = dir.join(kind.mark());
    // Writing the marker doubles as the write test.
    fs::write(&mark, "OpenBot Studio keeps its files here.\n").map_err(fail)
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let mut f = fs::File::create(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn size(dir: &Path) -> u64 {
    files(dir).map(|list| list.iter().map(|(_, n)| n).sum()).unwrap_or(0)
}

/// Every file under a folder, relative to it, with its size.
fn files(dir: &Path) -> std::io::Result<Vec<(PathBuf, u64)>> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for entry in fs::read_dir(&d)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                todo.push(entry.path());
            } else if kind.is_file() {
                let rel = entry.path().strip_prefix(dir).expect("inside dir").to_path_buf();
                out.push((rel, entry.metadata()?.len()));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Free space where a folder is, or would be.
pub fn free(dir: &Path) -> u64 {
    let mut at = Some(dir);
    while let Some(d) = at {
        if d.exists() {
            return fs4::available_space(d).unwrap_or(0);
        }
        at = d.parent();
    }
    0
}

/// What choosing a folder would mean, shown before anything happens.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub from: PathBuf,
    pub to: PathBuf,
    pub free: u64,
    pub size: u64,
    /// The folder already holds this kind of data and can be used as it is.
    pub reuse: bool,
    pub problem: Option<String>,
}

pub fn plan(folders: &Folders, kind: Kind, to: &Path) -> Plan {
    let from = folders.get(kind).to_path_buf();
    let size = size(&from);
    let free = free(to);
    let reuse = to.join(kind.mark()).exists();
    let busy = fs::read_dir(to).map(|mut d| d.next().is_some()).unwrap_or(false);
    let problem = if !to.is_absolute() {
        Some("Choose a full path, such as /projects/OpenBot-Studio.".to_string())
    } else if to == from {
        Some("This is the current folder.".into())
    } else if to.starts_with(&from) || from.starts_with(to) {
        Some("Choose a folder that is not inside the current one, or around it.".into())
    } else if busy && !reuse {
        Some("This folder already has other files in it. Choose an empty or new folder.".into())
    } else if !reuse && free < size + (200 << 20) {
        Some("There isn't enough free space there.".into())
    } else {
        None
    };
    Plan { from, to: to.into(), free, size, reuse, problem }
}

/// Copies a folder and checks every byte before anyone relies on it. The original is left alone;
/// the caller removes it once the app has switched over.
pub fn copy(from: &Path, to: &Path, kind: Kind, mut progress: impl FnMut(u64, u64)) -> Result<()> {
    let list = files(from)?;
    let total = list.iter().map(|(_, n)| n).sum();
    let mut done = 0;
    prepare(to, kind)?;
    let result = (|| -> Result<()> {
        for (rel, _) in &list {
            let (src, dst) = (from.join(rel), to.join(rel));
            if let Some(dir) = dst.parent() {
                fs::create_dir_all(dir)?;
            }
            let (mut r, mut w) = (fs::File::open(&src)?, fs::File::create(&dst)?);
            let mut hash = Sha256::new();
            let mut buf = vec![0; 1 << 20];
            loop {
                let n = r.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hash.update(&buf[..n]);
                w.write_all(&buf[..n])?;
                done += n as u64;
                progress(done, total);
            }
            w.sync_all()?;
            drop(w);
            if hash_file(&dst)? != hash.finalize()[..] {
                return Err(Error::bad(format!("{} was not copied correctly.", rel.display())));
            }
        }
        Ok(())
    })();
    if result.is_err() {
        // Leave the target as it was found: empty.
        for (rel, _) in &list {
            let _ = fs::remove_file(to.join(rel));
        }
        let _ = fs::remove_file(to.join(kind.mark()));
        remove_empty(to);
    }
    result
}

/// The files that are complete in the new place, with their sizes. To be asked before anyone works there,
/// because from then on they change.
pub fn arrived(from: &Path, to: &Path) -> Result<Vec<(PathBuf, u64)>> {
    Ok(files(from)?.into_iter().filter(|(rel, n)| to.join(rel).metadata().is_ok_and(|m| m.len() == *n)).collect())
}

/// Removes a moved folder's files, and only those that have arrived and weren't changed since.
pub fn remove_moved(from: &Path, arrived: &[(PathBuf, u64)], kind: Kind) -> Result<()> {
    for (rel, n) in arrived {
        let old = from.join(rel);
        if old.metadata().is_ok_and(|m| m.len() == *n) {
            fs::remove_file(old)?;
        }
    }
    let _ = fs::remove_file(from.join(kind.mark()));
    remove_empty(from);
    Ok(())
}

fn remove_empty(dir: &Path) {
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                remove_empty(&e.path());
            }
        }
    }
    let _ = fs::remove_dir(dir);
}

pub fn hash_file(path: &Path) -> Result<Vec<u8>> {
    let mut f = fs::File::open(path)?;
    let mut hash = Sha256::new();
    std::io::copy(&mut f, &mut hash)?;
    Ok(hash.finalize().to_vec())
}

/// Folders inside a folder, for the chooser in the app.
pub fn browse(at: Option<&Path>) -> Result<serde_json::Value> {
    let mut places = BTreeMap::from([("Home".to_string(), home())]);
    if cfg!(windows) {
        places.extend(('A'..='Z').map(|c| PathBuf::from(format!("{c}:\\"))).filter(|p| p.exists()).map(|p| (p.display().to_string(), p)));
    } else {
        places.insert("/".into(), "/".into());
        for root in ["/mnt", "/media", "/projects", "/Volumes"] {
            if Path::new(root).is_dir() {
                places.insert(root.into(), root.into());
            }
        }
    }
    let dir = at.map_or_else(home, Path::to_path_buf);
    let read = fs::read_dir(&dir).map_err(|e| Error::bad(format!("Can't open {}: {e}", dir.display())))?;
    let mut folders: Vec<String> =
        read.flatten().filter(|e| e.path().is_dir()).filter_map(|e| e.file_name().into_string().ok()).filter(|n| !n.starts_with('.')).collect();
    folders.sort_by_key(|n| n.to_lowercase());
    Ok(serde_json::json!({
        "path": dir, "parent": dir.parent(), "folders": folders, "places": places, "free": free(&dir),
        "separator": std::path::MAIN_SEPARATOR_STR,
    }))
}

/// Writes a file that is only needed for a moment, where others can neither read it nor put theirs first.
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
    open.open(path)?.write_all(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("openbot-{name}-{}", crate::auth::random_id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn moves_with_verified_copies() {
        let root = temp("move");
        let folders = Folders::at(&root.join("old"));
        folders.open(Kind::Projects).unwrap();
        fs::create_dir_all(folders.projects.join("a/b")).unwrap();
        fs::write(folders.projects.join("a/b/data.bin"), vec![7u8; 3 << 20]).unwrap();
        let to = root.join("new place");
        let p = plan(&folders, Kind::Projects, &to);
        assert!(p.problem.is_none() && !p.reuse && p.size > 3 << 20, "{p:?}");
        let mut last = 0;
        copy(&folders.projects, &to, Kind::Projects, |done, _| last = done).unwrap();
        assert!(last >= 3 << 20);
        assert!(folders.projects.join("a/b/data.bin").exists(), "the original stays until told otherwise");
        let here = arrived(&folders.projects, &to).unwrap();
        // What is changed in the new place meanwhile doesn't keep the old file, but a change in the old one does.
        fs::write(folders.projects.join("late.txt"), "not copied").unwrap();
        fs::write(to.join("a/b/data.bin"), vec![7u8; 4 << 20]).unwrap();
        remove_moved(&folders.projects, &here, Kind::Projects).unwrap();
        assert!(!folders.projects.join("a").exists() && folders.projects.join("late.txt").exists());
        fs::remove_file(folders.projects.join("late.txt")).unwrap();
        remove_moved(&folders.projects, &here, Kind::Projects).unwrap();
        assert!(!folders.projects.exists());
        assert_eq!(fs::read(to.join("a/b/data.bin")).unwrap().len(), 4 << 20);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn refuses_unsafe_targets() {
        let root = temp("plan");
        let folders = Folders::at(&root);
        folders.open(Kind::Models).unwrap();
        let problem = |to: &Path| plan(&folders, Kind::Models, to).problem;
        assert!(problem(&folders.models).unwrap().contains("current folder"));
        assert!(problem(&folders.models.join("x")).unwrap().contains("not inside"));
        assert!(problem(Path::new("relative")).unwrap().contains("full path"));
        fs::create_dir_all(root.join("busy")).unwrap();
        fs::write(root.join("busy/photo.jpg"), "x").unwrap();
        assert!(problem(&root.join("busy")).unwrap().contains("other files"));
        // A folder this app used before is taken over as it is.
        fs::write(root.join("busy").join(MODELS_MARK), "").unwrap();
        assert!(plan(&folders, Kind::Models, &root.join("busy")).reuse);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_missing_drive_is_not_a_fresh_start() {
        let root = temp("gone");
        let mut f = Folders::at(&root.join("unplugged"));
        f.config = Some(root.join("storage.json"));
        assert!(f.open(Kind::Projects).unwrap_err().text.contains("isn't available"));
        f.chosen = false;
        f.open(Kind::Projects).unwrap();
        // Moving one folder leaves the other at its default, which is made when it's first needed.
        f.chosen = true;
        f.models = default_root().join("models");
        if !f.models.exists() {
            f.open(Kind::Models).unwrap();
            fs::remove_dir_all(&f.models).unwrap();
        }
        fs::remove_dir_all(root).unwrap();
    }
}
