//! Knowledge search: BM25 over words, widened with similar words so that inflected and misspelt
//! forms still match, and blended with embeddings when the host has them. Works with no model.

use crate::text::{bare, index_terms, joined, sound, split_sentences, terms, trigrams, word_similarity, STOPS};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// About how many letters a passage has, unless the author wants something else.
const TARGET: usize = 700;
/// A longer sentence than this many times the target is cut.
const STRETCH: f32 = 1.43;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Chunk {
    /// Document id and name, and the page the text starts on.
    pub doc: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    /// The heading the passage stands under.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub head: String,
    pub text: String,
    /// Marks from the author, such as "tickets", so that a step can read only some documents.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty", with = "packed")]
    pub vec: Vec<f32>,
}

/// Vectors as base64, a quarter of the size of JSON numbers.
mod packed {
    use serde::{Deserialize, Deserializer, Serializer};

    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    pub fn serialize<S: Serializer>(v: &[f32], s: S) -> Result<S::Ok, S::Error> {
        let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        s.serialize_str(&crate::expr::base64(&bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<f32>, D::Error> {
        let text = String::deserialize(d)?;
        let (mut bits, mut n, mut bytes) = (0u32, 0, Vec::with_capacity(text.len() * 3 / 4));
        for c in text.bytes().filter(|c| *c != b'=') {
            let v = ABC.iter().position(|a| *a == c).ok_or_else(|| serde::de::Error::custom("bad base64"))?;
            bits = bits << 6 | v as u32;
            n += 6;
            if n >= 8 {
                n -= 8;
                bytes.push((bits >> n) as u8);
            }
        }
        Ok(bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect())
    }
}

impl Chunk {
    /// The passage with its heading, as shown to the model and embedded.
    pub fn full(&self) -> String {
        if self.head.is_empty() || self.text.starts_with(&self.head) {
            self.text.clone()
        } else {
            format!("{}: {}", self.head, self.text)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hit {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    pub text: String,
    /// 0 to 1: how much of the question this passage covers.
    pub score: f32,
    /// The sentences that answer best, short enough to say aloud.
    pub answer: String,
}

/// Cuts a document into passages of a few sentences, keeping the nearest heading with each.
pub fn chunk(doc: &str, name: &str, pages: &[(Option<u32>, String)]) -> Vec<Chunk> {
    chunk_to(doc, name, pages, TARGET)
}

/// The same, with passages of about `target` letters.
pub fn chunk_to(doc: &str, name: &str, pages: &[(Option<u32>, String)], target: usize) -> Vec<Chunk> {
    let mut out: Vec<Chunk> = Vec::new();
    let mut heading = String::new();
    let mut buf = String::new();
    let mut start = pages.first().and_then(|p| p.0);
    let mut flush = |buf: &mut String, heading: &str, page: Option<u32>| {
        let text = buf.trim();
        if text.chars().filter(|c| c.is_alphanumeric()).count() >= 3 {
            out.push(Chunk { doc: doc.into(), name: name.into(), page, head: heading.into(), text: text.into(), labels: vec![], vec: vec![] });
        }
        buf.clear();
    };
    for (page, text) in pages {
        // A finished thought at the end of a page stays there, so it is cited with the right page.
        if buf.chars().count() > target / 3 && buf.ends_with(STOPS) {
            flush(&mut buf, &heading, start);
        }
        let paras = paragraphs(text);
        for (i, para) in paras.iter().enumerate() {
            let title = match para.strip_prefix('#') {
                Some(t) => Some(t.trim_start_matches('#').trim()),
                None => is_title(para, paras.get(i + 1)).then_some(para.as_str()),
            };
            if let Some(title) = title {
                flush(&mut buf, &heading, start);
                heading = title.to_string();
                continue;
            }
            for sentence in split_sentences(para).into_iter().flat_map(|s| hard_wrap(s, target)) {
                if buf.is_empty() {
                    start = *page;
                } else if buf.chars().count() + sentence.chars().count() > target {
                    // Repeat the last sentence so an answer that straddles two passages survives.
                    let last = split_sentences(&buf).pop().filter(|s| s.chars().count() < 200);
                    flush(&mut buf, &heading, start);
                    start = *page;
                    buf.push_str(&last.unwrap_or_default());
                }
                if !buf.is_empty() && !buf.ends_with(|c| joined(c) || "。！？".contains(c)) {
                    buf.push(' ');
                }
                buf.push_str(&sentence);
            }
        }
    }
    flush(&mut buf, &heading, start);
    out
}

/// Documents such as PDFs don't mark their headings: a short line on its own, without a full stop,
/// above a proper paragraph.
fn is_title(para: &str, next: Option<&String>) -> bool {
    para.chars().count() <= 70
        && para.chars().filter(|c| c.is_alphabetic()).count() >= 3
        && !para.ends_with(STOPS)
        && !para.ends_with([':', ';', ',', '،', '，', '、', '：'])
        && !para.starts_with(['-', '•', '*', '–', '|'])
        && next.is_some_and(|n| n.chars().count() > 80)
}

/// Joins wrapped lines back into paragraphs and repairs words hyphenated across lines.
fn paragraphs(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    for line in text.lines().map(str::trim) {
        if line.is_empty() {
            open = false;
            continue;
        }
        let list = line.starts_with(['-', '•', '*', '–']) && line.chars().nth(1).is_some_and(char::is_whitespace);
        if line.starts_with('#') || list || !open {
            out.push(line.to_string());
        } else {
            let last = out.last_mut().expect("a paragraph is open");
            let hyphenated = last.ends_with('-') && last.chars().rev().nth(1).is_some_and(char::is_alphabetic) && line.starts_with(|c: char| c.is_lowercase());
            if hyphenated {
                last.pop();
            } else {
                last.push(' ');
            }
            last.push_str(line);
        }
        open = !line.starts_with('#');
    }
    out
}

fn hard_wrap(sentence: String, target: usize) -> Vec<String> {
    if sentence.chars().count() as f32 <= target as f32 * STRETCH {
        return vec![sentence];
    }
    let mut out = vec![String::new()];
    // Text without spaces is cut wherever a passage is full.
    let letters = |w: &str| w.chars().collect::<Vec<_>>().chunks(target).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>();
    for word in sentence.split_whitespace().flat_map(letters) {
        if out.last().is_some_and(|s| s.chars().count() + word.chars().count() > target) {
            out.push(String::new());
        }
        let line = out.last_mut().expect("never empty");
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(&word);
    }
    out
}

/// What to look for.
pub struct Query<'a> {
    pub text: &'a str,
    /// Words that carry no meaning in the question's language.
    pub filler: &'a HashSet<String>,
    /// The question's meaning, and how alike this model finds unrelated and matching texts.
    pub vector: Option<(&'a [f32], f32, f32)>,
    /// Only documents with one of these labels. Empty means all.
    pub labels: &'a [String],
    pub top: usize,
    /// How much the meaning counts beside the words, where both are known: 0.55 is a good mix, 1 is meaning alone.
    pub share: f32,
}

/// How much meaning counts beside words, unless the author wants something else.
pub const SHARE: f32 = 0.55;

#[derive(Default)]
pub struct Index {
    chunks: Vec<Chunk>,
    ids: HashMap<String, usize>,
    vocab: Vec<String>,
    /// For every word: the passages it is in, and how often.
    postings: Vec<Vec<(u32, u32)>>,
    grams: HashMap<[char; 3], Vec<u32>>,
    /// Words by how they sound, for speech in Indic languages.
    sounds: HashMap<String, Vec<u32>>,
    lengths: Vec<f32>,
    average: f32,
}

impl Index {
    pub fn new(chunks: Vec<Chunk>) -> Self {
        let mut index = Index { chunks, ..Default::default() };
        for (c, chunk) in index.chunks.iter().enumerate() {
            let mut counts: HashMap<String, u32> = HashMap::new();
            let mut length = 0;
            for w in index_terms(&chunk.full()) {
                *counts.entry(w).or_default() += 1;
                length += 1;
            }
            index.lengths.push(length as f32);
            for (word, n) in counts {
                let id = *index.ids.entry(word.clone()).or_insert_with(|| {
                    index.vocab.push(word);
                    index.postings.push(vec![]);
                    index.vocab.len() - 1
                });
                index.postings[id].push((c as u32, n));
            }
        }
        for (id, word) in index.vocab.iter().enumerate() {
            for gram in trigrams(&bare(word)) {
                index.grams.entry(gram).or_default().push(id as u32);
            }
            let heard = sound(word);
            if heard.len() >= 2 {
                index.sounds.entry(heard).or_default().push(id as u32);
            }
        }
        index.average = (index.lengths.iter().sum::<f32>() / index.lengths.len().max(1) as f32).max(1.0);
        index
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    pub fn has_vectors(&self) -> bool {
        self.chunks.iter().any(|c| !c.vec.is_empty())
    }

    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    /// The word itself plus the closest words in the documents, with how alike they are.
    fn related(&self, word: &str) -> Vec<(usize, f32)> {
        let mut shared: HashMap<u32, u32> = HashMap::new();
        for gram in trigrams(&bare(word)) {
            for id in self.grams.get(&gram).into_iter().flatten() {
                *shared.entry(*id).or_default() += 1;
            }
        }
        for id in self.sounds.get(&sound(word)).into_iter().flatten() {
            *shared.entry(*id).or_default() += 2;
        }
        let mut near: Vec<(usize, f32)> = shared
            .into_iter()
            .filter(|(id, n)| *n >= 2 || self.vocab[*id as usize] == word)
            .map(|(id, _)| (id as usize, word_similarity(word, &self.vocab[id as usize])))
            .filter(|(_, s)| *s >= 0.62)
            .collect();
        near.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        near.truncate(24);
        near
    }

    pub fn search(&self, q: Query) -> Vec<Hit> {
        if self.chunks.is_empty() {
            return vec![];
        }
        let all = unique(terms(q.text, q.filler));
        let mut terms: Vec<String> = all.iter().filter(|w| !q.filler.contains(*w)).cloned().collect();
        if terms.is_empty() {
            terms = all;
        }
        let n = self.chunks.len() as f32;
        let idf = |df: f32| (1.0 + (n - df + 0.5) / (df + 0.5)).ln();
        let mut bm25 = vec![0f32; self.chunks.len()];
        let mut cover = vec![0f32; self.chunks.len()];
        let mut total = 0f32;
        for term in &terms {
            let near = self.related(term);
            let weight = near.first().map_or(idf(0.0), |(id, _)| idf(self.postings[*id].len() as f32));
            total += weight;
            let mut best: HashMap<u32, (f32, f32)> = HashMap::new();
            for (id, alike) in near {
                for (c, tf) in &self.postings[id] {
                    let norm = 0.25 + 0.75 * self.lengths[*c as usize] / self.average;
                    let gain = alike * weight * (*tf as f32 * 2.2) / (*tf as f32 + 1.2 * norm);
                    let slot = best.entry(*c).or_default();
                    slot.0 = slot.0.max(gain);
                    slot.1 = slot.1.max(alike);
                }
            }
            for (c, (gain, alike)) in best {
                bm25[c as usize] += gain;
                cover[c as usize] += weight * alike;
            }
        }
        let peak = bm25.iter().copied().fold(0.0, f32::max).max(1e-6);
        let wanted = |c: &usize| q.labels.is_empty() || self.chunks[*c].labels.iter().any(|l| q.labels.iter().any(|w| w.trim().eq_ignore_ascii_case(l.trim())));
        let mut ranked: Vec<(usize, f32, f32)> = (0..self.chunks.len())
            .filter(wanted)
            .map(|c| {
                let covered = if total > 0.0 { cover[c] / total } else { 0.0 };
                let lexical = 0.5 * bm25[c] / peak + 0.5 * covered;
                match q.vector.and_then(|(v, low, high)| Some((cosine(v, &self.chunks[c].vec)?, low, high))) {
                    Some((cos, low, high)) => {
                        let meaning = ((cos - low) / (high - low)).clamp(0.0, 1.0);
                        (c, (1.0 - q.share) * lexical + q.share * meaning, if q.share >= 1.0 { meaning } else { covered.max(meaning) })
                    }
                    None => (c, lexical, covered),
                }
            })
            .filter(|(_, rank, _)| *rank > 0.05)
            .collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        ranked.truncate(q.top);
        ranked
            .into_iter()
            .map(|(c, _, score)| {
                let chunk = &self.chunks[c];
                Hit { name: chunk.name.clone(), page: chunk.page, answer: best_sentences(&terms, &chunk.text), text: chunk.full(), score }
            })
            .collect()
    }
}

fn unique(items: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    items.into_iter().filter(|w| seen.insert(w.clone())).collect()
}

fn cosine(a: &[f32], b: &[f32]) -> Option<f32> {
    if a.len() != b.len() || a.is_empty() {
        return None;
    }
    let (mut dot, mut na, mut nb) = (0f32, 0f32, 0f32);
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    (na > 0.0 && nb > 0.0).then(|| dot / (na.sqrt() * nb.sqrt()))
}

/// One to three neighbouring sentences that cover the question best.
fn best_sentences(terms: &[String], text: &str) -> String {
    let sentences = split_sentences(text);
    let scores: Vec<Vec<f32>> = sentences
        .iter()
        .map(|s| {
            let ws = index_terms(s);
            terms.iter().map(|t| ws.iter().map(|w| word_similarity(t, w)).filter(|s| *s >= 0.62).fold(0.0, f32::max)).collect()
        })
        .collect();
    let mut best = (f32::MIN, 0, 1);
    for from in 0..sentences.len() {
        for len in 1..=3.min(sentences.len() - from) {
            let covered: f32 = (0..terms.len()).map(|t| scores[from..from + len].iter().map(|s| s[t]).fold(0.0, f32::max)).sum();
            let chars: usize = sentences[from..from + len].iter().map(|s| s.chars().count()).sum();
            // Prefer short answers, but not fragments such as a bare heading.
            let cost = 0.12 * (len - 1) as f32 + chars.saturating_sub(320) as f32 / 400.0;
            let stub = if chars < 25 { 0.3 } else { 0.0 };
            let score = covered - cost - stub;
            if score > best.0 {
                best = (score, from, len);
            }
        }
    }
    sentences[best.1..(best.1 + best.2).min(sentences.len())].join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::Packs;

    fn index() -> Index {
        let md = "# Hours\nThe museum is open from 9:30 am to 6:00 pm on all days. It is closed on Ganesha\nChaturthi and Deepavali.\n\n\
                  # Tickets\nEntry for adults costs 100 rupees. School groups pay 50 rupees per student. The 3D theatre needs a\nseparate ticket.\n\n\
                  # Engines\nThe Engine Hall shows a working model of the Wright brothers' flyer and a steam engine from 1920.";
        let kn = "ವಸ್ತುಸಂಗ್ರಹಾಲಯವು ಬೆಳಿಗ್ಗೆ ಒಂಬತ್ತೂವರೆಗೆ ತೆರೆಯುತ್ತದೆ. ಟಿಕೆಟ್ ಬೆಲೆ ನೂರು ರೂಪಾಯಿ.";
        let mut chunks = chunk("a", "guide.md", &[(None, md.into())]);
        chunks.extend(chunk("b", "kannada.txt", &[(Some(3), kn.into())]));
        Index::new(chunks)
    }

    fn ask(q: &str, lang: &str) -> Hit {
        index().search(Query { text: q, filler: &Packs::default().filler(lang), vector: None, labels: &[], top: 3, share: SHARE }).remove(0)
    }

    #[test]
    fn unmarked_headings_and_pages() {
        let one = "The steam gallery\n\nThe beam engine on the ground floor was built in 1912 and pumped water for a textile\nmill until 1954. It weighs eleven tonnes. Children stay behind the yellow line, and staff run it twice a day for schools.";
        let two = "Electric gallery\n\nThe Van de Graaff generator makes four hundred thousand volts. Visitors wearing a pacemaker must not take part.\n\nOpen daily";
        let list = chunk("d", "guide.pdf", &[(Some(1), one.into()), (Some(2), two.into())]);
        assert_eq!(list.len(), 2, "{list:#?}");
        assert_eq!((list[0].head.as_str(), list[0].page), ("The steam gallery", Some(1)));
        assert_eq!((list[1].head.as_str(), list[1].page), ("Electric gallery", Some(2)));
        assert!(list[1].text.ends_with("Open daily"), "a short line with nothing under it is ordinary text");
    }

    #[test]
    fn finds_the_right_passage() {
        let hit = ask("When is the museum closed?", "en");
        assert!(hit.answer.contains("closed on Ganesha Chaturthi"), "{hit:?}");
        assert!(hit.score > 0.8);
        assert!(ask("how much does a ticket cost for a student", "en").answer.contains("50 rupees per student"));
        assert!(ask("wright brother flyer", "en").text.starts_with("Engines: "));
    }

    #[test]
    fn copes_with_typos_and_inflection() {
        assert!(ask("theater tickts", "en").answer.contains("3D theatre"));
        let hit = ask("ಟಿಕೆಟ್‌ನ ಬೆಲೆ ಎಷ್ಟು?", "kn");
        assert!(hit.answer.contains("ನೂರು ರೂಪಾಯಿ"), "{hit:?}");
        assert_eq!(hit.page, Some(3));
    }

    #[test]
    fn unrelated_questions_score_low() {
        for q in ["who won the cricket world cup", "what is quantum entanglement"] {
            let hits = index().search(Query { text: q, filler: &Packs::default().filler("en"), vector: None, labels: &[], top: 1, share: SHARE });
            assert!(hits.first().is_none_or(|h| h.score < 0.35), "{q}: {hits:?}");
        }
        assert!(Index::new(vec![]).search(Query { text: "x", filler: &HashSet::new(), vector: None, labels: &[], top: 3, share: SHARE }).is_empty());
    }

    #[test]
    fn embeddings_find_what_words_cannot() {
        let mut chunks = index().chunks;
        for (i, c) in chunks.iter_mut().enumerate() {
            c.vec = (0..4).map(|k| f32::from(k == i % 4)).collect();
        }
        let hits = Index::new(chunks).search(Query {
            text: "xyzzy",
            filler: &HashSet::new(),
            vector: Some((&[0.0, 1.0, 0.0, 0.0], 0.35, 0.7)),
            labels: &[],
            top: 1,
            share: SHARE,
        });
        assert!(hits[0].text.contains("100 rupees"));
        assert!(hits[0].score > 0.9);
    }

    #[test]
    fn vectors_survive_json() {
        let c = Chunk { vec: vec![0.5, -1.25, 3.0e-7, 1.0, 9.0], ..Default::default() };
        assert_eq!(serde_json::from_str::<Chunk>(&serde_json::to_string(&c).unwrap()).unwrap(), c);
    }

    #[test]
    fn chunks_stay_small_and_overlap() {
        let long = (0..80).map(|i| format!("Sentence number {i} talks about gears. ")).collect::<String>();
        let chunks = chunk("d", "n", &[(Some(1), long)]);
        assert!(chunks.len() > 3);
        assert!(chunks.iter().all(|c| c.text.chars().count() <= 1001));
        let last = split_sentences(&chunks[0].text).pop().unwrap();
        assert!(chunks[1].text.starts_with(&last));
        // Text without spaces or stops is cut, and nothing of it is lost.
        let endless = chunk("d", "n", &[(None, "博".repeat(5000))]);
        assert!(endless.iter().all(|c| c.text.chars().count() <= 1001));
        assert!(endless.iter().map(|c| c.text.chars().count()).sum::<usize>() >= 5000);
        // Shorter ones, when the author wants them.
        let short = chunk_to("d", "n", &[(None, (0..80).map(|i| format!("Sentence number {i} talks about gears. ")).collect::<String>())], 200);
        assert!(short.len() > 10 && short.iter().all(|c| c.text.chars().count() <= 286));
        assert_eq!(paragraphs("exam-\nple text\nhere\n\nnext"), ["example text here", "next"]);
    }
}
