//! Comparing sentences by what they mean, across languages, with a small model that runs in the app.
//!
//! With it a question in Tamil finds a topic whose examples are in English, and a page of a Hindi
//! document answers a Kannada question. Without it, matching goes by words.

use crate::app::App;
use crate::db::now;
use crate::error::{Error, Result};
use crate::knowledge::{blob_to_vec, vec_to_blob};
use crate::{models, voice};
use openbot_core::engine::Meaning;
use openbot_core::model::Kind;
use openbot_core::{detect, Bot};
use ort::session::Session;
use ort::value::Tensor;
use rusqlite::{params, OptionalExtension};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, RwLock};
use unicode_normalization::UnicodeNormalization;

/// How alike this model finds a question and a passage: this much for unrelated ones, that much for a
/// clear answer. Measured on questions in five languages.
pub const RANGE: (f32, f32) = (0.775, 0.87);
const MOST_TOKENS: usize = 400;
/// Everyday sentences about nothing in particular, to compare with. The model finds all sentences
/// somewhat alike, and some more than others.
const EVERYDAY: &str = "What is the weather like today?|Tell me a joke|Who made this?|How does this work?|I like music|What is your name?|My son is at school|It is a nice day|Can you help me with my homework?|What is two plus two?|Tell me about history|How old is this?|Who was he?|When was it built?|Why is the sky blue?|I bought a new car|The food was good|Where are you from?|Who is the president?|How tall is it?|I am tired|Thank you very much|That is interesting|What does this word mean?|Which one is bigger?|How do birds fly?|Explain electricity|I lost my phone|She lives in Delhi|We watched a film yesterday|What is the capital of France?|Is it safe?|How many people work here?|Give me more information|I do not understand|Read this aloud|What is this machine for?|How far is it?|Can I bring my dog?|He plays cricket";

/// Cuts text into the pieces the model learned from: the most likely division, piece by piece.
struct Pieces {
    vocab: HashMap<Box<str>, (u32, f32)>,
    longest: usize,
    unknown: (u32, f32),
}

impl Pieces {
    fn load(path: &Path) -> Result<Self> {
        #[derive(serde::Deserialize)]
        struct File {
            model: Model,
        }
        #[derive(serde::Deserialize)]
        struct Model {
            unk_id: u32,
            vocab: Vec<(Box<str>, f32)>,
        }
        let file: File = serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(path)?))?;
        let lowest = file.model.vocab.iter().map(|v| v.1).fold(0.0, f32::min);
        let longest = file.model.vocab.iter().map(|v| v.0.chars().count()).max().unwrap_or(1);
        let vocab = file.model.vocab.into_iter().enumerate().map(|(i, (piece, score))| (piece, (i as u32, score))).collect();
        Ok(Self { vocab, longest, unknown: (file.model.unk_id, lowest - 10.0) })
    }

    fn cut(&self, text: &str) -> Vec<u32> {
        let clean: String = text.nfkc().collect::<String>().split_whitespace().map(|w| format!("▁{w}")).collect();
        let at: Vec<usize> = clean.char_indices().map(|c| c.0).chain([clean.len()]).collect();
        let n = at.len() - 1;
        // For every place: the best score to get there, from where, and with which piece.
        let mut best: Vec<(f32, usize, u32)> = vec![(f32::MIN, 0, 0); n + 1];
        best[0].0 = 0.0;
        for from in 0..n {
            let here = best[from].0;
            for to in from + 1..=(from + self.longest).min(n) {
                let piece = self.vocab.get(&clean[at[from]..at[to]]).copied().or((to == from + 1).then_some(self.unknown));
                if let Some((id, score)) = piece.filter(|p| here + p.1 > best[to].0) {
                    best[to] = (here + score, from, id);
                }
            }
        }
        let mut out = Vec::new();
        let mut i = n;
        while i > 0 {
            // Neighbouring unknown characters count as one.
            if best[i].2 != self.unknown.0 || out.last() != Some(&self.unknown.0) {
                out.push(best[i].2);
            }
            i = best[i].1;
        }
        out.reverse();
        out
    }
}

struct Model {
    session: Mutex<Session>,
    pieces: Pieces,
}

impl Model {
    fn load(dir: &Path) -> Result<Self> {
        let fail = |e: ort::Error| Error::bad(format!("The meaning model can't be loaded: {e}"));
        let session = Session::builder(voice::runtime()?)
            .and_then(|b| Ok(b.with_intra_threads(voice::threads())?))
            .and_then(|mut b| b.commit_from_file(models::onnx_file(dir).map_err(|e| ort::Error::new(e.text))?))
            .map_err(fail)?;
        Ok(Self { session: Mutex::new(session), pieces: Pieces::load(&dir.join("tokenizer.json"))? })
    }

    fn embed(&self, text: &str) -> Result<Vec<f32>> {
        let fail = |e: ort::Error| Error::bad(format!("The meaning model failed: {e}"));
        let mut ids: Vec<i64> = vec![0];
        ids.extend(self.pieces.cut(text).into_iter().take(MOST_TOKENS).map(i64::from));
        ids.push(2);
        let n = ids.len();
        let make = |v: Vec<i64>| Tensor::from_array(([1usize, n], v)).map_err(fail);
        let (ids, mask, kinds) = (make(ids)?, make(vec![1; n])?, make(vec![0; n])?);
        let mut session = self.session.lock().unwrap();
        let has_kinds = session.inputs().iter().any(|i| i.name() == "token_type_ids");
        let output = if has_kinds {
            session.run(ort::inputs!["input_ids" => ids, "attention_mask" => mask, "token_type_ids" => kinds])
        } else {
            session.run(ort::inputs!["input_ids" => ids, "attention_mask" => mask])
        }
        .map_err(fail)?;
        let (shape, states) = output[0].try_extract_tensor::<f32>().map_err(fail)?;
        let width = shape[2] as usize;
        let mut mean = vec![0f32; width];
        for row in states.chunks_exact(width) {
            mean.iter_mut().zip(row).for_each(|(m, x)| *m += x);
        }
        let length = mean.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
        mean.iter_mut().for_each(|x| *x /= length);
        Ok(mean)
    }
}

type Vector = Arc<[f32]>;

/// The model, once it is needed, and what it made of sentences seen before.
#[derive(Default)]
pub struct Meanings {
    model: Mutex<Option<Arc<Model>>>,
    seen: RwLock<HashMap<String, Vector>>,
    /// Bots whose phrases are being read right now.
    reading: Mutex<HashSet<String>>,
}

pub struct View {
    app: App,
    model: Arc<Model>,
    everyday: Vec<Vector>,
}

pub fn installed(app: &App) -> Option<models::Model> {
    models::installed(&app.models_dir()).into_iter().find(|m| m.kind == "meaning")
}

impl Meanings {
    pub fn forget(&self) {
        *self.model.lock().unwrap() = None;
        self.seen.write().unwrap().clear();
    }

    /// The model, when it is installed and wanted.
    pub fn ready(&self, app: &App) -> Option<View> {
        if !app.settings().meaning {
            return None;
        }
        let mut slot = self.model.lock().unwrap();
        if slot.is_none() {
            let dir = app.models_dir().join(installed(app)?.id);
            match Model::load(&dir) {
                Ok(m) => *slot = Some(Arc::new(m)),
                Err(e) => {
                    tracing::warn!("{e}");
                    return None;
                }
            }
        }
        let model = slot.clone()?;
        drop(slot);
        let mut view = View { app: app.clone(), model, everyday: vec![] };
        view.everyday = EVERYDAY.split('|').filter_map(|s| view.vector("query: ", s).ok()).collect();
        Some(view)
    }

    /// A view for one bot. Its phrases are read in the background, and matched by meaning once that is done.
    pub fn view(&self, app: &App, bot: &Bot) -> Option<Arc<View>> {
        let phrases = phrases(bot);
        if phrases.is_empty() {
            return None;
        }
        let view = Arc::new(self.ready(app)?);
        let known = {
            let seen = self.seen.read().unwrap();
            phrases.iter().all(|p| seen.contains_key(&key("query: ", p)))
        };
        if !known && self.reading.lock().unwrap().insert(bot.id.clone()) {
            let (view, bot) = (view.clone(), bot.clone());
            tokio::task::spawn_blocking(move || {
                view.prepare(&bot);
                view.app.meaning.reading.lock().unwrap().remove(&bot.id);
            });
        }
        Some(view)
    }
}

fn phrases(bot: &Bot) -> Vec<&String> {
    let mut out: Vec<&String> = Vec::new();
    for n in bot.nodes.values() {
        match &n.kind {
            Kind::Route(r) => out.extend(r.intents.iter().flat_map(|i| &i.phrases)),
            Kind::Start(s) if s.on == "phrases" => out.extend(&s.phrases),
            _ => {}
        }
    }
    out.retain(|p| !p.trim().is_empty() && !p.contains('@'));
    out
}

fn key(prefix: &str, text: &str) -> String {
    use sha2::{Digest, Sha256};
    crate::auth::hex(&Sha256::digest(format!("e5 {prefix}{}", text.trim()))[..16])
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

impl View {
    /// What a text means, from memory, from the database, or worked out now.
    fn vector(&self, prefix: &str, text: &str) -> Result<Vector> {
        let key = key(prefix, text);
        let seen = &self.app.meaning.seen;
        if let Some(v) = seen.read().unwrap().get(&key) {
            return Ok(v.clone());
        }
        let stored: Option<Vec<u8>> = self.app.db().get().query_row("SELECT vec FROM vectors WHERE hash = ?1", [&key], |r| r.get(0)).optional()?;
        let vector: Vector = match stored {
            Some(b) => blob_to_vec(Some(b)).into(),
            None => {
                let v = self.model.embed(&format!("{prefix}{}", text.trim()))?;
                self.app.db().get().execute("INSERT OR REPLACE INTO vectors VALUES (?1, ?2, ?3)", params![key, vec_to_blob(&v), now()])?;
                v.into()
            }
        };
        let mut map = seen.write().unwrap();
        if map.len() > 40_000 {
            map.clear();
        }
        map.insert(key, vector.clone());
        Ok(vector)
    }

    pub fn prepare(&self, bot: &Bot) {
        for p in phrases(bot) {
            if let Err(e) = self.vector("query: ", p) {
                tracing::warn!("{e}");
                return;
            }
        }
    }

    pub fn passages(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        // Kept with the document itself, not in the memory for phrases.
        texts.iter().map(|t| self.model.embed(&format!("passage: {t}"))).collect()
    }

    pub fn question(&self, text: &str) -> Result<Vec<f32>> {
        self.model.embed(&format!("query: {}", text.trim()))
    }
}

/// A visitor's message rises above everyday sentences by this much when it means the same as a phrase
/// in its own script, and by this much when the phrase is in another.
const SAME: f32 = 0.07;
const OTHER: f32 = 0.01;

/// Puts the model's differences on the scale of word matches, where 0.55 is the usual bar.
fn scale(margin: f32, bar: f32) -> f32 {
    (0.55 + (margin - bar) / 0.13 * 0.45).clamp(0.0, 1.0)
}

impl Meaning for View {
    fn topics(&self, message: &str, topics: &[&[String]]) -> Option<Vec<f32>> {
        if message.split_whitespace().count() > 60 {
            return None;
        }
        // Loose words mean too little to be judged by themselves.
        let said = self.vector("query: ", message).ok()?;
        let script = detect::script(message);
        let mut usual: Vec<f32> = self.everyday.iter().map(|b| dot(&said, b)).collect();
        usual.sort_by(|a, b| b.total_cmp(a));
        let usual = usual.iter().take(5).sum::<f32>() / usual.len().clamp(1, 5) as f32;
        let seen = self.app.meaning.seen.read().unwrap();
        // While some phrases are still being read, the topics that are done would win unfairly.
        let all = topics.iter().flat_map(|t| t.iter()).filter(|p| !p.trim().is_empty() && !p.contains('@'));
        if !all.into_iter().all(|p| seen.contains_key(&key("query: ", p))) {
            return None;
        }
        let score = |phrases: &&[String]| {
            let each = phrases.iter().filter(|p| !p.contains('@')).filter_map(|p| {
                let v = seen.get(&key("query: ", p))?;
                Some(scale(dot(&said, v) - usual, if detect::script(p) == script { SAME } else { OTHER }))
            });
            each.fold(0.0, f32::max)
        };
        Some(topics.iter().map(score).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pieces(list: &[(&str, f32)]) -> Pieces {
        let vocab = list.iter().enumerate().map(|(i, (p, s))| (Box::from(*p), (i as u32, *s))).collect();
        Pieces { vocab, longest: 6, unknown: (0, -30.0) }
    }

    #[test]
    fn text_is_cut_into_the_likeliest_pieces() {
        let p = pieces(&[("<unk>", 0.0), ("▁", -3.0), ("▁the", -4.0), ("▁mu", -7.0), ("se", -6.0), ("um", -6.0), ("seum", -8.0), ("s", -5.0)]);
        assert_eq!(p.cut("the  museum"), [2, 3, 6]);
        assert_eq!(p.cut("the qxq"), [2, 1, 0], "unknown letters together make one piece");
        assert_eq!(p.cut("ｔｈｅ"), [2], "wide letters are the same letters");
        assert!(p.cut("  ").is_empty());
    }

    /// Compares with the reference implementation: `OPENBOT_MEANING=folder;samples.json cargo test -- --ignored`.
    #[test]
    #[ignore = "needs the model"]
    fn agrees_with_the_reference() {
        let Ok(place) = std::env::var("OPENBOT_MEANING") else { return };
        let (dir, samples) = place.split_once(';').unwrap();
        let model = Model::load(Path::new(dir)).unwrap();
        let samples: Vec<serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(samples).unwrap()).unwrap();
        for s in samples {
            let text = format!("query: {}", s["text"].as_str().unwrap().trim());
            let ids: Vec<u32> = serde_json::from_value(s["ids"].clone()).unwrap();
            assert_eq!(model.pieces.cut(&text), ids[1..ids.len() - 1], "{text}");
            let want: Vec<f32> = serde_json::from_value(s["vec"].clone()).unwrap();
            let same = dot(&model.embed(&text).unwrap(), &want);
            assert!(same > 0.999, "{text}: {same}");
        }
    }

    #[test]
    fn scores_meet_the_usual_bar() {
        assert!((scale(SAME, SAME) - 0.55).abs() < 1e-6);
        assert_eq!(scale(1.0, SAME), 1.0);
        assert_eq!(scale(-1.0, SAME), 0.0);
    }
}
