//! Speech and voice models: the catalogue, downloads, imports and what is installed.
//!
//! Each installed model is a folder in the models folder with an `openbot.json` that says what it is.

use crate::app::App;
use crate::error::{Error, Result};
use crate::storage::write_atomic;
use bzip2::read::BzDecoder;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const CATALOG: &str = include_str!("../catalog.json");

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Model {
    pub id: String,
    /// stt, tts, denoise or meaning
    pub kind: String,
    pub engine: String,
    pub name: String,
    pub about: String,
    pub languages: Vec<String>,
    pub size: u64,
    pub license: String,
    pub url: String,
    /// Other places that have it, for the day the first one doesn't.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<String>,
    /// Speaker numbers and their names.
    pub speakers: BTreeMap<String, String>,
    /// The voice only reads letters, so numbers must be written out for it.
    pub spell_numbers: bool,
    /// The voice learned plain letters, with their accents as marks of their own.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub plain_letters: bool,
    /// The speaker each language starts with, for voices that know several.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub first: BTreeMap<String, String>,
    /// Related languages in the same letters, which this voice reads with an accent.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stands_in: Vec<String>,
}

/// Which voices can stand in for languages that have none of their own.
fn relatives(lang: &str) -> Vec<String> {
    let list: &[&str] = match lang {
        "hi" => &["bho", "mai", "doi", "hne", "raj", "sa", "brx", "ne"],
        "mr" => &["kok"],
        "bn" => &["as", "mni"],
        "kn" => &["tcy"],
        "ur" => &["ks", "sd"],
        "id" => &["ms", "jv", "su"],
        "hr" => &["bs", "sr"],
        "zh" => &["zh-Hant"],
        "es" => &["gl"],
        "fr" => &["ht"],
        _ => &[],
    };
    list.iter().map(|s| s.to_string()).collect()
}

/// What a voice package says about itself.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Manifest {
    kind: String,
    engine: String,
    name: String,
    language: String,
    speakers: BTreeMap<String, String>,
    spell_numbers: bool,
    license: String,
}

pub fn catalog() -> Vec<Model> {
    let mut all: Vec<Model> = serde_json::from_str(CATALOG).expect("model catalogue");
    all.iter_mut().filter(|m| m.kind == "tts").for_each(lend);
    all
}

fn lend(m: &mut Model) {
    if let [lang] = &m.languages[..] {
        m.stands_in = relatives(lang);
    }
}

pub fn installed(dir: &Path) -> Vec<Model> {
    let mut out: Vec<Model> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let mut m: Model = serde_json::from_slice(&fs::read(e.path().join("openbot.json")).ok()?).ok()?;
            m.id = e.file_name().into_string().ok()?;
            lend(&mut m);
            Some(m)
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub fn list(app: &App) -> Value {
    let have = installed(&app.models_dir());
    let catalog: Vec<Value> = catalog()
        .into_iter()
        .map(|m| {
            let installed = have.iter().any(|h| h.id == m.id);
            let mut v = json!(m);
            v["installed"] = installed.into();
            v
        })
        .collect();
    let extra: Vec<&Model> = have.iter().filter(|h| !catalog.iter().any(|c| c["id"] == h.id)).collect();
    json!({ "catalog": catalog, "own": extra, "installed": have })
}

/// Downloads a catalogue model, from its usual address or another one the user gave.
pub fn download(app: &App, id: &str, url: Option<String>) -> Result<()> {
    let mut model = catalog().into_iter().find(|m| m.id == id).ok_or_else(|| Error::missing("That model"))?;
    if let Some(url) = url.filter(|u| !u.trim().is_empty()) {
        model.url = url.trim().into();
        model.also.clear();
    }
    let mut job = app.start_job(&format!("model-{id}"), "model", &model.name)?;
    let app = app.clone();
    tokio::spawn(async move {
        let result = fetch(&app, &model, &mut job).await;
        if let Err(e) = &result {
            tracing::warn!("model {}: {e}", model.id);
        }
        app.engines.forget();
        app.meaning.forget();
        job.finish(&result);
        app.tell(json!({ "t": "models" }));
    });
    Ok(())
}

pub async fn fetch(app: &App, model: &Model, job: &mut crate::app::JobHandle) -> Result<()> {
    let mut first = fetch_from(app, model, &model.url, job).await;
    for other in &model.also {
        match &first {
            Err(e) if job.going() => tracing::info!("model {}: {e} Trying {other}", model.id),
            _ => break,
        }
        // What went wrong at the usual place says more than what a spare one answers.
        if fetch_from(app, model, other, job).await.is_ok() {
            let _ = fs::remove_file(app.models_dir().join(format!("{}.part", model.id)));
            first = Ok(());
        }
    }
    first
}

async fn fetch_from(app: &App, model: &Model, url: &str, job: &mut crate::app::JobHandle) -> Result<()> {
    let dir = app.models_dir();
    fs::create_dir_all(&dir)?;
    let place = if url == model.url { String::new() } else { format!(".{}", model.also.iter().position(|u| u == url).unwrap_or(0) + 2) };
    let part = dir.join(format!("{}{place}.part", model.id));
    let url = reqwest::Url::parse(url).map_err(|_| Error::bad("The download address isn't valid."))?;
    let client = reqwest::Client::builder().connect_timeout(std::time::Duration::from_secs(15)).build().map_err(|e| Error::bad(e.to_string()))?;
    // Carry on where an earlier attempt stopped.
    let have = fs::metadata(&part).map_or(0, |m| m.len());
    let mut req = client.get(url.clone());
    if have > 0 {
        req = req.header("Range", format!("bytes={have}-"));
    }
    let res = req.send().await.map_err(|e| Error::bad(format!("The download couldn't start: {e}")))?;
    if res.status() == 404 {
        return Err(Error::bad("This download isn't there. Check the address, or import the file instead."));
    }
    let resuming = res.status() == 206;
    if !resuming && !res.status().is_success() && res.status() != 416 {
        return Err(Error::bad(format!("The download server answered {}.", res.status())));
    }
    if res.status() != 416 {
        let mut done = if resuming { have } else { 0 };
        let total = done + res.content_length().unwrap_or(model.size);
        if crate::storage::free(&dir) < total * 5 / 2 {
            return Err(Error::bad("There isn't enough free space in the models folder."));
        }
        let mut file = fs::OpenOptions::new().create(true).append(resuming).write(true).truncate(!resuming).open(&part)?;
        let mut body = res.bytes_stream();
        while let Some(bytes) = body.next().await {
            let bytes = bytes.map_err(|e| Error::bad(format!("The download was interrupted ({e}). Start it again to continue.")))?;
            file.write_all(&bytes)?;
            done += bytes.len() as u64;
            if !job.progress(done, total) {
                return Err(Error::bad("Cancelled."));
            }
        }
        file.sync_all()?;
    }
    let name = url.path().rsplit('/').next().unwrap_or("").to_string();
    let (model, part2) = (model.clone(), part.clone());
    tokio::task::spawn_blocking(move || install(&dir, model, &part2, &name)).await??;
    fs::remove_file(part)?;
    Ok(())
}

/// Installs a model from a file on this computer.
/// `lang` names the language of a voice that doesn't say so itself.
pub fn import(dir: &Path, path: &Path, lang: &str) -> Result<Model> {
    let mut name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
    // Browsers call a second download "voice (1).tar.bz2".
    if let Some((stem, n, ext)) = name.split_once(" (").and_then(|(s, r)| r.split_once(')').map(|(n, e)| (s, n, e))) {
        if n.chars().all(|c| c.is_ascii_digit()) {
            name = format!("{stem}{ext}");
        }
    }
    let id: String = name
        .trim_end_matches(".tar.bz2")
        .trim_end_matches(".tar.gz")
        .trim_end_matches(".tgz")
        .trim_end_matches(".onnx")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c.to_ascii_lowercase() } else { '-' })
        .collect();
    // A file for a catalogue entry becomes that entry.
    let model = catalog().into_iter().find(|m| m.also.iter().chain([&m.url]).any(|u| u.ends_with(&format!("/{name}")))).unwrap_or(Model {
        id,
        name: name.clone(),
        ..Default::default()
    });
    let model = Model { languages: if lang.is_empty() { model.languages } else { vec![lang.into()] }, ..model };
    install(dir, model, path, &name)
}

fn install(dir: &Path, mut model: Model, file: &Path, name: &str) -> Result<Model> {
    let tmp = dir.join(format!("{}.new", model.id));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp)?;
    let result = (|| -> Result<()> {
        if name.ends_with(".tar.bz2") {
            unpack(BzDecoder::new(fs::File::open(file)?), &tmp)?;
        } else if name.ends_with(".tgz") || name.ends_with(".tar.gz") {
            unpack(flate2::read::GzDecoder::new(fs::File::open(file)?), &tmp)?;
        } else if name.ends_with(".zip") {
            unzip(file, &tmp)?;
        } else if name.ends_with(".onnx") {
            fs::copy(file, tmp.join("model.onnx"))?;
            // Voices on their own come with a list of letters beside them.
            for extra in ["tokens.txt", "lexicon.txt", "openbot.json"] {
                if let Some(from) = file.parent().map(|d| d.join(extra)).filter(|f| f.is_file()) {
                    fs::copy(from, tmp.join(extra))?;
                }
            }
        } else {
            return Err(Error::bad("Choose a .tar.bz2, .tgz or .zip model package, or an .onnx file with its tokens.txt beside it."));
        }
        describe(&tmp, &mut model)?;
        model.size = crate::storage::size(&tmp);
        write_atomic(&tmp.join("openbot.json"), &serde_json::to_vec_pretty(&model)?)
    })();
    if let Err(e) = result {
        let _ = fs::remove_dir_all(&tmp);
        return Err(e);
    }
    let home = dir.join(&model.id);
    let _ = fs::remove_dir_all(&home);
    fs::rename(&tmp, &home)?;
    Ok(model)
}

/// Unpacks an archive, dropping its top folder. Nothing can land outside `to`.
fn unpack(reader: impl Read, to: &Path) -> Result<()> {
    let broken = |e: std::io::Error| Error::bad(format!("The file is damaged: {e}"));
    let mut archive = tar::Archive::new(reader);
    for entry in archive.entries().map_err(broken)? {
        let mut entry = entry.map_err(broken)?;
        let path = entry.path().map_err(broken)?.into_owned();
        let inner: PathBuf = path.components().skip_while(|c| matches!(c, std::path::Component::CurDir)).skip(1).collect();
        let safe = inner.components().all(|c| matches!(c, std::path::Component::Normal(_)));
        if inner.as_os_str().is_empty() || !safe || inner.starts_with("test_wavs") {
            continue;
        }
        let target = to.join(&inner);
        if entry.header().entry_type().is_dir() {
            fs::create_dir_all(&target)?;
        } else if entry.header().entry_type().is_file() {
            if let Some(d) = target.parent() {
                fs::create_dir_all(d)?;
            }
            std::io::copy(&mut entry, &mut fs::File::create(&target)?).map_err(broken)?;
        }
    }
    Ok(())
}

/// The same for a zip file, whose files may also stand at the top.
fn unzip(file: &Path, to: &Path) -> Result<()> {
    let broken = |e: &dyn std::fmt::Display| Error::bad(format!("The file is damaged: {e}"));
    let mut zip = zip::ZipArchive::new(fs::File::open(file)?).map_err(|e| broken(&e))?;
    let names: Vec<PathBuf> = (0..zip.len()).filter_map(|i| zip.by_index(i).ok().filter(|f| f.is_file()).and_then(|f| f.enclosed_name())).collect();
    let top =
        names.first().and_then(|n| n.components().next()).filter(|t| names.iter().all(|n| n.components().count() > 1 && n.components().next() == Some(*t))).is_some();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| broken(&e))?;
        let Some(name) = entry.enclosed_name().filter(|_| entry.is_file()) else { continue };
        let inner: PathBuf = name.components().skip(usize::from(top)).collect();
        if inner.as_os_str().is_empty() || inner.starts_with("test_wavs") {
            continue;
        }
        let target = to.join(inner);
        if let Some(d) = target.parent() {
            fs::create_dir_all(d)?;
        }
        std::io::copy(&mut entry, &mut fs::File::create(target)?).map_err(|e| broken(&e))?;
    }
    Ok(())
}

/// Works out what an unpacked model is.
fn describe(dir: &Path, model: &mut Model) -> Result<()> {
    if let Ok(m) = fs::read(dir.join("openbot.json")).map(|b| serde_json::from_slice::<Manifest>(&b).unwrap_or_default()) {
        model.kind = m.kind;
        model.engine = m.engine;
        model.speakers = m.speakers;
        model.spell_numbers = m.spell_numbers;
        if !m.name.is_empty() {
            model.name = m.name;
        }
        if !m.language.is_empty() {
            model.languages = vec![m.language];
        }
        if !m.license.is_empty() {
            model.license = m.license;
        }
    }
    let onnx = onnx_file(dir)?;
    if model.kind.is_empty() {
        // Piper voices name their language: en_US-amy-low.onnx
        let stem = onnx.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
        let piper = dir.join("espeak-ng-data").is_dir();
        if dir.join("tokenizer.json").exists() {
            (model.kind, model.engine) = ("meaning".into(), "e5".into());
            model.languages = vec!["*".into()];
        } else if dir.join("tts.json").exists() && dir.join("voice.bin").exists() {
            (model.kind, model.engine) = ("tts".into(), "supertonic".into());
        } else if dir.join("voices.bin").exists() {
            (model.kind, model.engine) = ("tts".into(), "kokoro".into());
        } else if piper {
            (model.kind, model.engine) = ("tts".into(), "vits".into());
            if model.languages.is_empty() {
                model.languages = vec![stem.split(['_', '-']).next().unwrap_or("en").to_lowercase()];
            }
        } else if !model.languages.is_empty() && dir.join("tokens.txt").exists() && fs::metadata(dir.join("tokens.txt"))?.len() < 50_000 {
            // A voice that reads letters, for the language that was named with it.
            (model.kind, model.engine, model.spell_numbers) = ("tts".into(), "vits".into(), true);
        } else if dir.join("tokens.txt").exists() && fs::metadata(dir.join("tokens.txt"))?.len() > 50_000 {
            (model.kind, model.engine) = ("stt".into(), "omnilingual".into());
            model.languages = vec!["*".into()];
        } else {
            return Err(Error::bad("This doesn't look like a model OpenBot can use. For a voice, also say which language it speaks."));
        }
    }
    if model.engine == "vits" {
        piper(&onnx, model)?;
    }
    if model.kind == "meaning" {
        if !dir.join("tokenizer.json").exists() {
            return Err(Error::bad("The package has no tokenizer.json, so it can't be used."));
        }
        // These bring their letters in other files.
    } else if !["denoise"].contains(&model.kind.as_str()) && model.engine != "supertonic" && !dir.join("tokens.txt").exists() {
        return Err(Error::bad("The package has no tokens.txt, so it can't be used."));
    }
    Ok(())
}

/// What a Piper voice's own settings say: its speakers, and whether it learned letters instead of sounds.
fn piper(onnx: &Path, model: &mut Model) -> Result<()> {
    let Ok(said) = fs::read(format!("{}.json", onnx.display())) else { return Ok(()) };
    let Ok(said) = serde_json::from_slice::<Value>(&said) else { return Ok(()) };
    if model.speakers.is_empty() {
        if let Some(all) = said["speaker_id_map"].as_object().filter(|all| all.len() > 1) {
            model.speakers = all.iter().filter_map(|(name, n)| Some((n.as_u64()?.to_string(), name.clone()))).collect();
        }
    }
    if said["phoneme_type"] == "text" {
        // The packages don't mention this, so the engine would look for sounds it doesn't have.
        let id = |sign: &str| said["phoneme_id_map"][sign][0].as_u64().unwrap_or(0).to_string();
        let notes = [
            ("frontend", "characters".to_string()),
            ("add_blank", "1".into()),
            ("use_eos_bos", "1".into()),
            ("blank_id", id("_")),
            ("bos_id", id("^")),
            ("eos_id", id("$")),
        ];
        fs::OpenOptions::new().append(true).open(onnx)?.write_all(&notes.iter().flat_map(|(k, v)| note(k, v)).collect::<Vec<u8>>())?;
        (model.spell_numbers, model.plain_letters) = (true, true);
    }
    Ok(())
}

/// One entry of an ONNX file's list of notes, which may be added at its end. Later entries win.
fn note(key: &str, value: &str) -> Vec<u8> {
    let part = |tag: u8, s: &[u8]| [&[tag, s.len() as u8], s].concat();
    let entry = [part(0x0a, key.as_bytes()), part(0x12, value.as_bytes())].concat();
    part(0x72, &entry)
}

/// The model file in a folder, preferring the compact 8-bit version.
pub fn onnx_file(dir: &Path) -> Result<PathBuf> {
    let mut all: Vec<PathBuf> = fs::read_dir(dir)?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "onnx")).collect();
    all.sort_by_key(|p| !p.to_string_lossy().contains("int8"));
    all.into_iter().next().ok_or_else(|| Error::bad("The package has no .onnx model in it."))
}

pub fn remove(app: &App, id: &str) -> Result<()> {
    let known = installed(&app.models_dir()).into_iter().any(|m| m.id == id);
    if !known {
        return Err(Error::missing("That model"));
    }
    app.engines.forget();
    app.meaning.forget();
    fs::remove_dir_all(app.models_dir().join(id))?;
    Ok(())
}
