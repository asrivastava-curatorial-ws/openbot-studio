//! Opening bots from elsewhere: Dialogflow, Rasa, Botpress 12, Typebot, Dify, n8n, and lists of questions
//! and answers. What can't be carried over is listed, so the author knows what is left to do.

mod flows;

use crate::app::App;
use crate::auth::Editor;
use crate::error::{Error, Result};
use crate::knowledge::{decode, workbook};
use crate::publish::{self, Bundle, Doc};
use crate::tables::read_csv;
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::Json;
use openbot_core::expr::to_text;
use openbot_core::model::*;
use openbot_core::search::Chunk;
use openbot_core::text::fold;
use openbot_core::{detect, Bot, Packs};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::Read;

const MOST: u64 = 200 << 20;

type Files = BTreeMap<String, Vec<u8>>;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Named {
    name: String,
}

/// Opens a file of any known kind as a new bot.
pub async fn import(State(app): State<App>, Editor(me): Editor, Query(q): Query<Named>, body: Bytes) -> Result<Json<Value>> {
    let name = q.name.rsplit(['/', '\\']).next().unwrap_or("").to_string();
    let packs = app.packs();
    let (bundle, notes) = tokio::task::spawn_blocking(move || read(&name, &body, &packs)).await??;
    publish::add_languages(&app, &bundle).await?;
    // Where there is something to see: a workflow without a conversation has it in a flow of its own.
    let bot = &bundle.bot;
    let talks = bot.start().is_some_and(|s| bot.next(s, "next").is_some());
    let open = bot.flows.keys().next().filter(|_| !talks).map_or("flow".to_string(), |f| format!("flow/{f}"));
    let id = bundle.install(&app, &me.name)?;
    crate::knowledge::embed_missing(&app, &id);
    app.db().log(&me.name, "imported bot", &id);
    Ok(Json(json!({ "id": id, "notes": notes, "open": open })))
}

fn read(name: &str, body: &[u8], packs: &Packs) -> Result<(Bundle, Vec<String>)> {
    let title = name.rsplit_once('.').map_or(name, |x| x.0).trim_end_matches(".tar").to_string();
    let title = if title.trim().is_empty() { "Imported bot".into() } else { title };
    let mut d = Draft::new(&title);
    if body.starts_with(b"PK") && name.to_lowercase().ends_with(".xlsx") {
        let rows = workbook(body)?.into_iter().next().unwrap_or_default();
        faq(&mut d, rows, packs)?;
        return Ok(d.finish(packs));
    }
    let files = unpack(name, body)?;
    let json = |f: &[u8]| serde_json::from_slice::<Value>(f).ok();
    if files.len() == 1 {
        let only = files.values().next().map(Vec::as_slice).unwrap_or_default();
        let end = name.rsplit('.').next().unwrap_or("").to_lowercase();
        if let Some(v) = json(only) {
            if v["format"].as_str().is_some_and(|f| f.starts_with("openbot-bundle/")) {
                return Ok((Bundle::parse(only)?, vec![]));
            }
            if v["groups"].is_array() && v["edges"].is_array() {
                typebot(&mut d, &v);
                return Ok(d.finish(packs));
            }
            if v["nodes"].is_array() && v["connections"].is_object() {
                flows::n8n(&mut d, &v);
                return Ok(d.finish(packs));
            }
            return Err(Error::bad("This JSON file isn't from OpenBot Studio, Typebot or n8n. For Dialogflow and Botpress, use the whole exported archive."));
        }
        if ["yml", "yaml"].contains(&end.as_str()) {
            let v: Value = serde_yaml_ng::from_slice(only).unwrap_or_default();
            if v["app"]["mode"].is_string() && (v["workflow"].is_object() || v["model_config"].is_object()) {
                flows::dify(&mut d, &v);
                return Ok(d.finish(packs));
            }
        }
        if ["csv", "tsv", "txt"].contains(&end.as_str()) {
            faq(&mut d, read_csv(&decode(only)?), packs)?;
            return Ok(d.finish(packs));
        }
    }
    let has = |end: &str| files.keys().any(|k| k.ends_with(end));
    if has("agent.json") && files.keys().any(|k| k.contains("intents/")) {
        dialogflow(&mut d, &files);
    } else if has(".flow.json") {
        botpress(&mut d, &files);
    } else if files.keys().any(|k| k.ends_with(".yml") || k.ends_with(".yaml")) {
        rasa(&mut d, &files, packs)?;
    } else {
        return Err(Error::bad(
            "I don't know this kind of file. You can open bots from OpenBot Studio, Dialogflow ES (zip), Botpress 12 (tgz), Rasa (zip or yml), Typebot (json), Dify (yml) and n8n (json), and questions with answers as CSV or Excel.",
        ));
    }
    Ok(d.finish(packs))
}

/// The files of an archive, or the file itself.
fn unpack(name: &str, body: &[u8]) -> Result<Files> {
    let broken = |_| Error::bad("This archive is damaged.");
    let mut out = Files::new();
    let mut total = 0u64;
    let mut add = |path: String, r: &mut dyn Read| -> Result<()> {
        let mut data = Vec::new();
        r.take(MOST - total + 1).read_to_end(&mut data).map_err(broken)?;
        total += data.len() as u64;
        if total > MOST || out.len() > 20_000 {
            return Err(Error::bad("This archive is too large."));
        }
        out.insert(path.replace('\\', "/"), data);
        Ok(())
    };
    if body.starts_with(b"PK") {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(body)).map_err(|_| Error::bad("This archive is damaged."))?;
        for i in 0..zip.len() {
            let mut f = zip.by_index(i).map_err(|_| Error::bad("This archive is damaged."))?;
            if f.is_file() {
                add(f.name().to_string(), &mut f)?;
            }
        }
    } else if body.starts_with(&[0x1F, 0x8B]) {
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(body));
        for f in tar.entries().map_err(broken)? {
            let mut f = f.map_err(broken)?;
            if f.header().entry_type().is_file() {
                let path = f.path().map_err(broken)?.to_string_lossy().into_owned();
                add(path, &mut f)?;
            }
        }
    } else {
        out.insert(name.into(), body.to_vec());
    }
    Ok(out)
}

// ---- Building a bot ----------------------------------------------------------------------------

struct Draft {
    bot: Bot,
    notes: Vec<String>,
    n: usize,
    docs: Vec<Doc>,
    chunks: Vec<Chunk>,
}

fn l10n(lang: &str, text: impl Into<String>) -> L10n {
    L10n::from([(lang.to_string(), text.into())])
}

impl Draft {
    fn new(name: &str) -> Self {
        let bot = Bot { name: name.into(), ..Default::default() };
        let mut d = Self { bot, notes: vec![], n: 0, docs: vec![], chunks: vec![] };
        d.bot.nodes.insert("start".into(), Node::new("start", MAIN, Kind::Start(Start::default())));
        d
    }

    fn lang(&self) -> String {
        self.bot.default_language.clone()
    }

    fn languages(&mut self, first: &str, all: Vec<String>) {
        // "en-US" and "pt_BR" stay what they are when there is a pack for them; the base language is safer.
        let clean = |l: &str| l.split(['-', '_']).next().unwrap_or("en").to_lowercase();
        self.bot.default_language = clean(first);
        self.bot.languages = vec![clean(first)];
        for l in all {
            if !self.bot.languages.contains(&clean(&l)) {
                self.bot.languages.push(clean(&l));
            }
        }
    }

    fn add(&mut self, flow: &str, title: &str, kind: Kind) -> String {
        self.n += 1;
        let id = format!("s{}", self.n);
        let title: String = title.chars().take(80).collect();
        self.bot.nodes.insert(id.clone(), Node { title, ..Node::new(&id, flow, kind) });
        id
    }

    fn wire(&mut self, from: &str, port: &str, to: &str) {
        self.bot.edges.retain(|_, e| !(e.from == from && e.port == port));
        let id = format!("w{}", self.bot.edges.len() + self.n * 1000 + 1);
        self.bot.edges.insert(id.clone(), Edge { id, from: from.into(), port: port.into(), to: to.into() });
    }

    fn say(&mut self, flow: &str, title: &str, texts: Vec<L10n>) -> String {
        self.add(flow, title, Kind::Message(Message { texts, ..Default::default() }))
    }

    fn note(&mut self, text: impl Into<String>) {
        let text = text.into();
        if !self.notes.contains(&text) {
            self.notes.push(text);
        }
    }

    fn finish(mut self, packs: &Packs) -> (Bundle, Vec<String>) {
        let unknown: Vec<String> = self.bot.languages.iter().filter(|l| packs.find(l).is_none()).cloned().collect();
        for l in unknown {
            self.note(format!("There are no ready phrases for the language \"{l}\" yet. Add it in Settings, Languages."));
        }
        let title = self.bot.name.clone();
        self.bot.look.title.insert(self.bot.default_language.clone(), title);
        arrange(&mut self.bot);
        self.remind();
        let bundle =
            Bundle { format: publish::FORMAT.into(), bot: self.bot, docs: self.docs, chunks: self.chunks, assets: BTreeMap::new(), tables: vec![], languages: vec![] };
        (bundle, self.notes)
    }
}

impl Draft {
    /// Sticks what is left to do on the canvas, above the steps, so that it isn't forgotten.
    fn remind(&mut self) {
        if self.notes.is_empty() {
            return;
        }
        let bot = &mut self.bot;
        let talks = bot.next("start", "next").is_some();
        let flow = bot.flows.keys().next().filter(|_| !talks).cloned().unwrap_or_else(|| MAIN.into());
        let of = |n: &&Node| n.flow == flow;
        let (x, y) = (bot.nodes.values().filter(of).map(|n| n.x).fold(f64::INFINITY, f64::min), bot.nodes.values().filter(of).map(|n| n.y).fold(f64::INFINITY, f64::min));
        let above = bot.notes.values().filter(|n| n.flow == flow).map(|n| n.y).fold(y, f64::min);
        let rows: usize = self.notes.iter().map(|t| 1 + t.chars().count() / 70).sum();
        let h = 70.0 + rows as f64 * 21.0;
        let text = format!("**Left to do after the import**\n{}", self.notes.iter().map(|t| format!("- {t}")).collect::<Vec<_>>().join("\n"));
        bot.notes.insert("import".into(), Note { flow, x, y: above - h - 40.0, w: 560.0, h, text, ..Default::default() });
    }
}

/// Lays steps out from left to right, in the order they are reached.
pub fn arrange(bot: &mut Bot) {
    if bot.nodes.values().filter(|n| n.x != 0.0 || n.y != 0.0).count() * 2 > bot.nodes.len() {
        return;
    }
    let flows: Vec<String> = [MAIN.to_string()].into_iter().chain(bot.flows.keys().cloned()).collect();
    for flow in flows {
        let mut depth: HashMap<String, usize> = HashMap::new();
        let mut order: Vec<String> = Vec::new();
        let roots: Vec<String> = bot.nodes.values().filter(|n| n.flow == flow && matches!(n.kind, Kind::Start(_))).map(|n| n.id.clone()).collect();
        let rest: Vec<String> = bot.nodes.values().filter(|n| n.flow == flow).map(|n| n.id.clone()).collect();
        for root in roots.into_iter().chain(rest) {
            let mut todo = std::collections::VecDeque::from([(root, 0)]);
            while let Some((id, at)) = todo.pop_front() {
                if depth.contains_key(&id) {
                    continue;
                }
                depth.insert(id.clone(), at);
                order.push(id.clone());
                let ports = bot.nodes.get(&id).map(|n| bot.ports(n)).unwrap_or_default();
                for p in ports {
                    if let Some(next) = bot.next(&id, &p) {
                        todo.push_back((next.to_string(), at + 1));
                    }
                }
            }
        }
        let mut row: HashMap<usize, f64> = HashMap::new();
        for id in order {
            let at = depth[&id];
            let ports = bot.nodes.get(&id).map_or(1, |n| bot.ports(n).len());
            let y = row.entry(at).or_insert(80.0);
            if let Some(n) = bot.nodes.get_mut(&id) {
                (n.x, n.y) = (80.0 + at as f64 * 300.0, *y);
            }
            *y += 130.0 + ports as f64 * 22.0;
        }
    }
}

/// `$name` and `{name}` as other platforms write them become `{{name}}`.
fn fill_ins(text: &str, dollar: bool) -> String {
    let mut out = String::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let word = |from: usize| chars[from..].iter().take_while(|c| c.is_alphanumeric() || ['_', '-', '.'].contains(c)).collect::<String>();
        if dollar && chars[i] == '$' {
            let w = word(i + 1);
            let w = w.trim_end_matches(['.', '-']).to_string();
            if w.starts_with(char::is_alphabetic) {
                out.push_str(&format!("{{{{{}}}}}", var(w.trim_end_matches(".original"))));
                i += 1 + w.chars().count();
                continue;
            }
        }
        if !dollar && chars[i] == '{' && chars.get(i + 1) != Some(&'{') && (i == 0 || chars[i - 1] != '{') {
            let w = word(i + 1);
            if w.starts_with(char::is_alphabetic) && chars.get(i + 1 + w.chars().count()) == Some(&'}') {
                out.push_str(&format!("{{{{{}}}}}", var(&w)));
                i += 2 + w.chars().count();
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// A name that our expressions can use.
fn var(name: &str) -> String {
    let clean: String = name.trim().chars().map(|c| if openbot_core::expr::is_name_char(c) && c != '.' { c } else { '_' }).collect();
    if clean.starts_with(|c: char| c.is_alphabetic() || c == '_') {
        clean
    } else {
        format!("v_{clean}")
    }
}

/// How a field type on another platform is asked here.
fn expects(kind: &str) -> String {
    let k = kind.to_lowercase();
    let k = k.trim_start_matches("@sys.").trim_start_matches('@');
    match k {
        "number" | "number-integer" | "cardinal" | "ordinal" | "age" | "percentage" | "integer" | "float" | "number input" => "number",
        "date" | "date-time" | "date-period" | "date input" => "date",
        "time" | "time-period" => "time",
        "email" | "email input" => "email",
        "phone-number" | "phone number input" | "phonenumber" => "phone",
        "url" | "url input" => "url",
        "rating input" => "rating",
        "file input" => "file",
        "location" | "address" => "text",
        "bool" | "boolean" => "yesno",
        _ => "text",
    }
    .into()
}

// ---- Questions and answers ---------------------------------------------------------------------

/// A list with a question and an answer on each line. More languages can stand in more columns, such
/// as `question_kn` and `answer_kn`.
fn faq(d: &mut Draft, rows: Vec<Vec<String>>, packs: &Packs) -> Result<()> {
    let mut rows = rows.into_iter();
    let head: Vec<String> = rows.next().unwrap_or_default().iter().map(|h| fold(h).trim().to_string()).collect();
    let is =
        |h: &str, words: &[&str]| words.iter().any(|w| h == *w || h.starts_with(&format!("{w}_")) || h.starts_with(&format!("{w} ")) || h.starts_with(&format!("{w}s")));
    let asks = ["question", "query", "utterance", "phrase", "intent", "प्रश्न", "ಪ್ರಶ್ನೆ", "প্ৰশ্ন"];
    let replies = ["answer", "response", "reply", "text", "उत्तर", "ಉತ್ತರ", "উত্তৰ"];
    let mut q: Vec<usize> = (0..head.len()).filter(|i| is(&head[*i], &asks)).collect();
    let mut a: Vec<usize> = (0..head.len()).filter(|i| is(&head[*i], &replies) && !q.contains(i)).collect();
    let mut body: Vec<Vec<String>> = rows.collect();
    if q.is_empty() || a.is_empty() {
        // No headings: the first column asks, the second answers.
        if head.len() < 2 {
            return Err(Error::bad("The file needs a column with questions and one with answers."));
        }
        (q, a) = (vec![0], vec![1]);
        if !["question", "answer"].contains(&head[0].as_str()) {
            body.insert(0, head);
        }
    }
    let known: Vec<&str> = packs.all().map(|p| p.code.as_str()).collect();
    let mut languages: Vec<String> = vec![];
    let mut pairs: Vec<(Vec<String>, L10n)> = Vec::new();
    for r in &body {
        let cell = |i: &usize| r.get(*i).map(|c| c.trim().to_string()).filter(|c| !c.is_empty());
        let phrases: Vec<String> =
            q.iter().filter_map(cell).flat_map(|c| c.split(['|', '\n']).map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect::<Vec<_>>()).collect();
        let mut answer = L10n::new();
        for text in a.iter().filter_map(cell) {
            let lang = detect::language(&text, &known, "en", packs).unwrap_or("en").to_string();
            if !languages.contains(&lang) {
                languages.push(lang.clone());
            }
            answer.entry(lang).or_insert(text);
        }
        if phrases.is_empty() || answer.is_empty() {
            continue;
        }
        match pairs.iter_mut().find(|p| p.1 == answer) {
            Some(p) => p.0.extend(phrases),
            None => pairs.push((phrases, answer)),
        }
    }
    if pairs.is_empty() {
        return Err(Error::bad("There are no questions with answers in this file."));
    }
    let first = if languages.iter().any(|l| l == "en") { "en".to_string() } else { languages[0].clone() };
    d.languages(&first, languages);
    let lang = d.lang();
    let hello = d.say(MAIN, "Greeting", vec![l10n(&lang, if lang == "en" { "Hello! What would you like to know?" } else { "👋" })]);
    d.wire("start", "next", &hello);
    if pairs.len() > 60 {
        // Too many for topics on a canvas: they become a document that the bot searches.
        for (n, (phrases, answer)) in pairs.iter().enumerate() {
            for text in answer.values() {
                d.chunks.push(Chunk {
                    doc: "faq".into(),
                    name: "Questions and answers".into(),
                    head: phrases.join(" / "),
                    text: text.clone(),
                    page: Some(n as u32 + 1),
                    ..Default::default()
                });
            }
        }
        d.docs.push(Doc { id: "faq".into(), name: "Questions and answers".into(), size: 0, pages: pairs.len() as i64, ..Default::default() });
        let look = d.add(MAIN, "Look it up", Kind::Ai(Ai { start: "wait".into(), grounded: true, keep_going: true, ..Default::default() }));
        d.wire(&hello, "next", &look);
        d.note(format!("{} answers are kept as a document that the bot searches. Change them under Documents.", pairs.len()));
        return Ok(());
    }
    let mut intents = Vec::new();
    let mut answers = Vec::new();
    for (n, (phrases, answer)) in pairs.into_iter().enumerate() {
        let id = format!("t{n}");
        intents.push(Intent { id: id.clone(), label: openbot_core::engine::clip(&phrases[0], 40), phrases });
        answers.push((id, answer));
    }
    let topics = d.add(MAIN, "Questions", Kind::Route(Route { intents, ..Default::default() }));
    d.wire(&hello, "next", &topics);
    for (id, answer) in answers {
        let m = d.say(MAIN, "", vec![answer]);
        d.wire(&topics, &id, &m);
        d.wire(&m, "next", &topics);
    }
    let sorry = d.say(MAIN, "Not understood", vec![l10n(&lang, if lang == "en" { "Sorry, I don't know that yet. Could you ask in other words?" } else { "🤔" })]);
    d.wire(&topics, "else", &sorry);
    d.wire(&sorry, "next", &topics);
    Ok(())
}

// ---- Dialogflow ES -----------------------------------------------------------------------------

fn dialogflow(d: &mut Draft, files: &Files) {
    let json = |k: &str| files.get(k).and_then(|f| serde_json::from_slice::<Value>(f).ok());
    let stem = |k: &str| k.rsplit('/').next().unwrap_or(k).trim_end_matches(".json").to_string();
    let agent = files.keys().find(|k| k.ends_with("agent.json")).and_then(|k| json(k)).unwrap_or_default();
    let more = agent["supportedLanguages"].as_array().into_iter().flatten().map(to_text).collect();
    d.languages(agent["language"].as_str().unwrap_or("en"), more);
    if let Some(name) = agent["displayName"].as_str().or(agent["googleAssistant"]["project"].as_str()).filter(|n| !n.is_empty()) {
        d.bot.name = name.into();
    }
    // Entities: the things people name.
    let mut entity_ids: HashMap<String, String> = HashMap::new();
    for k in files.keys().filter(|k| k.contains("entities/") && !k.contains("_entries_")) {
        let Some(def) = json(k) else { continue };
        let name = def["name"].as_str().map_or_else(|| stem(k), String::from);
        let mut entity = Entity { name: var(&name), values: vec![] };
        for e in files.keys().filter(|e| e.contains(&format!("entities/{}_entries_", stem(k)))) {
            let lang = stem(e).rsplit('_').next().unwrap_or("en").split('-').next().unwrap_or("en").to_string();
            for v in json(e).and_then(|v| v.as_array().cloned()).unwrap_or_default() {
                let value = to_text(&v["value"]);
                let words: Vec<String> = v["synonyms"].as_array().into_iter().flatten().map(to_text).filter(|w| *w != value).collect();
                match entity.values.iter_mut().find(|x| x.value == value) {
                    Some(x) => {
                        x.label.insert(lang.clone(), value);
                        x.words.extend(words);
                    }
                    None => entity.values.push(EntityValue { value: value.clone(), label: l10n(&lang, value), words }),
                }
            }
        }
        if !entity.values.is_empty() {
            let id = format!("e{}", d.bot.entities.len() + 1);
            entity_ids.insert(name.to_lowercase(), id.clone());
            d.bot.entities.insert(id, entity);
        }
    }
    let name_of = |d: &Draft, meta: &str| entity_ids.get(&meta.trim_start_matches('@').to_lowercase()).and_then(|id| d.bot.entities.get(id)).map(|e| e.name.clone());

    struct Found {
        id: String,
        name: String,
        parent: String,
        def: Value,
        phrases: Vec<String>,
    }
    let mut all: Vec<Found> = Vec::new();
    for k in files.keys().filter(|k| k.contains("intents/") && !k.contains("_usersays_")) {
        let Some(def) = json(k) else { continue };
        let mut phrases = Vec::new();
        for u in files.keys().filter(|u| u.contains(&format!("intents/{}_usersays_", stem(k)))) {
            for say in json(u).and_then(|v| v.as_array().cloned()).unwrap_or_default() {
                let text: String = say["data"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|p| match p["meta"].as_str().and_then(|m| name_of(d, m)) {
                        Some(entity) => format!("@{entity}"),
                        None => to_text(&p["text"]),
                    })
                    .collect();
                if !text.trim().is_empty() {
                    phrases.push(text.trim().to_string());
                }
            }
        }
        all.push(Found { id: to_text(&def["id"]), name: def["name"].as_str().map_or_else(|| stem(k), String::from), parent: to_text(&def["parentId"]), def, phrases });
    }
    all.sort_by(|a, b| a.name.cmp(&b.name));

    let has_event = |f: &Found, e: &str| f.def["events"].as_array().is_some_and(|a| a.iter().any(|x| x["name"] == e));
    // Follow-ups wait for an answer to their parent; everything else is a topic of its own.
    let children = |id: &str| all.iter().filter(|f| !id.is_empty() && f.parent == id).collect::<Vec<_>>();
    let topics_for = |list: &[&Found]| {
        list.iter()
            .filter(|f| f.def["fallbackIntent"] != true && !f.phrases.is_empty())
            .map(|f| Intent { id: format!("i{}", all.iter().position(|x| x.id == f.id).unwrap_or(0)), label: f.name.clone(), phrases: f.phrases.clone() })
            .collect::<Vec<_>>()
    };
    let top: Vec<&Found> = all.iter().filter(|f| f.parent.is_empty() || !all.iter().any(|x| x.id == f.parent)).collect();
    let main = d.add(MAIN, "What is it about?", Kind::Route(Route { intents: topics_for(&top), ..Default::default() }));
    let again = d.add(MAIN, "Another topic?", Kind::Route(Route { intents: topics_for(&top), wait: false, ..Default::default() }));
    for i in topics_for(&top) {
        // Filled in below, once each topic has its first step.
        let _ = i;
    }

    // Each intent becomes its questions and its reply.
    let mut first: HashMap<String, String> = HashMap::new();
    let mut last: HashMap<String, String> = HashMap::new();
    for f in &all {
        let response = &f.def["responses"][0];
        let mut chain: Vec<String> = Vec::new();
        let mut fields = Vec::new();
        for p in response["parameters"].as_array().into_iter().flatten() {
            let prompts: L10n = p["prompts"].as_array().into_iter().flatten().fold(L10n::new(), |mut m, x| {
                m.entry(x["lang"].as_str().unwrap_or("en").split('-').next().unwrap_or("en").into()).or_insert(to_text(&x["value"]));
                m
            });
            if p["required"] == true && !prompts.is_empty() {
                let kind = to_text(&p["dataType"]);
                let expect = entity_ids.get(&kind.trim_start_matches('@').to_lowercase()).map_or_else(|| expects(&kind), |id| format!("entity:{id}"));
                fields.push(Question { id: format!("f{}", fields.len() + 1), text: prompts, expect, var: var(&to_text(&p["name"])), ..Default::default() });
            }
        }
        if !fields.is_empty() {
            chain.push(d.add(MAIN, &f.name, Kind::Form(Form { fields, ..Default::default() })));
        }
        if f.def["webhookUsed"] == true || f.def["webhookForSlotFilling"] == true {
            chain.push(d.add(MAIN, &format!("{}: web service", f.name), Kind::Api(Api { method: "POST".into(), ..Default::default() })));
            d.note(format!("\"{}\" calls a web service (fulfilment). Fill in the address in its API step.", f.name));
        }
        // Every language's variants, side by side.
        let mut texts: Vec<L10n> = Vec::new();
        let mut buttons: Vec<Choice> = Vec::new();
        let mut later: Vec<(String, L10n)> = Vec::new();
        for m in response["messages"].as_array().into_iter().flatten() {
            let lang = m["lang"].as_str().unwrap_or("en").split('-').next().unwrap_or("en").to_string();
            if m["platform"].as_str().is_some_and(|p| !p.is_empty()) {
                d.note("Replies made for one messaging app only were left out.");
                continue;
            }
            match to_text(&m["type"]).as_str() {
                "0" => {
                    let list = if m["speech"].is_array() { m["speech"].as_array().cloned().unwrap_or_default() } else { vec![m["speech"].clone()] };
                    for (n, t) in list.iter().map(to_text).filter(|t| !t.trim().is_empty()).enumerate() {
                        let t = fill_ins(&t, true);
                        match texts.get_mut(n).filter(|x| !x.contains_key(&lang)) {
                            Some(x) => {
                                x.insert(lang.clone(), t);
                            }
                            None => texts.push(l10n(&lang, t)),
                        }
                    }
                }
                "2" => {
                    for (n, r) in m["replies"].as_array().into_iter().flatten().enumerate() {
                        buttons.push(Choice { id: format!("c{n}"), label: l10n(&lang, to_text(r)), ..Default::default() });
                    }
                }
                "3" => later.push((to_text(&m["imageUrl"]), L10n::new())),
                "4" => d.note(format!("\"{}\" has a custom payload, which was left out.", f.name)),
                _ => d.note(format!("\"{}\" has a card, which was left out.", f.name)),
            }
        }
        if !texts.is_empty() || buttons.is_empty() && chain.is_empty() {
            let texts = if texts.is_empty() { vec![l10n(&d.lang(), "")] } else { texts };
            chain.push(d.say(MAIN, &f.name, texts));
        }
        for (image, _) in later {
            chain.push(d.add(MAIN, "", Kind::Message(Message { image, ..Default::default() })));
        }
        for w in chain.windows(2) {
            d.wire(&w[0], "next", &w[1]);
        }
        let (a, z) = (chain[0].clone(), chain[chain.len() - 1].clone());
        // What was said may continue with follow-ups; otherwise it is the next topic.
        let kids = children(&f.id);
        let ends = f.def["responses"][0]["resetContexts"] == true && f.def["endInteraction"] == true;
        if f.def["endInteraction"] == true || ends {
            let end = d.add(MAIN, "", Kind::End(End::default()));
            d.wire(&z, "next", &end);
        } else if topics_for(&kids).is_empty() {
            d.wire(&z, "next", &main);
        } else {
            let ask = d.add(
                MAIN,
                &format!("After {}", f.name),
                Kind::Route(Route { intents: topics_for(&kids), suggest: buttons.iter().map(|b| b.label.clone()).collect(), ..Default::default() }),
            );
            d.wire(&z, "next", &ask);
            d.wire(&ask, "else", &again);
        }
        first.insert(f.id.clone(), a);
        last.insert(f.id.clone(), z);
    }
    // Now every topic leads to its intent.
    let routes: Vec<(String, Vec<String>)> = d
        .bot
        .nodes
        .values()
        .filter_map(|n| if let Kind::Route(r) = &n.kind { Some((n.id.clone(), r.intents.iter().map(|i| i.id.clone()).collect())) } else { None })
        .collect();
    for (route, ids) in routes {
        for id in ids {
            let target = id[1..].parse::<usize>().ok().and_then(|n| first.get(&all.get(n)?.id).cloned());
            if let Some(target) = target {
                d.wire(&route, &id, &target);
            }
        }
    }
    let hello = all.iter().find(|f| has_event(f, "WELCOME") || has_event(f, "Welcome")).and_then(|f| first.get(&f.id).cloned());
    d.wire("start", "next", hello.as_deref().unwrap_or(&main));
    let sorry = top.iter().find(|f| f.def["fallbackIntent"] == true).and_then(|f| first.get(&f.id).cloned());
    let sorry = sorry.unwrap_or_else(|| {
        let id = d.say(MAIN, "Not understood", vec![l10n(&d.lang(), "Sorry, could you say that again?")]);
        d.wire(&id, "next", &main);
        id
    });
    d.wire(&main, "else", &sorry);
    d.wire(&again, "else", &sorry);
}

// ---- Rasa --------------------------------------------------------------------------------------

fn rasa(d: &mut Draft, files: &Files, packs: &Packs) -> Result<()> {
    let mut whole: Map<String, Value> = Map::new();
    for (k, f) in files.iter().filter(|(k, _)| k.ends_with(".yml") || k.ends_with(".yaml")) {
        let v: Value = serde_yaml_ng::from_slice(f).map_err(|e| Error::bad(format!("{k} can't be read: {e}")))?;
        for (key, v) in v.as_object().cloned().unwrap_or_default() {
            match (whole.get_mut(&key), v) {
                (Some(Value::Array(a)), Value::Array(b)) => a.extend(b),
                (Some(Value::Object(a)), Value::Object(b)) => a.extend(b),
                (_, v) => {
                    whole.insert(key, v);
                }
            }
        }
    }
    let list = |k: &str| whole.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    if list("nlu").is_empty() && !whole.contains_key("responses") {
        return Err(Error::bad("There are no examples or responses in these files. Zip the project with its data folder and domain.yml."));
    }
    // Examples are written as a list inside a text: "- hello [Asha](name)".
    let mut phrases: Vec<(String, Vec<String>)> = Vec::new();
    let mut lookups: Vec<(String, Vec<String>)> = Vec::new();
    for item in list("nlu") {
        let lines: Vec<String> =
            to_text(&item["examples"]).lines().filter_map(|l| l.trim().strip_prefix("- ").map(|l| l.trim().to_string())).filter(|l| !l.is_empty()).collect();
        if let Some(name) = item["intent"].as_str() {
            phrases.push((name.into(), lines.iter().map(|l| plain(l)).collect()));
        } else if let Some(name) = item["lookup"].as_str() {
            lookups.push((name.into(), lines));
        } else if item.get("regex").is_some() {
            d.note("Regular expressions for entities were left out.");
        }
    }
    let known: Vec<&str> = packs.all().map(|p| p.code.as_str()).collect();
    let sample = phrases.iter().flat_map(|p| &p.1).take(40).cloned().collect::<Vec<_>>().join(". ");
    let lang = whole.get("language").and_then(Value::as_str).map(String::from);
    let lang = lang.or_else(|| detect::language(&sample, &known, "en", packs).map(String::from)).unwrap_or("en".into());
    d.languages(&lang, vec![]);
    let lang = d.lang();
    for (name, values) in lookups {
        let id = format!("e{}", d.bot.entities.len() + 1);
        d.bot.entities.insert(
            id,
            Entity { name: var(&name), values: values.into_iter().map(|v| EntityValue { value: v.clone(), label: l10n(&lang, v), words: vec![] }).collect() },
        );
    }
    let responses = whole.get("responses").and_then(Value::as_object).cloned().unwrap_or_default();
    let forms = whole.get("forms").and_then(Value::as_object).cloned().unwrap_or_default();
    let paths: Vec<Value> = list("rules").into_iter().chain(list("stories")).collect();
    let intents: Vec<Intent> = phrases
        .iter()
        .filter(|p| !p.1.is_empty())
        .enumerate()
        .map(|(n, (name, list))| Intent { id: format!("i{n}"), label: name.replace(['_', '/'], " "), phrases: list.clone() })
        .collect();
    let names: Vec<String> = phrases.iter().filter(|p| !p.1.is_empty()).map(|p| p.0.clone()).collect();
    let topics = d.add(MAIN, "What is it about?", Kind::Route(Route { intents, ..Default::default() }));
    let start_of = |name: &str| {
        paths.iter().find_map(|p| {
            let steps = p["steps"].as_array()?;
            let at = steps.iter().position(|s| s.get("intent").is_some())?;
            (steps[at]["intent"] == name).then(|| steps[at + 1..].iter().take_while(|s| s.get("intent").is_none() && s.get("or").is_none()).cloned().collect::<Vec<_>>())
        })
    };
    for (n, name) in names.iter().enumerate() {
        let Some(steps) = start_of(name) else {
            let answer = responses.get(&format!("utter_{name}")).map(|_| vec![json!({ "action": format!("utter_{name}") })]);
            match answer {
                Some(steps) => rasa_path(d, &topics, &format!("i{n}"), &steps, &responses, &forms, &lang),
                None => d.note(format!("No rule or story starts with \"{name}\", so its topic leads nowhere yet.")),
            }
            continue;
        };
        rasa_path(d, &topics, &format!("i{n}"), &steps, &responses, &forms, &lang);
    }
    let hello = ["utter_greet", "utter_welcome", "utter_hello"].iter().find_map(|k| responses.get(*k));
    match hello {
        Some(r) => {
            let m = d.say(MAIN, "Greeting", rasa_texts(r, &lang));
            d.wire("start", "next", &m);
            d.wire(&m, "next", &topics);
        }
        None => d.wire("start", "next", &topics),
    }
    let sorry = ["utter_default", "utter_fallback", "utter_please_rephrase", "utter_ask_rephrase"].iter().find_map(|k| responses.get(*k));
    let texts = sorry.map_or_else(|| vec![l10n(&lang, "Sorry, could you say that again?")], |r| rasa_texts(r, &lang));
    let sorry = d.say(MAIN, "Not understood", texts);
    d.wire(&topics, "else", &sorry);
    d.wire(&sorry, "next", &topics);
    if paths.iter().any(|p| p["steps"].as_array().is_some_and(|s| s.iter().filter(|x| x.get("intent").is_some()).count() > 1)) {
        d.note("Stories with several turns were cut after the first reply. Add the later turns by hand.");
    }
    Ok(())
}

/// "[Asha](name)" and "[Asha]{"entity": "name"}" without the marks.
fn plain(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(a) = rest.find('[') {
        let Some(b) = rest[a..].find(']').map(|b| a + b) else { break };
        out.push_str(&rest[..a]);
        out.push_str(&rest[a + 1..b]);
        rest = &rest[b + 1..];
        for (open, close) in [('(', ')'), ('{', '}')] {
            if rest.starts_with(open) {
                rest = rest.find(close).map_or("", |c| &rest[c + 1..]);
            }
        }
    }
    out + rest
}

fn rasa_texts(r: &Value, lang: &str) -> Vec<L10n> {
    r.as_array().into_iter().flatten().filter_map(|v| v["text"].as_str()).map(|t| l10n(lang, fill_ins(t.trim(), false))).collect()
}

fn rasa_path(d: &mut Draft, from: &str, port: &str, steps: &[Value], responses: &Map<String, Value>, forms: &Map<String, Value>, lang: &str) {
    let (mut at, mut out) = (from.to_string(), port.to_string());
    for s in steps {
        let action = s["action"].as_str().or(s["active_loop"].as_str()).unwrap_or("").to_string();
        let id = if let Some(r) = responses.get(&action) {
            let first = &r[0];
            let buttons: Vec<Choice> = first["buttons"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(n, b)| Choice { id: format!("c{n}"), label: l10n(lang, to_text(&b["title"])), ..Default::default() })
                .collect();
            if buttons.is_empty() {
                let image = to_text(&first["image"]);
                d.add(MAIN, &action, Kind::Message(Message { texts: rasa_texts(r, lang), image, ..Default::default() }))
            } else {
                d.note(format!("\"{action}\" offers buttons. Choose where each one leads."));
                d.add(
                    MAIN,
                    &action,
                    Kind::Question(Question {
                        text: rasa_texts(r, lang).pop().unwrap_or_default(),
                        expect: "choice".into(),
                        choices: buttons,
                        var: "choice".into(),
                        ..Default::default()
                    }),
                )
            }
        } else if let Some(f) = forms.get(&action) {
            let slots = f["required_slots"].as_array().map(|a| a.iter().map(to_text).collect::<Vec<_>>());
            let slots = slots.or_else(|| f["required_slots"].as_object().map(|m| m.keys().cloned().collect())).unwrap_or_default();
            let fields = slots.iter().enumerate().map(|(n, slot)| {
                let ask = responses.get(&format!("utter_ask_{action}_{slot}")).or_else(|| responses.get(&format!("utter_ask_{slot}")));
                let text = ask.and_then(|r| rasa_texts(r, lang).into_iter().next()).unwrap_or_else(|| l10n(lang, format!("{}?", slot.replace('_', " "))));
                let kind = ["email", "phone", "date", "time", "number"].into_iter().find(|k| slot.contains(k)).unwrap_or("text");
                Question { id: format!("f{n}"), text, expect: kind.into(), var: var(slot), ..Default::default() }
            });
            d.add(MAIN, &action, Kind::Form(Form { fields: fields.collect(), ..Default::default() }))
        } else if action.is_empty() || action == "action_listen" || action == "action_deactivate_loop" || s.get("active_loop").is_some() {
            continue;
        } else if ["action_restart", "action_session_start"].contains(&action.as_str()) {
            d.add(MAIN, &action, Kind::End(End::default()))
        } else {
            d.note(format!("The custom action \"{action}\" runs Python code. Its place is held by a code step for you to fill in."));
            d.add(MAIN, &action, Kind::Code(Code { code: format!("// {action} did this in Rasa.\n"), ..Default::default() }))
        };
        d.wire(&at, &out, &id);
        (at, out) = (id, "next".into());
    }
    if at != from && !matches!(d.bot.nodes.get(&at).map(|n| &n.kind), Some(Kind::End(_))) {
        d.wire(&at, "next", from);
    }
}

// ---- Botpress 12 -------------------------------------------------------------------------------

fn botpress(d: &mut Draft, files: &Files) {
    let json = |k: &str| files.get(k).and_then(|f| serde_json::from_slice::<Value>(f).ok());
    let base = |k: &str| k.rsplit('/').next().unwrap_or(k).to_string();
    let config = files.keys().find(|k| k.ends_with("bot.config.json")).and_then(|k| json(k)).unwrap_or_default();
    if let Some(name) = config["name"].as_str() {
        d.bot.name = name.into();
    }
    let langs = config["languages"].as_array().into_iter().flatten().map(to_text).collect();
    d.languages(config["defaultLanguage"].as_str().unwrap_or("en"), langs);
    let lang = d.lang();

    // Everything the bot says is kept apart from the flows, by id.
    let mut content: HashMap<String, (String, Value)> = HashMap::new();
    for k in files.keys().filter(|k| k.contains("content-elements/")) {
        for e in json(k).and_then(|v| v.as_array().cloned()).unwrap_or_default() {
            content.insert(to_text(&e["id"]), (base(k).trim_end_matches(".json").into(), e["formData"].clone()));
        }
    }
    let words = |form: &Value, key: &str| -> L10n {
        let mut out = L10n::new();
        for (k, v) in form.as_object().into_iter().flatten() {
            let (name, l) = k.split_once('$').unwrap_or((k, &lang));
            if name == key && v.is_string() {
                out.insert(l.into(), fill_ins(&mustache(v.as_str().unwrap_or("")), false));
            }
        }
        out
    };

    let flows: Vec<(String, Value)> = files.keys().filter(|k| k.ends_with(".flow.json")).filter_map(|k| Some((flow_name(k), json(k)?))).collect();
    let mut flow_ids: HashMap<String, String> = HashMap::new();
    for (name, _) in &flows {
        let id = if name == "main" { MAIN.to_string() } else { format!("f{}", flow_ids.len() + 1) };
        if id != MAIN {
            d.bot.flows.insert(id.clone(), FlowInfo { name: name.clone(), order: flow_ids.len() as f64, ..Default::default() });
            d.bot.nodes.insert(format!("{id}-start"), Node::new(&format!("{id}-start"), &id, Kind::Start(Start::default())));
        }
        flow_ids.insert(name.clone(), id);
    }
    for (name, def) in &flows {
        let flow = flow_ids[name].clone();
        let mut first: HashMap<String, String> = HashMap::new();
        let mut last: Vec<(String, Value)> = Vec::new();
        for n in def["nodes"].as_array().into_iter().flatten() {
            let title = to_text(&n["name"]);
            let mut chain: Vec<String> = Vec::new();
            for act in n["onEnter"].as_array().into_iter().flatten().map(to_text) {
                let id = if let Some(what) = act.strip_prefix("say ") {
                    let key = what.split_whitespace().next().unwrap_or("").trim_start_matches("#!");
                    let Some((kind, form)) = content.get(key) else { continue };
                    let text = words(form, "text");
                    let choices: Vec<Choice> =
                        form.as_object().into_iter().flatten().filter(|(k, _)| k.starts_with("choices")).fold(Vec::new(), |mut out: Vec<Choice>, (k, v)| {
                            let l = k.split_once('$').map_or(lang.as_str(), |x| x.1);
                            for (i, c) in v.as_array().into_iter().flatten().enumerate() {
                                if out.len() <= i {
                                    out.push(Choice { id: format!("c{i}"), value: to_text(&c["value"]), ..Default::default() });
                                }
                                out[i].label.insert(l.into(), to_text(&c["title"]));
                            }
                            out
                        });
                    if !choices.is_empty() {
                        let ask = Question { text, expect: "choice".into(), choices, var: "choice".into(), ..Default::default() };
                        d.add(&flow, &title, Kind::Question(ask))
                    } else if kind.contains("image") {
                        let image = form.as_object().into_iter().flatten().find(|(k, _)| k.starts_with("image")).map(|(_, v)| to_text(v)).unwrap_or_default();
                        d.note("Pictures have to be added again: they are not part of the flow.");
                        d.add(
                            &flow,
                            &title,
                            Kind::Message(Message {
                                image: if image.starts_with("http") { image } else { String::new() },
                                texts: vec![words(form, "title")],
                                ..Default::default()
                            }),
                        )
                    } else {
                        let mut texts = vec![text];
                        for (k, v) in form.as_object().into_iter().flatten().filter(|(k, _)| k.starts_with("variations")) {
                            let l = k.split_once('$').map_or(lang.as_str(), |x| x.1);
                            texts.extend(v.as_array().into_iter().flatten().map(|t| l10n(l, fill_ins(&mustache(&to_text(t)), false))));
                        }
                        d.say(&flow, &title, texts)
                    }
                } else {
                    let (what, args) = act.split_once(' ').unwrap_or((&act, "{}"));
                    let args: Value = serde_json::from_str(args).unwrap_or_default();
                    if what.ends_with("setVariable") {
                        let value = to_text(&args["value"]);
                        d.add(&flow, &title, Kind::Set(SetVars { items: vec![Assign { var: var(&to_text(&args["name"])), value: fill_ins(&mustache(&value), false) }] }))
                    } else {
                        d.note(format!("The action \"{what}\" in \"{name}\" is code. Its place is held by a code step for you to fill in."));
                        d.add(&flow, what, Kind::Code(Code { code: format!("// Botpress ran: {act}\n"), ..Default::default() }))
                    }
                };
                chain.push(id);
            }
            if chain.is_empty() {
                // A node that only decides where to go.
                chain.push(d.add(&flow, &title, Kind::Condition(Condition::default())));
            }
            for w in chain.windows(2) {
                d.wire(&w[0], "next", &w[1]);
            }
            first.insert(title, chain[0].clone());
            last.push((chain[chain.len() - 1].clone(), n["next"].clone()));
        }
        let begin = if flow == MAIN { "start".to_string() } else { format!("{flow}-start") };
        if let Some(id) = first.get(&to_text(&def["startNode"])) {
            d.wire(&begin, "next", id);
        }
        for (from, next) in last {
            let ways: Vec<Value> = next.as_array().cloned().unwrap_or_default();
            let mut open: Vec<(String, String)> = Vec::new();
            for w in &ways {
                let to = to_text(&w["node"]);
                let target = if to.is_empty() {
                    continue;
                } else if to == "END" || to == "end" {
                    d.add(&flow, "", Kind::End(End::default()))
                } else if to.starts_with('#') {
                    d.add(&flow, "Go back", Kind::End(End { back: true, ..Default::default() }))
                } else if let Some((file, _)) = to.split_once(".flow.json") {
                    let Some(target) = flow_ids.get(&flow_name(file)) else { continue };
                    if target == MAIN {
                        d.note("A jump back to the main flow became \"Go back\". Check that it still fits.");
                        d.add(&flow, "Go back", Kind::End(End { back: true, ..Default::default() }))
                    } else {
                        d.add(&flow, file, Kind::Flow(Call { flow: target.clone(), ..Default::default() }))
                    }
                } else {
                    let Some(id) = first.get(&to) else { continue };
                    id.clone()
                };
                open.push((to_text(&w["condition"]), target));
            }
            let sure = |c: &str| c.trim().is_empty() || c.trim() == "true" || c.trim() == "always";
            match &open[..] {
                [] => {}
                [(c, to)] if sure(c) => {
                    let empty = matches!(d.bot.nodes.get(&from).map(|n| &n.kind), Some(Kind::Condition(_)));
                    d.wire(&from, if empty { "else" } else { "next" }, to);
                }
                _ => {
                    let decide = if matches!(d.bot.nodes.get(&from).map(|n| &n.kind), Some(Kind::Condition(_))) {
                        from.clone()
                    } else {
                        let id = d.add(&flow, "Which way?", Kind::Condition(Condition::default()));
                        d.wire(&from, "next", &id);
                        id
                    };
                    let mut branches = Vec::new();
                    for (n, (c, to)) in open.iter().enumerate() {
                        if sure(c) {
                            d.wire(&decide, "else", to);
                            break;
                        }
                        branches.push(Branch { id: format!("b{n}"), label: openbot_core::engine::clip(c, 60), expr: condition(c) });
                        d.wire(&decide, &format!("b{n}"), to);
                    }
                    if branches.iter().any(|b| b.expr == "false") {
                        d.note(format!("Some conditions in \"{name}\" are JavaScript and have to be written again. Their steps show the original."));
                    }
                    if let Some(Kind::Condition(k)) = d.bot.nodes.get_mut(&decide).map(|n| &mut n.kind) {
                        k.branches = branches;
                    }
                }
            }
        }
    }
    // Questions and answers become a flow that is always listening.
    for k in files.keys().filter(|k| k.contains("qna/")) {
        let Some(v) = json(k) else { continue };
        let data = if v["data"].is_object() { &v["data"] } else { &v };
        if data["enabled"] == false {
            continue;
        }
        let phrases: Vec<String> =
            data["questions"].as_object().into_iter().flatten().flat_map(|(_, q)| q.as_array().cloned().unwrap_or_default()).map(|q| to_text(&q)).collect();
        let mut texts: Vec<L10n> = Vec::new();
        for (l, list) in data["answers"].as_object().into_iter().flatten() {
            for (n, a) in list.as_array().into_iter().flatten().enumerate() {
                match texts.get_mut(n) {
                    Some(t) => {
                        t.insert(l.clone(), to_text(a));
                    }
                    None => texts.push(l10n(l, to_text(a))),
                }
            }
        }
        if phrases.is_empty() || texts.is_empty() {
            continue;
        }
        let id = format!("q{}", d.n + 1);
        d.bot.flows.insert(id.clone(), FlowInfo { name: openbot_core::engine::clip(&phrases[0], 40), order: 1000.0 + d.n as f64, ..Default::default() });
        let start = d.add(&id, "", Kind::Start(Start { on: "phrases".into(), phrases, ..Default::default() }));
        let say = d.say(&id, "", texts);
        d.wire(&start, "next", &say);
    }
    // Intents without a flow of their own are kept as a topic step to wire up.
    let intents: Vec<Intent> = files
        .keys()
        .filter(|k| k.contains("intents/") && !base(k).starts_with("__qna"))
        .filter_map(|k| json(k))
        .enumerate()
        .map(|(n, v)| Intent {
            id: format!("i{n}"),
            label: to_text(&v["name"]),
            phrases: v["utterances"]
                .as_object()
                .into_iter()
                .flatten()
                .flat_map(|(_, u)| u.as_array().cloned().unwrap_or_default())
                .map(|u| plain(&to_text(&u)))
                .collect(),
        })
        .filter(|i| !i.phrases.is_empty())
        .collect();
    if !intents.is_empty() {
        d.add(MAIN, "Topics from Botpress", Kind::Route(Route { intents, ..Default::default() }));
        d.note("Your intents are in the step \"Topics from Botpress\". Connect it where the bot should ask what someone wants.");
    }
}

fn flow_name(path: &str) -> String {
    let p = path.split_once("flows/").map_or(path, |x| x.1);
    p.trim_end_matches(".flow.json").to_string()
}

/// `{{session.name}}` and `{{temp.name}}` without the place it was kept.
fn mustache(text: &str) -> String {
    ["session.", "temp.", "user.", "state.session.", "state.temp.", "state.user."]
        .iter()
        .fold(text.replace("{{{", "{{").replace("}}}", "}}"), |t, p| t.replace(&format!("{{{{{p}"), "{{"))
}

/// The simplest JavaScript conditions, in our own words. Others give `false` and keep their text as a label.
fn condition(js: &str) -> String {
    let c = js.trim().replace("===", "==").replace("!==", "!=").replace("&&", " and ").replace("||", " or ");
    let c = ["session.", "temp.", "user.", "state.session.", "state.temp.", "state.user."].iter().rev().fold(c, |t, p| t.replace(p, ""));
    let fine = !c.contains(['(', '`', ';', '=']) || (c.contains("==") && !c.contains(['(', '`', ';']));
    if fine && openbot_core::expr::parse(&c).is_ok() {
        c
    } else {
        "false".into()
    }
}

// ---- Typebot -----------------------------------------------------------------------------------

/// The words of a rich text, with bold and links as Markdown.
fn rich(v: &Value) -> String {
    let mut out = String::new();
    match v {
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                if i > 0 && x["type"].is_string() && !["a", "inline-variable", "variable"].contains(&x["type"].as_str().unwrap_or("")) {
                    out.push('\n');
                }
                out.push_str(&rich(x));
            }
        }
        Value::Object(o) => {
            if let Some(t) = o.get("text").and_then(Value::as_str) {
                let mark = if v["bold"] == true { "**" } else { "" };
                out.push_str(&if t.trim().is_empty() { t.to_string() } else { format!("{mark}{t}{mark}") });
            }
            if let Some(kids) = o.get("children") {
                let inner = rich(kids);
                out.push_str(&match v["url"].as_str() {
                    Some(url) if v["type"] == "a" => format!("[{inner}]({url})"),
                    _ => inner,
                });
            }
        }
        _ => {}
    }
    out
}

fn typebot(d: &mut Draft, v: &Value) {
    if let Some(name) = v["name"].as_str() {
        d.bot.name = name.into();
    }
    let lang = d.lang();
    let names: HashMap<String, String> = v["variables"].as_array().into_iter().flatten().map(|x| (to_text(&x["id"]), var(&to_text(&x["name"])))).collect();
    for x in v["variables"].as_array().into_iter().flatten().filter(|x| x["value"].is_string()) {
        d.bot.variables.insert(var(&to_text(&x["name"])), x["value"].clone());
    }
    // Names with spaces become names our expressions can use, wherever they appear.
    let text = |s: &str| {
        let mut out = s.to_string();
        for x in v["variables"].as_array().into_iter().flatten() {
            let name = to_text(&x["name"]);
            out = out.replace(&format!("{{{{{name}}}}}"), &format!("{{{{{}}}}}", var(&name)));
        }
        out
    };
    let name = |id: &Value| names.get(&to_text(id)).cloned().unwrap_or_default();
    let empty = vec![];
    let groups = v["groups"].as_array().unwrap_or(&empty);
    let mut first: HashMap<String, String> = HashMap::new();
    let mut by_block: HashMap<String, String> = HashMap::new();
    let mut wires: Vec<(String, String, String)> = Vec::new();
    for g in groups {
        let at = (g["graphCoordinates"]["x"].as_f64().unwrap_or(0.0), g["graphCoordinates"]["y"].as_f64().unwrap_or(0.0));
        let title = to_text(&g["title"]);
        let mut before: Option<String> = None;
        for (n, b) in g["blocks"].as_array().into_iter().flatten().enumerate() {
            let (kind, content, options) = (to_text(&b["type"]), &b["content"], &b["options"]);
            // Newer files put a set of items inside the content.
            let items = b["items"].as_array().cloned().unwrap_or_default();
            // The words before an input are its question.
            let step = match kind.as_str() {
                "text" => Kind::Message(Message {
                    texts: vec![l10n(&lang, text(&if content["richText"].is_array() { rich(&content["richText"]) } else { to_text(&content["plainText"]) }))],
                    ..Default::default()
                }),
                "image" => Kind::Message(Message { image: to_text(&content["url"]), ..Default::default() }),
                "video" | "audio" => {
                    let url = to_text(&content["url"]);
                    let link = kind == "video" && !url.ends_with(".mp4");
                    if link {
                        Kind::Message(Message { links: vec![Link { label: l10n(&lang, "▶"), url }], ..Default::default() })
                    } else {
                        Kind::Message(Message { image: format!("{kind}:{url}"), ..Default::default() })
                    }
                }
                "embed" => Kind::Message(Message { links: vec![Link { label: L10n::new(), url: to_text(&content["url"]) }], ..Default::default() }),
                "choice input" | "picture choice input" => {
                    let choices = items.iter().map(|i| Choice {
                        id: to_text(&i["id"]),
                        label: l10n(&lang, text(&to_text(if i["content"].is_string() { &i["content"] } else { &i["title"] }))),
                        image: to_text(&i["pictureSrc"]),
                        note: l10n(&lang, text(&to_text(&i["description"]))),
                        ..Default::default()
                    });
                    let several = options["isMultipleChoice"] == true;
                    Kind::Question(Question {
                        expect: if several { "choices" } else { "choice" }.into(),
                        choices: choices.collect(),
                        var: name(&options["variableId"]),
                        ..Default::default()
                    })
                }
                k if k.ends_with(" input") => {
                    let max = options["length"].as_u64().map(|n| n.to_string()).unwrap_or_default();
                    Kind::Question(Question {
                        expect: expects(k),
                        var: name(&options["variableId"]),
                        max: if k == "rating input" { max } else { to_text(&options["max"]) },
                        min: if k == "number input" { to_text(&options["min"]) } else { String::new() },
                        ..Default::default()
                    })
                }
                "Set variable" => {
                    let value = to_text(&options["expressionToEvaluate"]);
                    if value.contains(['(', ';', '=']) {
                        d.note(format!("\"{title}\" sets a value with JavaScript. Check it."));
                    }
                    Kind::Set(SetVars { items: vec![Assign { var: name(&options["variableId"]), value: text(&value) }] })
                }
                "Condition" => {
                    let branches = items.iter().map(|i| {
                        let content = &i["content"];
                        let joined = if content["logicalOperator"] == "OR" { " or " } else { " and " };
                        let parts: Vec<String> = content["comparisons"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|c| {
                                let (a, b) = (name(&c["variableId"]), format!("\"{}\"", to_text(&c["value"]).replace('"', "'")));
                                match c["comparisonOperator"].as_str().unwrap_or("") {
                                    "Not equal" | "Is not equal to" => format!("{a} != {b}"),
                                    "Contains" => format!("{a} contains {b}"),
                                    "Does not contain" => format!("not ({a} contains {b})"),
                                    "Greater than" => format!("number({a}) > number({b})"),
                                    "Less than" => format!("number({a}) < number({b})"),
                                    "Is set" => format!("not empty({a})"),
                                    "Is empty" => format!("empty({a})"),
                                    _ => format!("{a} == {b}"),
                                }
                            })
                            .collect();
                        Branch { id: to_text(&i["id"]), label: String::new(), expr: parts.join(joined) }
                    });
                    Kind::Condition(Condition { branches: branches.collect() })
                }
                "AB test" => {
                    let share = options["aPercent"].as_f64().unwrap_or(50.0);
                    let ways = items.iter().map(|i| {
                        let a = i["path"] == "a";
                        Way { id: to_text(&i["id"]), label: if a { "A" } else { "B" }.into(), share: if a { share } else { 100.0 - share } }
                    });
                    Kind::Split(Split { ways: ways.collect() })
                }
                "Wait" => Kind::Pause(Pause { seconds: to_text(&options["secondsToWaitFor"]).parse().unwrap_or(2.0), ..Default::default() }),
                "Code" | "script" => {
                    d.note(format!("\"{title}\" runs JavaScript made for the browser. Check that it still works here."));
                    Kind::Code(Code { code: to_text(&options["content"]), ..Default::default() })
                }
                "webhook" | "Webhook" | "HTTP request" => {
                    let w = if options["webhook"].is_object() { &options["webhook"] } else { b.get("webhook").unwrap_or(&Value::Null) };
                    let save = options["responseVariableMapping"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|m| Assign { var: name(&m["variableId"]), value: format!("={}", to_text(&m["bodyPath"]).replacen("data", "response", 1)) })
                        .collect();
                    let headers =
                        w["headers"].as_array().into_iter().flatten().map(|h| Header { name: to_text(&h["key"]), value: text(&to_text(&h["value"])) }).collect();
                    let method = w["method"].as_str().unwrap_or("GET").to_string();
                    Kind::Api(Api { method, url: text(&to_text(&w["url"])), headers, body: text(&to_text(&w["body"])), save, ..Default::default() })
                }
                "Email" | "email" => {
                    let to = options["recipients"].as_array().into_iter().flatten().map(to_text).collect::<Vec<_>>().join(", ");
                    Kind::Email(Email {
                        to: text(&to),
                        reply_to: text(&to_text(&options["replyTo"])),
                        subject: l10n(&lang, text(&to_text(&options["subject"]))),
                        text: l10n(&lang, text(&to_text(&options["body"]))),
                        ..Default::default()
                    })
                }
                "Redirect" => Kind::Message(Message { links: vec![Link { label: L10n::new(), url: text(&to_text(&options["url"])) }], ..Default::default() }),
                "Jump" => {
                    if let (Some(from), to) = (before.take(), to_text(&options["groupId"])) {
                        wires.push((from, "next".into(), to));
                    }
                    continue;
                }
                other => {
                    d.note(format!("\"{title}\" has a \"{other}\" block, which has no counterpart here and was left out."));
                    continue;
                }
            };
            // A question right after its words takes them over.
            if let (Kind::Question(q), Some(prev)) = (&step, &before) {
                let mut q = q.clone();
                let words = match d.bot.nodes.get(prev).map(|n| &n.kind) {
                    Some(Kind::Message(m)) if m.image.is_empty() && m.links.is_empty() => Some(m.texts[0].clone()),
                    _ => None,
                };
                if let Some(words) = words {
                    q.text = words;
                    if let Some(node) = d.bot.nodes.get_mut(prev) {
                        node.kind = Kind::Question(q);
                    }
                    by_block.insert(to_text(&b["id"]), prev.clone());
                    continue;
                }
            }
            let id = d.add(MAIN, if n == 0 { &title } else { "" }, step);
            if let Some(node) = d.bot.nodes.get_mut(&id) {
                (node.x, node.y) = (at.0 + n as f64 * 280.0, at.1);
            }
            by_block.insert(to_text(&b["id"]), id.clone());
            if let Some(prev) = &before {
                d.wire(prev, "next", &id);
            }
            first.entry(to_text(&g["id"])).or_insert_with(|| id.clone());
            before = Some(id);
        }
    }
    for e in v["edges"].as_array().into_iter().flatten() {
        let (from, to) = (&e["from"], &e["to"]);
        let target = to["blockId"].as_str().and_then(|b| by_block.get(b)).or_else(|| first.get(&to_text(&to["groupId"]))).cloned();
        let Some(target) = target else { continue };
        if from.get("eventId").is_some() || !by_block.contains_key(&to_text(&from["blockId"])) {
            d.wire("start", "next", &target);
            continue;
        }
        let source = by_block[&to_text(&from["blockId"])].clone();
        let port = match from["itemId"].as_str() {
            Some(item) => item.to_string(),
            None if matches!(d.bot.nodes.get(&source).map(|n| &n.kind), Some(Kind::Condition(_))) => "else".into(),
            None => "next".into(),
        };
        // An edge from a choice question as a whole counts for every choice without its own.
        let choices: Vec<String> = match d.bot.nodes.get(&source).map(|n| &n.kind) {
            Some(Kind::Question(q)) if port == "next" && q.expect == "choice" => q.choices.iter().map(|c| c.id.clone()).collect(),
            _ => vec![],
        };
        if choices.is_empty() {
            d.wire(&source, &port, &target);
        }
        for c in choices {
            if d.bot.next(&source, &c).is_none() {
                d.wire(&source, &c, &target);
            }
        }
    }
    for (from, port, group) in wires {
        if let Some(to) = first.get(&group).cloned() {
            d.wire(&from, &port, &to);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openbot_core::{lint, Engine, Event, Input};

    fn open(name: &str, body: &[u8]) -> (Bot, Vec<String>) {
        let (bundle, notes) = read(name, body, &Packs::default()).unwrap();
        bundle.bot.check().unwrap();
        (bundle.bot, notes)
    }

    fn zipped(files: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, text) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut zip, text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn chat(bot: &Bot, said: &[&str]) -> Vec<String> {
        let packs = Packs::default();
        let engine = Engine::new(bot, &packs, crate::runtime::clock(bot));
        let mut s = engine.session("s", "", 1);
        let inputs = [Input::Start].into_iter().chain(said.iter().map(|t| Input::Text { text: t.to_string() }));
        inputs
            .flat_map(|i| engine.advance(&mut s, i).events)
            .filter_map(|e| match e {
                Event::Message(m) if !m.text.is_empty() => Some(m.text),
                Event::Wait(w) if !w.choices.is_empty() => Some(format!("<{}>", w.choices.iter().map(|c| c.label.as_str()).collect::<Vec<_>>().join("|"))),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn questions_and_answers() {
        let (bot, _) = open(
            "Visitor questions.csv",
            "Question,Answer\nWhen do you open?|opening hours,At 9:30.\nHow much is a ticket?,95 rupees.\nWhat are your opening times?,At 9:30.\n".as_bytes(),
        );
        assert_eq!(bot.name, "Visitor questions");
        assert_eq!(chat(&bot, &["when are you open", "how much for a ticket"])[1..], ["At 9:30.", "95 rupees."]);
        let (bot, _) = open("a.csv", "question_en,answer_en,question_kn,answer_kn\nWhen do you open?,At 9:30.,ಯಾವಾಗ ತೆರೆಯುತ್ತದೆ?,ಬೆಳಗ್ಗೆ 9:30ಕ್ಕೆ.\n".as_bytes());
        assert_eq!(bot.languages, ["en", "kn"]);
        assert_eq!(chat(&bot, &["ಯಾವಾಗ ತೆರೆಯುತ್ತದೆ"]).last().unwrap(), "ಬೆಳಗ್ಗೆ 9:30ಕ್ಕೆ.");
        assert!(read("a.csv", b"one\ntwo", &Packs::default()).is_err());
    }

    #[test]
    fn dialogflow_agents() {
        let zip = zipped(&[
            ("agent.json", r#"{"description":"","language":"en","supportedLanguages":["hi"]}"#),
            ("entities/hall.json", r#"{"id":"1","name":"hall"}"#),
            ("entities/hall_entries_en.json", r#"[{"value":"Engine Hall","synonyms":["Engine Hall","engines"]},{"value":"Dome","synonyms":["planetarium"]}]"#),
            (
                "intents/Welcome.json",
                r#"{"id":"w","name":"Welcome","events":[{"name":"WELCOME"}],"responses":[{"messages":[{"type":"0","lang":"en","speech":["Hello!"]}]}]}"#,
            ),
            ("intents/Fallback.json", r#"{"id":"f","name":"Fallback","fallbackIntent":true,"responses":[{"messages":[{"type":"0","lang":"en","speech":["Pardon?"]}]}]}"#),
            (
                "intents/Where.json",
                r#"{"id":"a","name":"Where","responses":[{"parameters":[{"name":"hall","dataType":"@hall"}],"messages":[{"type":0,"lang":"en","speech":"The $hall is upstairs."}]}]}"#,
            ),
            ("intents/Where_usersays_en.json", r#"[{"data":[{"text":"where is the "},{"text":"dome","meta":"@hall","alias":"hall"}]}]"#),
            (
                "intents/Book.json",
                r#"{"id":"b","name":"Book","responses":[{"parameters":[{"name":"number","dataType":"@sys.number","required":true,"prompts":[{"lang":"en","value":"How many?"}]}],"messages":[{"type":"0","lang":"en","speech":["Booked $number. Need a guide?"]}]}]}"#,
            ),
            ("intents/Book_usersays_en.json", r#"[{"data":[{"text":"I want to book tickets"}]}]"#),
            (
                "intents/Book - yes.json",
                r#"{"id":"y","parentId":"b","name":"Book - yes","responses":[{"messages":[{"type":"0","lang":"en","speech":["A guide will come."]}]}]}"#,
            ),
            ("intents/Book - yes_usersays_en.json", r#"[{"data":[{"text":"yes please"}]}]"#),
        ]);
        let (bot, notes) = open("museum.zip", &zip);
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(bot.languages, ["en", "hi"]);
        assert_eq!(
            chat(&bot, &["where is the planetarium", "book tickets", "three", "yes please", "gibberish xyz"]),
            ["Hello!", "The Dome is upstairs.", "How many?", "Booked 3. Need a guide?", "A guide will come.", "Pardon?"]
        );
        assert!(lint::check(&bot).iter().all(|i| !i.error), "{:?}", lint::check(&bot));
    }

    #[test]
    fn rasa_projects() {
        let zip = zipped(&[
            ("data/nlu.yml", "version: \"3.1\"\nnlu:\n- intent: ask_price\n  examples: |\n    - how much is a [ticket](item)\n    - price please\n- intent: feedback\n  examples: |\n    - I want to give feedback\n"),
            ("data/rules.yml", "rules:\n- rule: price\n  steps:\n  - intent: ask_price\n  - action: utter_price\n- rule: feedback\n  steps:\n  - intent: feedback\n  - action: feedback_form\n  - active_loop: feedback_form\n  - action: action_store\n"),
            ("domain.yml", "intents: [ask_price, feedback]\nforms:\n  feedback_form:\n    required_slots: [visitor_name]\nresponses:\n  utter_greet:\n  - text: Hi there\n  utter_price:\n  - text: 95 rupees, {visitor_name}\n  utter_ask_visitor_name:\n  - text: Your name?\n"),
        ]);
        let (bot, notes) = open("rasa.zip", &zip);
        assert_eq!(chat(&bot, &["the price please", "give feedback"]), ["Hi there", "95 rupees, ", "Your name?"]);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("action_store"));
    }

    #[test]
    fn botpress_bots() {
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
        for (name, text) in [
            ("bot.config.json", r#"{"name":"Helper","defaultLanguage":"en","languages":["en","fr"]}"#),
            (
                "content-elements/builtin_text.json",
                r#"[{"id":"builtin_text-a","formData":{"text$en":"Hello {{session.name}}","text$fr":"Bonjour","variations$en":[]}},{"id":"builtin_text-b","formData":{"text$en":"Bye"}}]"#,
            ),
            (
                "content-elements/builtin_single-choice.json",
                r#"[{"id":"builtin_single-choice-c","formData":{"text$en":"Which?","choices$en":[{"title":"One","value":"1"},{"title":"Two","value":"2"}]}}]"#,
            ),
            (
                "flows/main.flow.json",
                r#"{"startNode":"entry","nodes":[{"name":"entry","onEnter":["say #!builtin_text-a"],"next":[{"condition":"true","node":"ask"}]},{"name":"ask","onEnter":["say #!builtin_single-choice-c"],"next":[{"condition":"temp.x === 'a'","node":"entry"},{"condition":"true","node":"more/bye.flow.json"}]}]}"#,
            ),
            ("flows/more/bye.flow.json", r#"{"startNode":"n","nodes":[{"name":"n","onEnter":["say #!builtin_text-b"],"next":[{"condition":"always","node":"END"}]}]}"#),
            ("qna/x.json", r#"{"id":"x","data":{"enabled":true,"questions":{"en":["who are you"]},"answers":{"en":["A bot"]}}}"#),
        ] {
            let mut h = tar::Header::new_gnu();
            h.set_size(text.len() as u64);
            h.set_mode(0o644);
            tar.append_data(&mut h, name, text.as_bytes()).unwrap();
        }
        let bytes = tar.into_inner().unwrap().finish().unwrap();
        let (bot, notes) = open("bot.tgz", &bytes);
        assert!(notes.iter().all(|n| n.contains("ready phrases")), "{notes:?}");
        assert_eq!((bot.name.as_str(), bot.languages.len()), ("Helper", 2));
        assert_eq!(chat(&bot, &["who are you", "one"]), ["Hello ", "Which?", "<One|Two>", "A bot", "Which?", "<One|Two>", "Bye"]);
    }

    #[test]
    fn typebots() {
        let bot = json!({ "version": "6", "name": "Lead", "events": [{ "id": "ev", "type": "start", "outgoingEdgeId": "e0" }],
            "variables": [{ "id": "v1", "name": "First name" }],
            "groups": [
                { "id": "g1", "title": "Hello", "graphCoordinates": { "x": 10, "y": 20 }, "blocks": [
                    { "id": "b1", "type": "text", "content": { "richText": [{ "type": "p", "children": [{ "text": "Your " }, { "text": "name", "bold": true }, { "text": "?" }] }] } },
                    { "id": "b2", "type": "text input", "options": { "variableId": "v1" }, "outgoingEdgeId": "e1" }] },
                { "id": "g2", "title": "Pick", "graphCoordinates": { "x": 400, "y": 20 }, "blocks": [
                    { "id": "b3", "type": "text", "content": { "richText": [{ "type": "p", "children": [{ "text": "Hi {{First name}}, tea?" }] }] } },
                    { "id": "b4", "type": "choice input", "items": [{ "id": "i1", "content": "Yes", "outgoingEdgeId": "e2" }, { "id": "i2", "content": "No" }] }] },
                { "id": "g3", "title": "Tea", "graphCoordinates": { "x": 800, "y": 20 }, "blocks": [{ "id": "b5", "type": "text", "content": { "plainText": "Here you are" } }] }],
            "edges": [
                { "id": "e0", "from": { "eventId": "ev" }, "to": { "groupId": "g1" } },
                { "id": "e1", "from": { "blockId": "b2" }, "to": { "groupId": "g2" } },
                { "id": "e2", "from": { "blockId": "b4", "itemId": "i1" }, "to": { "groupId": "g3" } }] });
        let (bot, notes) = open("typebot.json", bot.to_string().as_bytes());
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(chat(&bot, &["Asha", "yes"]), ["Your **name**?", "Hi Asha, tea?", "<Yes|No>", "Here you are"]);
    }

    #[test]
    fn other_files_are_refused_kindly() {
        let no = |name: &str, body: &[u8]| read(name, body, &Packs::default()).err().map(|e| e.text).unwrap_or_default();
        assert!(no("a.json", b"{}").contains("Typebot"));
        assert!(no("a.zip", &zipped(&[("x.txt", "hi")])).contains("Dialogflow"));
        assert!(no("a.zip", b"PK broken").contains("damaged"));
    }
}
