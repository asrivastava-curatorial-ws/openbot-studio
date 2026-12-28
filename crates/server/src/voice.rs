//! Speech in and out.
//!
//! Downloaded models run inside the app. Any connection (whisper.cpp, Piper, a program, an
//! OpenAI-style server) can take their place, per language.

use crate::api::{self, Blob, Files};
use crate::app::App;
use crate::error::{Error, Result};
use crate::models::{self, Model};
use crate::settings::{Connection, Voice};
use bytes::Bytes;
use openbot_core::detect::belongs;
use openbot_core::expr::to_text;
use openbot_core::template::render;
use openbot_core::text::{mend_letters, speakable, spell_out};
use openbot_core::{Pack, Packs};
use ort::session::Session;
use ort::value::Tensor;
use serde::Serialize;
use sherpa_onnx as sherpa;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use unicode_normalization::UnicodeNormalization;

const RATE: i32 = 16_000;
const CACHE_BYTES: usize = 64 << 20;
const NO_WINDOW: u32 = 0x0800_0000;

pub fn threads() -> usize {
    std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(1, 6))
}

// ---- Audio -------------------------------------------------------------------------------------

#[derive(Clone)]
pub struct Audio {
    pub samples: Vec<f32>,
    pub rate: i32,
}

impl Audio {
    /// Reads a 16-bit or float WAV file, mixing it down to one channel.
    pub fn from_wav(bytes: &[u8]) -> Result<Self> {
        let bad = || Error::bad("Send the recording as a WAV file.");
        if bytes.len() < 44 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
            return Err(bad());
        }
        let u16_at = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
        let u32_at = |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
        let (mut at, mut format) = (12, None);
        while at + 8 <= bytes.len() {
            let len = u32_at(at + 4) as usize;
            let start = at + 8;
            match &bytes[at..at + 4] {
                b"fmt " if start + 16 <= bytes.len() => {
                    format = Some((u16_at(start), u16_at(start + 2).max(1) as usize, u32_at(start + 4), u16_at(start + 14)));
                }
                b"data" => {
                    let (kind, channels, rate, bits) = format.ok_or_else(bad)?;
                    // Streaming writers leave the length unset.
                    let data = &bytes[start..start.saturating_add(len).min(bytes.len())];
                    let flat: Vec<f32> = match (kind, bits) {
                        (1 | 0xFFFE, 16) => data.chunks_exact(2).map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0).collect(),
                        (3 | 0xFFFE, 32) => data.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect(),
                        _ => return Err(Error::bad("Use 16-bit WAV audio.")),
                    };
                    let samples = flat.chunks_exact(channels).map(|f| f.iter().sum::<f32>() / channels as f32).collect();
                    if !(4000..=192_000).contains(&rate) {
                        return Err(bad());
                    }
                    return Ok(Self { samples, rate: rate as i32 });
                }
                _ => {}
            }
            at = start.saturating_add(len).saturating_add(len % 2);
        }
        Err(bad())
    }

    pub fn to_wav(&self) -> Bytes {
        let data = self.samples.len() as u32 * 2;
        let mut out = Vec::with_capacity(44 + data as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        out.extend_from_slice(&(self.rate as u32).to_le_bytes());
        out.extend_from_slice(&(self.rate as u32 * 2).to_le_bytes());
        out.extend_from_slice(b"\x02\0\x10\0data");
        out.extend_from_slice(&data.to_le_bytes());
        for s in &self.samples {
            out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
        }
        out.into()
    }

    pub fn at(self, rate: i32) -> Self {
        if self.rate == rate {
            return self;
        }
        match sherpa::LinearResampler::create(self.rate, rate) {
            Some(r) => Self { samples: r.resample(&self.samples, true), rate },
            None => self,
        }
    }

    pub fn seconds(&self) -> f32 {
        self.samples.len() as f32 / self.rate as f32
    }

    /// Readies a recording for a recogniser: cuts the silence off both ends, because short phrases are
    /// misheard in a lot of it, and adds a faint hiss, because perfect silence and the missing treble
    /// of phone calls are unlike anything recognisers learned from.
    fn prepared(mut self) -> Self {
        let frame = (self.rate / 50).max(1) as usize;
        let levels: Vec<f32> = self.samples.chunks(frame).map(|c| (c.iter().map(|s| s * s).sum::<f32>() / c.len() as f32).sqrt()).collect();
        let loudest = levels.iter().copied().fold(0.0, f32::max);
        let bar = loudest * 0.06;
        let (Some(first), Some(last)) = (levels.iter().position(|l| *l > bar), levels.iter().rposition(|l| *l > bar)) else { return self };
        // Keep a breath on each side: soft consonants are quieter than the bar.
        let from = first.saturating_sub(6) * frame;
        let to = ((last + 10) * frame).min(self.samples.len());
        let mut seed = 1u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / 8_388_608.0 - 1.0
        };
        // Evenly spread values, so this is about 0.5% of the loudest speech.
        self.samples = self.samples[from..to].iter().map(|s| s + noise() * loudest * 0.0087).collect();
        self
    }

    fn loudness(&self) -> f32 {
        // The loudest tenth of a second, so a short word in a long recording still counts.
        let n = (self.rate / 10).max(1) as usize;
        self.samples.chunks(n).map(|c| (c.iter().map(|s| s * s).sum::<f32>() / c.len() as f32).sqrt()).fold(0.0, f32::max)
    }
}

// ---- Built-in recognition ----------------------------------------------------------------------

unsafe extern "C" {
    /// ONNX Runtime comes linked into the sherpa-onnx library.
    fn OrtGetApiBase() -> *const ort::sys::OrtApiBase;
}

pub fn runtime() -> Result<&'static ort::environment::Environment> {
    static ENV: OnceLock<std::result::Result<ort::environment::Environment, String>> = OnceLock::new();
    ENV.get_or_init(|| {
        // SAFETY: the base pointer is a static inside the linked runtime, and the table it returns for
        // our version is copied before use.
        unsafe {
            let table = ((*OrtGetApiBase()).GetApi)(ort::sys::ORT_API_VERSION);
            if table.is_null() {
                return Err("the speech runtime is too old".into());
            }
            ort::set_api(std::ptr::read(table));
        }
        ort::init().with_telemetry(false).build().map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(|e| Error::bad(e.clone()))
}

/// The writing system of a language, for languages whose file doesn't say as well.
fn script_of(pack: &Pack) -> Option<String> {
    if !pack.script.is_empty() {
        return Some(pack.script.clone());
    }
    openbot_core::detect::script(&pack.native).map(String::from)
}

/// How the model's symbols, which cover hundreds of scripts, map onto one language's script.
struct Lock {
    /// The symbol each symbol counts towards; None has no counterpart.
    to: Vec<Option<u32>>,
    own: Vec<bool>,
    letter: Vec<bool>,
}

impl Lock {
    fn new(symbols: &[String], ids: &HashMap<char, u32>, pack: &Pack, script: &str) -> Self {
        let code = pack.code.as_str();
        let indic = |u: u32| (0x0900..0x0D80).contains(&u);
        let mark = |c: char| {
            indic(c as u32)
                || matches!(c as u32, 0x300..=0x36F | 0x0D80..=0x0DFF | 0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1780..=0x17FF | 0x0610..=0x061A | 0x064B..=0x065F)
        };
        let letter: Vec<bool> = symbols.iter().map(|s| !s.starts_with('<') && s.chars().next().is_some_and(|c| c.is_alphabetic() || mark(c))).collect();
        // Where the alphabet is known, letters such as ø stay out of German. Loanwords keep a to z.
        let latin = script == "Latn" && !(pack.alphabet.is_empty() && pack.dates.is_none());
        let fits = |c: char| if latin { c.is_ascii_alphabetic() || pack.alphabet.contains(c) || matches!(c as u32, 0x300..=0x36F) } else { belongs(c, script) };
        let own: Vec<bool> = symbols.iter().zip(&letter).map(|(s, l)| *l && s.chars().all(|c| fits(c) || c == '\'')).collect();
        // Where the script begins, for scripts laid out alike.
        let lo = (0x0900..0x0D80).step_by(0x80).find(|b| char::from_u32(b + 0x15).is_some_and(|c| belongs(c, script))).unwrap_or(0);
        let to = symbols
            .iter()
            .enumerate()
            .map(|(i, s)| {
                if own[i] {
                    return Some(i as u32);
                }
                let mut chars = s.chars();
                let (c, None) = (chars.next()?, chars.next()) else { return None };
                if latin {
                    // An accent the language doesn't have: the letter below it was heard.
                    let plain = openbot_core::text::bare(s).chars().next()?;
                    return ids.get(&plain).copied().filter(|t| own[*t as usize]);
                }
                if !indic(c as u32) || !indic(lo) {
                    return None;
                }
                // Indic scripts are laid out alike in Unicode, so the same letter sits at the same offset.
                let target = match (code, c as u32 & 0x7F) {
                    ("as", 0x30) => 0x09F0,
                    ("as", 0x35) => 0x09F1,
                    // The other way round, for Bengali and Manipuri.
                    (_, _) if c as u32 == 0x09F0 => 0x09B0,
                    (_, _) if c as u32 == 0x09F1 => 0x09AC,
                    (_, offset) => lo + offset,
                };
                ids.get(&char::from_u32(target)?).copied().filter(|t| own[*t as usize])
            })
            .collect();
        Self { to, own, letter }
    }
}

struct Omni {
    session: Mutex<Session>,
    symbols: Vec<String>,
    ids: HashMap<char, u32>,
    space: usize,
    locks: Mutex<HashMap<String, Arc<Lock>>>,
}

impl Omni {
    fn load(dir: &Path) -> Result<Self> {
        let fail = |e: ort::Error| Error::bad(format!("The speech model can't be loaded: {e}"));
        let text = std::fs::read_to_string(dir.join("tokens.txt"))?;
        let symbols: Vec<String> = text.lines().map(|l| l.rsplit_once(' ').map_or(l, |x| x.0)).map(|s| if s.is_empty() { " ".into() } else { s.to_string() }).collect();
        let ids: HashMap<char, u32> = symbols
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                let mut c = s.chars();
                c.next().filter(|_| c.next().is_none()).map(|c| (c, i as u32))
            })
            .collect();
        let space = ids.get(&' ').map_or(usize::MAX, |i| *i as usize);
        let session = Session::builder(runtime()?)
            .and_then(|b| Ok(b.with_intra_threads(threads())?))
            .and_then(|mut b| b.commit_from_file(models::onnx_file(dir).map_err(|e| ort::Error::new(e.text))?))
            .map_err(fail)?;
        Ok(Self { session: Mutex::new(session), symbols, ids, space, locks: Mutex::default() })
    }

    fn lock_for(&self, pack: &Pack) -> Option<Arc<Lock>> {
        let script = script_of(pack)?;
        let mut locks = self.locks.lock().unwrap();
        let lock = locks.entry(pack.code.clone()).or_insert_with(|| Arc::new(Lock::new(&self.symbols, &self.ids, pack, &script)));
        // A script the model never learned: let it write what it can.
        lock.own.iter().any(|x| *x).then(|| lock.clone())
    }

    fn listen(&self, audio: &Audio, pack: &Pack) -> Result<String> {
        // The model takes up to 40 seconds at a time.
        let parts: Vec<String> = audio.samples.chunks(RATE as usize * 30).filter(|c| c.len() > RATE as usize / 10).map(|c| self.part(c, pack)).collect::<Result<_>>()?;
        Ok(parts.join(" ").trim().to_string())
    }

    fn part(&self, samples: &[f32], pack: &Pack) -> Result<String> {
        let fail = |e: ort::Error| Error::bad(format!("Speech recognition failed: {e}"));
        let n = samples.len() as f32;
        let mean = samples.iter().sum::<f32>() / n;
        let spread = (samples.iter().map(|s| (s - mean).powi(2)).sum::<f32>() / n + 1e-5).sqrt();
        let input: Vec<f32> = samples.iter().map(|s| (s - mean) / spread).collect();
        let tensor = Tensor::from_array(([1usize, input.len()], input)).map_err(fail)?;
        let mut session = self.session.lock().unwrap();
        let output = session.run(ort::inputs![tensor]).map_err(fail)?;
        let (shape, scores) = output[0].try_extract_tensor::<f32>().map_err(fail)?;
        let width = shape[2] as usize;
        let lock = self.lock_for(pack);
        let mut text = String::new();
        let mut last = 0;
        let mut pooled = vec![0f64; width];
        for frame in scores.chunks_exact(width) {
            let best = match &lock {
                None => (0..width).max_by(|a, b| frame[*a].total_cmp(&frame[*b])).unwrap_or(0),
                Some(lock) => self.locked(frame, lock, &mut pooled),
            };
            // Symbol 0 is the CTC blank; a symbol counts once however long it lasts.
            if best != last && best != 0 {
                if let Some(s) = self.symbols.get(best).filter(|s| !s.starts_with('<')) {
                    text.push_str(s);
                }
            }
            last = best;
        }
        Ok(mend_letters(&text).split_whitespace().collect::<Vec<_>>().join(" "))
    }

    /// Picks a frame's best symbol within one script. Probability the model gave to the same letter in
    /// another Indic script is added to ours; the rest of the letters' share is spread over our letters
    /// in proportion, so silence and spaces keep their fair weight.
    fn locked(&self, frame: &[f32], lock: &Lock, pooled: &mut [f64]) -> usize {
        let peak = frame.iter().copied().fold(f32::MIN, f32::max);
        let p = |i: usize| f64::from((frame[i] - peak).exp());
        pooled.fill(0.0);
        let (mut lost, mut own) = (0.0, 0.0);
        for i in 0..frame.len().min(lock.own.len()) {
            if lock.letter[i] {
                match lock.to[i] {
                    Some(t) => pooled[t as usize] += p(i),
                    None => lost += p(i),
                }
                if lock.own[i] {
                    own += p(i);
                }
            }
        }
        let mut best = (0, p(0));
        if self.space < frame.len() && p(self.space) > best.1 {
            best = (self.space, p(self.space));
        }
        for i in (0..frame.len().min(lock.own.len())).filter(|i| lock.own[*i]) {
            let score = pooled[i] + if own > 0.0 { lost * p(i) / own } else { 0.0 };
            if score > best.1 {
                best = (i, score);
            }
        }
        best.0
    }
}

// ---- Built-in voices ---------------------------------------------------------------------------

struct Speaker {
    tts: Mutex<sherpa::OfflineTts>,
    model: Model,
}

/// Every file of a kind in a folder, as the comma-separated list the speech library wants.
fn files(dir: &Path, fits: impl Fn(&str) -> bool) -> Option<String> {
    let mut all: Vec<String> =
        std::fs::read_dir(dir).ok()?.flatten().filter(|e| e.file_name().to_str().is_some_and(&fits)).map(|e| e.path().display().to_string()).collect();
    all.sort();
    (!all.is_empty()).then(|| all.join(","))
}

impl Speaker {
    fn load(dir: &Path, model: Model, lang: &str) -> Result<Self> {
        let path = |name: &str| Some(dir.join(name).display().to_string());
        let there = |name: &str| dir.join(name).exists().then(|| path(name)).flatten();
        let onnx = |part: &str| files(dir, |f| f.starts_with(part) && f.ends_with(".onnx")).and_then(|l| l.split(',').next().map(String::from));
        let mut config = sherpa::OfflineTtsConfig::default();
        match model.engine.as_str() {
            "kokoro" => {
                config.model.kokoro = sherpa::OfflineTtsKokoroModelConfig {
                    model: Some(models::onnx_file(dir)?.display().to_string()),
                    voices: path("voices.bin"),
                    tokens: path("tokens.txt"),
                    data_dir: there("espeak-ng-data"),
                    dict_dir: there("dict"),
                    // British English has a word list of its own; one of the two is enough.
                    lexicon: files(dir, |f| f.starts_with("lexicon") && f.ends_with(".txt") && !f.contains("gb-en")),
                    // English and Chinese come from the word lists, and other languages from eSpeak's rules.
                    lang: (!["en", "zh"].contains(&lang)).then(|| if lang == "pt" { "pt-br".into() } else { lang.to_string() }),
                    ..Default::default()
                };
            }
            "supertonic" => {
                config.model.supertonic = sherpa::OfflineTtsSupertonicModelConfig {
                    duration_predictor: onnx("duration_predictor"),
                    text_encoder: onnx("text_encoder"),
                    vector_estimator: onnx("vector_estimator"),
                    vocoder: onnx("vocoder"),
                    tts_json: path("tts.json"),
                    unicode_indexer: path("unicode_indexer.bin"),
                    voice_style: path("voice.bin"),
                };
            }
            _ => {
                config.model.vits = sherpa::OfflineTtsVitsModelConfig {
                    model: Some(models::onnx_file(dir)?.display().to_string()),
                    tokens: path("tokens.txt"),
                    data_dir: there("espeak-ng-data"),
                    dict_dir: there("dict"),
                    lexicon: there("lexicon.txt"),
                    ..Default::default()
                };
            }
        }
        // Rules that turn dates and numbers into words, where a voice brings its own.
        config.rule_fsts = files(dir, |f| f.ends_with(".fst"));
        config.rule_fars = files(dir, |f| f.ends_with(".far"));
        config.model.num_threads = threads() as i32;
        let tts = sherpa::OfflineTts::create(&config).ok_or_else(|| Error::bad(format!("The voice \"{}\" can't be loaded.", model.name)))?;
        Ok(Self { tts: Mutex::new(tts), model })
    }

    fn speak(&self, text: &str, packs: &Packs, lang: &str, voice: &Voice) -> Result<Audio> {
        let pack = packs.get(lang);
        let mut text = match (lang, self.model.languages.first().map(String::as_str)) {
            // Croatian voices read Serbian in Latin letters.
            ("sr", Some("hr")) => openbot_core::text::serbian_latin(text),
            _ => text.to_string(),
        };
        if self.model.spell_numbers {
            // A stand-in counts in its own language when the other one's numbers aren't known.
            let own = self.model.languages.first().and_then(|l| packs.find(l)).filter(|_| pack.numbers.as_ref().is_none_or(|n| n.words.is_empty()));
            text = spell_out(&text, own.unwrap_or(pack)).replace(['।', '॥', '᱾', '꯫'], ".");
        }
        if self.model.plain_letters {
            text = text.to_lowercase().nfd().collect();
        }
        let first = self.model.first.get(base(lang)).and_then(|s| s.parse().ok()).unwrap_or(0);
        let mut config = sherpa::GenerationConfig { sid: voice.voice.trim().parse().unwrap_or(first), speed: voice.speed.clamp(0.4, 2.5) as f32, ..Default::default() };
        if self.model.engine == "supertonic" {
            config.extra = Some(HashMap::from([("lang".to_string(), base(lang).into())]));
        }
        let tts = self.tts.lock().unwrap();
        let audio = tts.generate_with_config(&text, &config, None::<fn(&[f32], f32) -> bool>).ok_or_else(|| Error::bad("The voice can't say that text."))?;
        Ok(Audio { samples: audio.samples().to_vec(), rate: audio.sample_rate() })
    }
}

// ---- Choosing an engine ------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "via", rename_all = "lowercase")]
pub enum Engine {
    Model { id: String, name: String },
    Connection { id: String, name: String },
}

impl Engine {
    pub fn name(&self) -> &str {
        match self {
            Engine::Model { name, .. } | Engine::Connection { name, .. } => name,
        }
    }
}

#[derive(Default)]
pub struct Engines {
    listeners: Mutex<HashMap<String, Arc<Omni>>>,
    speakers: Mutex<HashMap<String, Arc<Speaker>>>,
    denoiser: Mutex<Option<Arc<sherpa::OfflineSpeechDenoiser>>>,
    cache: Mutex<Cache>,
}

#[derive(Default)]
struct Cache {
    map: HashMap<String, Bytes>,
    order: VecDeque<String>,
    bytes: usize,
}

impl Cache {
    fn put(&mut self, key: String, wav: Bytes) {
        self.bytes += wav.len();
        if self.map.insert(key.clone(), wav).is_none() {
            self.order.push_back(key);
        }
        while self.bytes > CACHE_BYTES {
            let Some(old) = self.order.pop_front() else { break };
            self.bytes -= self.map.remove(&old).map_or(0, |b| b.len());
        }
    }
}

impl Engines {
    /// Drops loaded models and cached speech, after settings or files change.
    pub fn forget(&self) {
        self.listeners.lock().unwrap().clear();
        self.speakers.lock().unwrap().clear();
        *self.denoiser.lock().unwrap() = None;
        *self.cache.lock().unwrap() = Cache::default();
    }
}

fn base(code: &str) -> &str {
    code.split(['-', '_']).next().unwrap_or(code)
}

/// Languages eSpeak NG has rules for.
pub fn espeaks(code: &str) -> bool {
    const KNOWN: &str = " af am ar as az ba be bg bn bpy bs ca chr cs cv cy da de el en eo es et eu fa fi fr ga gd gn gu hak haw he hi hr ht hu hy ia id io is it ja ka kk kl kn ko kok ky la lb lt lv mi mk ml mr ms mt my nb ne nl nog om or pa pap pl pt qu quc ro ru sd si sk sl sq sr sv sw ta te th tk tn tr tt ug uk ur uz vi yue zh ";
    KNOWN.contains(&format!(" {} ", base(code)))
}

/// The engine that would be used for a language: the chosen one, or the best that is available.
pub fn choose(app: &App, kind: &str, lang: &str) -> Option<Engine> {
    choose_among(app, &models::installed(&app.models_dir()), kind, lang)
}

/// The same, for asking about many languages without reading the models folder every time.
pub fn choose_among(app: &App, have: &[Model], kind: &str, lang: &str) -> Option<Engine> {
    let settings = app.settings();
    let voice = settings.voices.get(lang).or_else(|| settings.voices.get(base(lang))).cloned().unwrap_or_default();
    let wanted = if kind == "stt" { &voice.stt } else { &voice.tts };
    let by_model = |m: &Model| Engine::Model { id: m.id.clone(), name: m.name.clone() };
    if let Some(id) = wanted.strip_prefix("model:") {
        if let Some(m) = have.iter().find(|m| m.id == id) {
            return Some(by_model(m));
        }
    } else if let Some(c) = settings.connection(wanted).filter(|c| c.enabled) {
        return Some(Engine::Connection { id: c.id.clone(), name: c.name.clone() });
    }
    let names = |list: &[String]| list.iter().any(|l| l == lang || l == base(lang));
    let of = |test: &dyn Fn(&Model) -> bool| have.iter().filter(|m| m.kind == kind && test(m)).collect::<Vec<&Model>>();
    let mut fit = of(&|m| names(&m.languages));
    if fit.is_empty() {
        fit = of(&|m| m.languages.iter().any(|l| l == "*"));
    }
    if fit.is_empty() && !(kind == "tts" && espeaks(lang) && program("espeak-ng").is_some()) {
        // A related language in the same letters: a Hindi voice reads Maithili, with an accent.
        fit = of(&|m| names(&m.stands_in));
    }
    // Among recognisers, the bigger one was installed for its accuracy. Among voices, one made for
    // this language alone goes before those that speak many.
    if let Some(m) = fit.into_iter().rev().max_by_key(|m| if kind == "stt" { m.size } else { u64::from(m.languages.len() < 3) }) {
        return Some(by_model(m));
    }
    let of_kind = |c: &&Connection| c.enabled && app.api(&c.api).is_ok_and(|d| d.kind == kind);
    if let Some(c) = settings.connections.iter().find(of_kind) {
        return Some(Engine::Connection { id: c.id.clone(), name: c.name.clone() });
    }
    (kind == "tts" && espeaks(lang) && program("espeak-ng").is_some()).then(|| Engine::Connection { id: "espeak".into(), name: "eSpeak NG".into() })
}

fn connection(app: &App, id: &str) -> Result<Connection> {
    if let Some(c) = app.settings().connection(id) {
        return Ok(c.clone());
    }
    if id == "espeak" {
        return Ok(Connection { id: id.into(), api: id.into(), name: "eSpeak NG".into(), enabled: true, ..Default::default() });
    }
    Err(Error::missing("That connection"))
}

fn no_engine(app: &App, what: &str, lang: &str) -> Error {
    let name = app.packs().get(lang).name.clone();
    Error::bad(format!("There is no {what} for {name} yet. Add one in Settings, Voice and models."))
}

pub async fn listen(app: &App, lang: &str, wav: &[u8]) -> Result<String> {
    let audio = Audio::from_wav(wav)?.at(RATE);
    hear(app, lang, audio).await
}

/// Turns speech into text. Returns an empty string when nobody spoke.
pub async fn hear(app: &App, lang: &str, mut audio: Audio) -> Result<String> {
    if audio.seconds() > 120.0 {
        return Err(Error::bad("That recording is too long. Keep it under two minutes."));
    }
    if audio.seconds() < 0.15 || audio.loudness() < 0.004 {
        return Ok(String::new());
    }
    let engine = choose(app, "stt", lang).ok_or_else(|| no_engine(app, "speech recognition", lang))?;
    let packs = app.packs();
    if app.settings().denoise {
        audio = denoise(app, audio).await;
    }
    audio = audio.prepared();
    match engine {
        Engine::Model { id, .. } => {
            let (app, lang) = (app.clone(), lang.to_string());
            tokio::task::spawn_blocking(move || {
                let model = {
                    let mut map = app.engines.listeners.lock().unwrap();
                    match map.get(&id) {
                        Some(m) => m.clone(),
                        None => {
                            // One recogniser at a time: they are large.
                            map.clear();
                            let m = Arc::new(Omni::load(&app.models_dir().join(&id))?);
                            map.insert(id, m.clone());
                            m
                        }
                    }
                };
                model.listen(&audio, packs.get(&lang))
            })
            .await?
        }
        Engine::Connection { id, .. } => {
            let conn = connection(app, &id)?;
            let def = app.api(&conn.api)?;
            let mut v = api::values(app, &def, &conn).await;
            v.insert("lang".into(), base(lang).into());
            let wav = audio.to_wav();
            let text = if def.run.is_empty() {
                let call = def.call("listen")?;
                let file = Blob { name: "speech.wav".into(), mime: "audio/wav".into(), bytes: wav };
                let reply = api::call(app, call, &v, Files::from([("audio", file)])).await?;
                let error = to_text(&api::pick(call, "error", &v, "response", &reply));
                if !error.is_empty() {
                    return Err(Error::bad(error));
                }
                to_text(&api::pick(call, "text", &v, "response", &reply))
            } else {
                let out = run(&def.run, &v, Some(&wav), "").await?;
                String::from_utf8_lossy(&out).into_owned()
            };
            Ok(clean(&text))
        }
    }
}

/// Recognisers mark noise as `[MUSIC]` or `(wind)`, and Whisper invents thanks out of silence.
fn clean(text: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in text.chars() {
        match c {
            '[' | '(' | '♪' if c != '♪' => depth += 1,
            ']' | ')' => depth = (depth - 1).max(0),
            '♪' => {}
            c if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

async fn denoise(app: &App, audio: Audio) -> Audio {
    let dir = app.models_dir().join("noise");
    let app = app.clone();
    let original = audio.clone();
    let work = move || {
        let tool = {
            let mut slot = app.engines.denoiser.lock().unwrap();
            if slot.is_none() {
                let mut config = sherpa::OfflineSpeechDenoiserConfig::default();
                config.model.gtcrn.model = models::onnx_file(&dir).ok().map(|p| p.display().to_string());
                config.model.num_threads = 1;
                config.model.gtcrn.model.as_ref()?;
                *slot = sherpa::OfflineSpeechDenoiser::create(&config).map(Arc::new);
            }
            slot.clone()?
        };
        let clean = tool.run(&audio.samples, audio.rate);
        Some(Audio { samples: clean.samples, rate: clean.sample_rate }.at(RATE))
    };
    // Noisy speech is better than none, so a failure here only means it isn't cleaned.
    tokio::task::spawn_blocking(work).await.ok().flatten().unwrap_or(original)
}

/// Reads text aloud as a WAV file.
pub async fn speak(app: &App, lang: &str, text: &str) -> Result<Bytes> {
    let text = speakable(text);
    if !text.chars().any(char::is_alphanumeric) {
        return Ok(Audio { samples: vec![], rate: 22_050 }.to_wav());
    }
    let settings = app.settings();
    let voice = settings.voices.get(lang).or_else(|| settings.voices.get(base(lang))).cloned().unwrap_or_default();
    let engine = choose(app, "tts", lang).ok_or_else(|| no_engine(app, "voice", lang))?;
    let key = format!("{engine:?}|{lang}|{}|{}|{text}", voice.voice, voice.speed);
    if let Some(wav) = app.engines.cache.lock().unwrap().map.get(&key) {
        return Ok(wav.clone());
    }
    let wav = match engine {
        Engine::Model { id, .. } => {
            let (app, lang, packs) = (app.clone(), lang.to_string(), app.packs());
            tokio::task::spawn_blocking(move || -> Result<Bytes> {
                let speaker = {
                    let mut map = app.engines.speakers.lock().unwrap();
                    // One that speaks several languages is set up for each on its own.
                    let key = format!("{id}/{}", base(&lang));
                    match map.get(&key) {
                        Some(s) => s.clone(),
                        None => {
                            let model = models::installed(&app.models_dir()).into_iter().find(|m| m.id == id).ok_or_else(|| Error::missing("That voice"))?;
                            let s = Arc::new(Speaker::load(&app.models_dir().join(&id), model, base(&lang))?);
                            map.insert(key, s.clone());
                            s
                        }
                    }
                };
                Ok(speaker.speak(&text, &packs, &lang, &voice)?.to_wav())
            })
            .await??
        }
        Engine::Connection { id, .. } => {
            let conn = connection(app, &id)?;
            let def = app.api(&conn.api)?;
            let mut v = api::values(app, &def, &conn).await;
            // eSpeak NG has names of its own for a few.
            let code = if conn.api == "espeak" {
                [("zh", "cmn"), ("yue", "yue"), ("pt", "pt-br"), ("mni", "bn")].iter().find(|x| x.0 == base(lang)).map_or(base(lang), |x| x.1)
            } else {
                base(lang)
            };
            v.insert("lang".into(), code.into());
            v.insert("text".into(), text.clone().into());
            v.insert("voice".into(), voice.voice.clone().into());
            v.insert("speed".into(), openbot_core::expr::num((voice.speed * 100.0).round() / 100.0));
            let wav: Bytes = if def.run.is_empty() {
                let res = api::ok(api::send(app, api::prepare(def.call("speak")?, &v)?, Files::new()).await?).await?;
                api::limited(res, 64 << 20).await?.into()
            } else {
                run(&def.run, &v, None, &text).await?.into()
            };
            // Decode and encode again, so every client gets plain 16-bit audio.
            Audio::from_wav(&wav).map_err(|_| Error::bad(format!("{} didn't return WAV audio.", def.name)))?.to_wav()
        }
    };
    app.engines.cache.lock().unwrap().put(key, wav.clone());
    Ok(wav)
}

/// Finds a program on the path, or where its installer puts it.
pub fn program(name: &str) -> Option<PathBuf> {
    which::which(name).ok().or_else(|| {
        let places = [r"C:\Program Files\eSpeak NG", "/opt/homebrew/bin", "/usr/local/bin"];
        let file = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
        places.iter().map(|p| Path::new(p).join(&file)).find(|p| p.is_file())
    })
}

/// Runs a speech program. With `{{output}}` in its arguments the result is that file, otherwise what it prints.
async fn run(argv: &[String], vars: &api::Vars, input: Option<&[u8]>, stdin: &str) -> Result<Vec<u8>> {
    let id = crate::auth::random_id();
    let dir = std::env::temp_dir();
    let (wav_in, wav_out) = (dir.join(format!("openbot-{id}-in.wav")), dir.join(format!("openbot-{id}-out.wav")));
    let mut vars = vars.clone();
    vars.insert("input".into(), wav_in.display().to_string().into());
    vars.insert("output".into(), wav_out.display().to_string().into());
    let scope = openbot_core::expr::Scope { vars: &vars, extra: vec![], clock: api::clock() };
    let args: Vec<String> = argv.iter().map(|a| render(a, &scope)).collect();
    let name = args.first().cloned().unwrap_or_default();
    let path = program(&name).ok_or_else(|| Error::bad(format!("The program \"{name}\" isn't installed.")))?;
    if let Some(bytes) = input {
        crate::storage::write_private(&wav_in, bytes)?;
    }
    let work = async {
        let mut cmd = Command::new(path);
        cmd.args(&args[1..]).kill_on_drop(true);
        cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        #[cfg(windows)]
        cmd.creation_flags(NO_WINDOW);
        let mut child = cmd.spawn()?;
        if let Some(mut pipe) = child.stdin.take() {
            let _ = pipe.write_all(stdin.as_bytes()).await;
        }
        let done = child.wait_with_output().await?;
        if !done.status.success() {
            let why = String::from_utf8_lossy(&done.stderr);
            return Err(Error::bad(format!("{name} failed: {}", openbot_core::engine::clip(why.trim(), 300))));
        }
        let to_file = argv.iter().any(|a| a.contains("{{output}}"));
        Ok(if to_file { std::fs::read(&wav_out).map_err(|_| Error::bad(format!("{name} wrote no audio.")))? } else { done.stdout })
    };
    let result = tokio::time::timeout(Duration::from_secs(60), work).await;
    let _ = std::fs::remove_file(&wav_in);
    let _ = std::fs::remove_file(&wav_out);
    result.map_err(|_| Error::bad(format!("{name} took too long.")))?
}

const _: u32 = NO_WINDOW;

/// Converts between audio formats with ffmpeg, for messaging apps that only take Ogg Opus.
pub async fn convert(audio: &[u8], args: &[&str]) -> Result<Vec<u8>> {
    let argv: Vec<String> = ["ffmpeg", "-nostdin", "-v", "error", "-y", "-i", "{{input}}"].iter().chain(args).map(|s| s.to_string()).collect();
    if program("ffmpeg").is_none() {
        return Err(Error::bad("Voice notes need ffmpeg on this computer."));
    }
    run(&argv, &api::Vars::new(), Some(audio), "").await
}

/// Cuts a live audio stream into utterances.
pub struct Ear {
    vad: sherpa::VoiceActivityDetector,
    /// The last seconds of sound, and the position of its first sample since the start.
    recent: Vec<f32>,
    from: usize,
}

impl Ear {
    pub fn new(silence_ms: u32) -> Result<Self> {
        // The detector needs its model as a file, but only to begin with.
        let path = std::env::temp_dir().join(format!("openbot-ear-{}.onnx", crate::auth::random_id()));
        crate::storage::write_private(&path, include_bytes!("../silero_vad.onnx"))?;
        let mut config = sherpa::VadModelConfig { sample_rate: RATE, num_threads: 1, ..Default::default() };
        config.silero_vad = sherpa::SileroVadModelConfig {
            model: Some(path.display().to_string()),
            threshold: 0.5,
            min_silence_duration: silence_ms.clamp(200, 3000) as f32 / 1000.0,
            min_speech_duration: 0.2,
            window_size: 512,
            max_speech_duration: 30.0,
        };
        let vad = sherpa::VoiceActivityDetector::create(&config, 60.0);
        let _ = std::fs::remove_file(&path);
        let vad = vad.ok_or_else(|| Error::bad("Speech detection can't start."))?;
        Ok(Self { vad, recent: vec![], from: 0 })
    }

    /// Adds 16 kHz samples; returns whether someone is speaking and any finished utterance.
    pub fn push(&mut self, samples: &[f32]) -> (bool, Option<Audio>) {
        self.vad.accept_waveform(samples);
        self.recent.extend(samples);
        let mut said = None;
        while !self.vad.is_empty() {
            if let Some(s) = self.vad.front() {
                // The detector notices speech late and drops soft first words, so reach further back.
                let begin = (s.start().max(0) as usize).saturating_sub(RATE as usize * 7 / 10).max(self.from) - self.from;
                let end = (s.start().max(0) as usize + s.samples().len() + RATE as usize / 5).saturating_sub(self.from).min(self.recent.len());
                said = Some(Audio { samples: self.recent.get(begin..end).unwrap_or(s.samples()).to_vec(), rate: RATE });
            }
            self.vad.pop();
        }
        // Longest utterance plus what may come before it.
        let extra = self.recent.len().saturating_sub(RATE as usize * 40);
        if extra > RATE as usize {
            self.recent.drain(..extra);
            self.from += extra;
        }
        (self.vad.detected(), said)
    }

    /// The utterance that was still going on when the sound stopped, if any.
    pub fn finish(&mut self) -> Option<Audio> {
        // The detector looks at what it is given as a whole, so silence has to come bit by bit.
        (0..160).find_map(|_| self.push(&[0.0; 320]).1)
    }

    pub fn reset(&self) {
        self.vad.reset();
        self.vad.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_round_trip() {
        let tone: Vec<f32> = (0..8000).map(|i| (i as f32 * 0.1).sin() * 0.5).collect();
        let wav = Audio { samples: tone.clone(), rate: 8000 }.to_wav();
        let back = Audio::from_wav(&wav).unwrap();
        assert_eq!((back.rate, back.samples.len()), (8000, 8000));
        assert!((back.samples[100] - tone[100]).abs() < 0.001);
        let mut padded = vec![0.0; 8000];
        padded.extend(&tone);
        padded.extend([0.0; 8000]);
        let cut = Audio { samples: padded, rate: 8000 }.prepared().samples.len();
        assert!((8000..11_000).contains(&cut), "{cut}");
        let up = back.at(16_000);
        assert!((up.samples.len() as i32 - 16_000).abs() < 200);
        for bad in [&b"RIFF"[..], b"not a wav file at all, but long enough to hold a header........"] {
            assert!(Audio::from_wav(bad).is_err());
        }
        // A header that promises more data than there is must not panic.
        assert!(Audio::from_wav(&wav[..60]).is_ok());
    }

    #[test]
    fn noise_marks_are_dropped() {
        assert_eq!(clean(" [BLANK_AUDIO] "), "");
        assert_eq!(clean("(wind) Where is the dome? [MUSIC]"), "Where is the dome?");
    }

    #[test]
    fn the_language_lock_moves_letters_between_scripts() {
        let symbols: Vec<String> = ["<s>", " ", "क", "ক", "র", "र", "ৰ", "a", "ಕ", "ü", "ø", "o", "ж", "の", "館"].map(String::from).into();
        let ids: HashMap<char, u32> = symbols.iter().enumerate().skip(1).map(|(i, s)| (s.chars().next().unwrap(), i as u32)).collect();
        let packs = openbot_core::Packs::default();
        let locked = |code: &str| Lock::new(&symbols, &ids, packs.get(code), &script_of(packs.get(code)).unwrap());
        let lock = locked("as");
        assert_eq!(lock.to[2], Some(3), "Devanagari ka becomes Assamese ka");
        assert_eq!(lock.to[5], Some(6), "Devanagari ra becomes the Assamese ra, not the Bengali one");
        assert_eq!(lock.to[7], None, "Latin has no counterpart");
        assert!(lock.own[3] && !lock.own[2] && !lock.own[0]);
        let lock = locked("bn");
        assert_eq!((lock.to[5], lock.to[6]), (Some(4), Some(6)), "and in Bengali the other way round");
        let lock = locked("de");
        assert_eq!((lock.own[9], lock.own[10], lock.to[10]), (true, false, Some(11)), "ü is German, ø is not and becomes o");
        let lock = locked("ru");
        assert!(lock.own[12] && !lock.own[7]);
        let lock = locked("ja");
        assert!(lock.own[13] && lock.own[14] && !lock.own[7], "kana and Chinese characters");
    }
}
