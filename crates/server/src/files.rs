//! Files for steps, agents and automations: reading them, making them, and the folders that may be used.

use crate::api::{self, Blob};
use crate::app::App;
use crate::auth::random_id;
use crate::db::now;
use crate::error::{Error, Result};
use crate::knowledge::{self, decode};
use crate::llm::{Picture, Pictures};
use crate::publish::{host_allowed, Asset};
use crate::visitor::kind_of;
use bytes::Bytes;
use openbot_core::convert;
use openbot_core::engine::{clip, Turn};
use openbot_core::expr::{list, to_text};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The largest file a step reads or makes.
pub const MAX: usize = 60 << 20;

/// Where a path really leads, if Settings allow it.
pub fn allowed(app: &App, path: &str) -> Result<PathBuf> {
    let wanted = PathBuf::from(path.trim());
    let no = || Error::bad(format!("\"{}\" isn't in a folder that Settings, Safety allows.", path.trim()));
    if !wanted.is_absolute() || wanted.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return Err(no());
    }
    // A file that doesn't exist yet is judged by the folder it goes into. Links are followed first.
    let mut there = wanted.as_path();
    let mut rest = Vec::new();
    let real = loop {
        if let Ok(real) = there.canonicalize() {
            break real;
        }
        rest.push(there.file_name().ok_or_else(no)?);
        there = there.parent().ok_or_else(no)?;
    };
    let real = rest.iter().rev().fold(real, |p, part| p.join(part));
    let within = |f: &String| Path::new(f.trim()).canonicalize().is_ok_and(|f| real.starts_with(f));
    app.settings().folders.iter().filter(|f| !f.trim().is_empty()).any(within).then_some(real).ok_or_else(no)
}

/// Gets a file from wherever it is: sent by a visitor, kept with the bot, on the web, or in a folder.
pub async fn load(app: &App, bot: &str, place: &str) -> Result<Blob> {
    let place = place.trim();
    let place = ["file:", "audio:", "video:"].iter().find_map(|p| place.strip_prefix(p)).unwrap_or(place);
    if place.is_empty() {
        return Err(Error::bad("There is no file to read."));
    }
    if let Some((_, id)) = place.split_once("/api/v1/files/") {
        let row: Option<(String, String, Vec<u8>)> =
            app.db().get().query_row("SELECT name, mime, data FROM files WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
        let (name, mime, data) = row.ok_or_else(|| Error::missing("That file"))?;
        return Ok(Blob { name, mime, bytes: data.into() });
    }
    if let Some(id) = place.strip_prefix("asset:") {
        let row: Option<(String, Vec<u8>)> =
            app.db().get().query_row("SELECT mime, data FROM assets WHERE bot = ?1 AND id = ?2", [bot, id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let (mime, data) = row.ok_or_else(|| Error::missing("That file"))?;
        return Ok(Blob { name: id.into(), mime, bytes: data.into() });
    }
    if let Some(data) = place.strip_prefix("data:") {
        let (kind, body) = data.split_once(',').ok_or_else(|| Error::bad("That isn't a file."))?;
        return Ok(Blob { name: "file".into(), mime: kind.split(';').next().unwrap_or("").into(), bytes: openbot_core::funcs::unbase64(body).into() });
    }
    if place.starts_with("http://") || place.starts_with("https://") {
        return fetch(app, place).await;
    }
    let path = allowed(app, place)?;
    let bytes = tokio::task::spawn_blocking(move || -> Result<(String, Vec<u8>)> {
        let size = std::fs::metadata(&path).map_err(|_| Error::missing("That file"))?;
        if !size.is_file() || size.len() > MAX as u64 {
            return Err(Error::bad("That isn't a file of up to 60 MB."));
        }
        Ok((path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), std::fs::read(&path)?))
    })
    .await??;
    Ok(Blob { mime: kind_of(&bytes.1, &bytes.0), name: bytes.0, bytes: bytes.1.into() })
}

/// Downloads a file from a host that Settings allow.
pub async fn fetch(app: &App, url: &str) -> Result<Blob> {
    let parsed = reqwest::Url::parse(url).map_err(|_| Error::bad("the address isn't valid"))?;
    let host = parsed.host_str().unwrap_or("").to_string();
    if !host_allowed(&app.settings().api_hosts, &host) {
        return Err(Error::bad(format!("calls to {host} are not allowed in Settings, Safety")));
    }
    let res = app.http.pick(&parsed).get(parsed.clone()).timeout(Duration::from_secs(60)).send().await.map_err(|_| Error::bad(format!("{host} isn't reachable")))?;
    let res = api::ok(res).await?;
    let told = res.headers().get("content-type").and_then(|h| h.to_str().ok()).map(|t| t.split(';').next().unwrap_or("").trim().to_string());
    let bytes: Bytes = api::limited(res, MAX).await?.into();
    let name = parsed.path_segments().and_then(|mut p| p.next_back().map(String::from)).filter(|n| !n.is_empty()).unwrap_or_else(|| "page.html".into());
    let mime = kind_of(&bytes, &name);
    Ok(Blob { mime: if mime == "application/octet-stream" { told.unwrap_or(mime) } else { mime }, name, bytes })
}

/// Keeps a file with a conversation or run, and tells where it is.
pub fn keep(app: &App, session: &str, name: &str, mime: &str, bytes: &[u8]) -> Result<Value> {
    if bytes.len() > MAX {
        return Err(Error::bad("Files can have up to 60 MB."));
    }
    let id = random_id() + &random_id();
    app.db().get().execute("INSERT INTO files VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)", params![id, session, name, mime, bytes.len() as i64, now(), bytes])?;
    Ok(json!({ "url": format!("/api/v1/files/{id}"), "name": name, "mime": mime, "size": bytes.len() }))
}

/// The pictures that go with a conversation, for models that can see.
pub async fn pictures(app: &App, bot: &str, messages: &[Turn]) -> Pictures {
    let mut out = Pictures::new();
    // Older ones cost much and rarely matter.
    let wanted: Vec<&String> = messages.iter().rev().flat_map(|t| &t.pictures).take(8).collect();
    for place in wanted {
        if out.contains_key(place) {
            continue;
        }
        match load(app, bot, place).await {
            Ok(b) if b.mime.starts_with("image/") && b.bytes.len() < 15 << 20 => {
                out.insert(place.clone(), Picture { mime: b.mime, bytes: b.bytes.to_vec() });
            }
            Ok(b) => tracing::info!("{place} is {}, not a picture a model can see", b.mime),
            Err(e) => tracing::warn!("a picture for the model: {e}"),
        }
    }
    out
}

fn end_of(name: &str) -> String {
    name.rsplit_once('.').map(|x| x.1.to_lowercase()).unwrap_or_default()
}

/// What is in a file: text, rows or data, as wanted, or as its kind suggests.
pub fn open(blob: &Blob, form: &str) -> Result<Value> {
    let end = end_of(&blob.name);
    let is = |ends: &[&str], mimes: &[&str]| ends.contains(&end.as_str()) || mimes.iter().any(|m| blob.mime.contains(m));
    let sheet = is(&["xlsx"], &["spreadsheetml"]);
    let form = match form {
        "" if sheet || is(&["csv", "tsv"], &["csv", "tab-separated"]) => "rows",
        "" if is(&["json", "jsonl", "ndjson", "geojson"], &["json"]) => "json",
        "" if is(&["xml", "rss", "atom", "kml", "gpx"], &["/xml", "+xml"]) => "xml",
        "" => "text",
        f => f,
    };
    let text = || decode(&blob.bytes);
    Ok(match form {
        "rows" if sheet => convert::rows(knowledge::workbook(&blob.bytes)?.into_iter().next().unwrap_or_default()),
        "rows" if is(&["json", "jsonl", "ndjson"], &["json"]) => list(&read_json(&text()?)?).into(),
        "rows" => convert::rows(convert::read_csv(&text()?)),
        "json" => read_json(&text()?)?,
        "xml" => convert::read_xml(&text()?),
        "base64" => openbot_core::expr::base64(&blob.bytes).into(),
        "pages" => knowledge::read(&named(blob, &end), &blob.bytes)?.into_iter().map(|(page, text)| json!({ "page": page, "text": text })).collect(),
        _ => match knowledge::read(&named(blob, &end), &blob.bytes) {
            Ok(pages) => pages.into_iter().map(|p| p.1.trim().to_string()).collect::<Vec<_>>().join("\n\n").into(),
            // Source code, logs and the like.
            Err(e) => match text() {
                Ok(t) if !blob.bytes.starts_with(b"%PDF") && !blob.bytes.starts_with(b"PK") => t.into(),
                _ => return Err(e),
            },
        },
    })
}

/// A name with the ending that its kind calls for.
fn named(blob: &Blob, end: &str) -> String {
    let known = ["pdf", "docx", "pptx", "xlsx", "odt", "odp", "txt", "md", "markdown", "csv", "tsv", "html", "htm"];
    if known.contains(&end) {
        return blob.name.clone();
    }
    let guess = mime_guess::get_mime_extensions_str(&blob.mime).and_then(|all| all.iter().find(|e| known.contains(e))).copied();
    format!("{}.{}", blob.name, guess.unwrap_or("none"))
}

/// JSON, or one object on each line.
fn read_json(text: &str) -> Result<Value> {
    if let Ok(v) = serde_json::from_str(text) {
        return Ok(v);
    }
    let lines: std::result::Result<Vec<Value>, _> = text.lines().filter(|l| !l.trim().is_empty()).map(serde_json::from_str).collect();
    lines.map(Value::from).map_err(|e| Error::bad(format!("This isn't JSON: {e}")))
}

/// Writes data as a file of some kind. Gives its ending, what it is, and its contents.
pub fn make(kind: &str, data: &Value) -> Result<(&'static str, &'static str, Vec<u8>)> {
    let text = || if data.is_object() || data.is_array() { serde_json::to_string_pretty(data).unwrap_or_default() } else { to_text(data) };
    Ok(match kind {
        "csv" => ("csv", "text/csv", if data.is_string() { text() } else { convert::write_csv(&convert::lines(data)) }.into_bytes()),
        "xlsx" => ("xlsx", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", workbook(&convert::lines(data))?),
        "json" => ("json", "application/json", serde_json::to_string_pretty(data)?.into_bytes()),
        "html" => {
            let body = text();
            let page = if body.trim_start().starts_with('<') { body } else { page(&convert::html(&body)) };
            ("html", "text/html", page.into_bytes())
        }
        "md" => ("md", "text/markdown", text().into_bytes()),
        // Files that came as text, such as a picture from a service.
        "base64" => ("bin", "application/octet-stream", openbot_core::funcs::unbase64(&to_text(data))),
        _ => ("txt", "text/plain", text().into_bytes()),
    })
}

fn page(body: &str) -> String {
    format!("<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><style>body{{font:16px/1.6 system-ui,sans-serif;max-width:46rem;margin:2rem auto;padding:0 1rem}}table{{border-collapse:collapse}}th,td{{border:1px solid #ccc;padding:.3rem .6rem;text-align:start}}pre{{background:#f4f4f4;padding:.8rem;overflow:auto}}</style></head><body>\n{body}</body></html>\n")
}

/// The name of a spreadsheet's column: A to Z, then AA.
fn column(mut n: usize) -> String {
    let mut out = Vec::new();
    loop {
        out.push(b'A' + (n % 26) as u8);
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    out.iter().rev().map(|c| *c as char).collect()
}

/// A spreadsheet with one sheet: a bold line on top, numbers as numbers.
fn workbook(lines: &[Vec<String>]) -> Result<Vec<u8>> {
    let esc = |s: &str| convert::escape(s).chars().filter(|c| *c >= ' ' || "\n\t".contains(*c)).collect::<String>();
    let mut rows = String::new();
    for (i, line) in lines.iter().enumerate() {
        rows.push_str(&format!("<row r=\"{}\">", i + 1));
        for (n, cell) in line.iter().enumerate() {
            let at = format!("{}{}", column(n), i + 1);
            let digits = cell.trim_start_matches('-');
            let plain = cell.len() < 16
                && digits.starts_with(|c: char| c.is_ascii_digit())
                && !(digits.len() > 1 && digits.starts_with('0') && !digits.starts_with("0."))
                && cell.parse::<f64>().is_ok();
            if plain && i > 0 {
                rows.push_str(&format!("<c r=\"{at}\"><v>{cell}</v></c>"));
            } else {
                let style = if i == 0 { " s=\"1\"" } else { "" };
                rows.push_str(&format!("<c r=\"{at}\" t=\"inlineStr\"{style}><is><t xml:space=\"preserve\">{}</t></is></c>", esc(&clip(cell, 32_000))));
            }
        }
        rows.push_str("</row>");
    }
    const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
    const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006";
    let kind = "application/vnd.openxmlformats-officedocument.spreadsheetml";
    let parts = [
        ("[Content_Types].xml", format!("<Types xmlns=\"{PACKAGE}/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"{kind}.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"{kind}.worksheet+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"{kind}.styles+xml\"/></Types>")),
        ("_rels/.rels", format!("<Relationships xmlns=\"{PACKAGE}/relationships\"><Relationship Id=\"rId1\" Type=\"{REL}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>")),
        ("xl/workbook.xml", format!("<workbook xmlns=\"{MAIN}\" xmlns:r=\"{REL}\"><sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>")),
        ("xl/_rels/workbook.xml.rels", format!("<Relationships xmlns=\"{PACKAGE}/relationships\"><Relationship Id=\"rId1\" Type=\"{REL}/worksheet\" Target=\"worksheets/sheet1.xml\"/><Relationship Id=\"rId2\" Type=\"{REL}/styles\" Target=\"styles.xml\"/></Relationships>")),
        ("xl/styles.xml", format!("<styleSheet xmlns=\"{MAIN}\"><fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font><font><b/><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border/></borders><cellStyleXfs count=\"1\"><xf/></cellStyleXfs><cellXfs count=\"2\"><xf fontId=\"0\"/><xf fontId=\"1\" applyFont=\"1\"/></cellXfs></styleSheet>")),
        ("xl/worksheets/sheet1.xml", format!("<worksheet xmlns=\"{MAIN}\"><sheetData>{rows}</sheetData></worksheet>")),
    ];
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, body) in parts {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).map_err(|e| Error::bad(e.to_string()))?;
        zip.write_all(format!("{HEAD}{body}").as_bytes())?;
    }
    Ok(zip.finish().map_err(|e| Error::bad(e.to_string()))?.into_inner())
}

/// A name that every system takes for a file.
pub fn safe_name(name: &str) -> String {
    let clean: String = name.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '-' } else { c }).take(120).collect();
    let clean = clean.trim().trim_matches('.').trim().to_string();
    if clean.is_empty() {
        "file".into()
    } else {
        clean
    }
}

pub struct Wish<'a> {
    pub op: &'a str,
    pub file: &'a str,
    pub form: &'a str,
    pub name: &'a str,
    pub kind: &'a str,
    pub data: &'a Value,
    pub folder: &'a str,
}

/// Carries out a file step.
pub async fn work(app: &App, bot: &str, session: &str, w: Wish<'_>) -> Result<Value> {
    match w.op {
        "make" | "save" => {
            let (name, mime, bytes) = if w.op == "make" {
                let (end, mime, bytes) = make(w.kind, w.data)?;
                let given = safe_name(w.name);
                // "photo.png" keeps its ending when the contents came as Base64.
                let keeps = end_of(&given) == end || (end == "bin" && !end_of(&given).is_empty());
                let name = if keeps { given } else { format!("{given}.{end}") };
                let mime = if end == "bin" { kind_of(&bytes, &name) } else { mime.to_string() };
                (name, mime, bytes)
            } else {
                let b = load(app, bot, w.file).await?;
                (safe_name(if w.name.trim().is_empty() { &b.name } else { w.name }), b.mime, b.bytes.to_vec())
            };
            if w.folder.trim().is_empty() {
                return keep(app, session, &name, &mime, &bytes);
            }
            let folder = allowed(app, w.folder)?;
            let path = folder.join(&name);
            let size = bytes.len();
            let to = path.clone();
            tokio::task::spawn_blocking(move || -> Result<()> {
                std::fs::create_dir_all(&folder)?;
                crate::storage::write_atomic(&to, &bytes)
            })
            .await??;
            let path = path.display().to_string();
            Ok(json!({ "url": path, "path": path, "name": name, "mime": mime, "size": size }))
        }
        "list" => Ok(entries(&allowed(app, if w.folder.trim().is_empty() { w.file } else { w.folder })?, w.name)?.into()),
        _ => open(&load(app, bot, w.file).await?, w.form),
    }
}

/// What a file step would do, for tests: reads what the bot brings along, and makes files without keeping them.
/// Nothing when it needs something from outside.
pub fn pretend(app: &App, bot: &str, assets: &BTreeMap<String, Asset>, w: &Wish) -> Option<Result<Value>> {
    match w.op {
        "make" => Some(make(w.kind, w.data).map(|(end, mime, bytes)| {
            let name = if end_of(w.name) == end { safe_name(w.name) } else { format!("{}.{end}", safe_name(w.name)) };
            let url = if w.folder.trim().is_empty() {
                format!("data:{mime};base64,{}", openbot_core::expr::base64(&bytes))
            } else {
                format!("{}/{name}", w.folder.trim().trim_end_matches('/'))
            };
            json!({ "url": url, "name": name, "mime": mime, "size": bytes.len() })
        })),
        "read" => {
            let place = w.file.trim();
            let blob = if let Some(a) = place.strip_prefix("asset:").and_then(|id| assets.get(id)) {
                Blob { name: "file".into(), mime: a.mime.clone(), bytes: openbot_core::funcs::unbase64(&a.data).into() }
            } else if let Some(id) = place.strip_prefix("asset:") {
                let row = app
                    .db()
                    .get()
                    .query_row("SELECT mime, data FROM assets WHERE bot = ?1 AND id = ?2", [bot, id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)));
                let Ok((mime, data)) = row else { return Some(Err(Error::missing("That file"))) };
                Blob { name: "file".into(), mime, bytes: data.into() }
            } else {
                let (kind, body) = place.strip_prefix("data:")?.split_once(',')?;
                Blob { name: "file".into(), mime: kind.split(';').next().unwrap_or("").into(), bytes: openbot_core::funcs::unbase64(body).into() }
            };
            Some(open(&blob, w.form))
        }
        _ => None,
    }
}

/// Files in a folder whose names fit a pattern, newest first.
pub fn entries(folder: &Path, only: &str) -> Result<Vec<Value>> {
    let mut out: Vec<(i64, Value)> = Vec::new();
    for e in std::fs::read_dir(folder).map_err(|e| Error::bad(format!("{} can't be read: {e}", folder.display())))?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(meta) = e.metadata() else { continue };
        if !meta.is_file() || name.starts_with('.') || !fits(&name, only) {
            continue;
        }
        let changed = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
        let path = e.path().display().to_string();
        out.push((changed, json!({ "name": name, "path": path, "url": path, "size": meta.len(), "changed": changed })));
    }
    out.sort_by_key(|x| std::cmp::Reverse(x.0));
    Ok(out.into_iter().map(|x| x.1).take(10_000).collect())
}

/// `*.csv`, `report-??.pdf`, or several with commas between them. Nothing fits everything.
pub fn fits(name: &str, patterns: &str) -> bool {
    fn one(name: &[char], pattern: &[char]) -> bool {
        match pattern.split_first() {
            None => name.is_empty(),
            Some(('*', rest)) => (0..=name.len()).any(|i| one(&name[i..], rest)),
            Some((c, rest)) => name.split_first().is_some_and(|(n, more)| (*c == '?' || n == c) && one(more, rest)),
        }
    }
    let name: Vec<char> = name.to_lowercase().chars().collect();
    let mut all = patterns.split(',').map(str::trim).filter(|p| !p.is_empty()).peekable();
    all.peek().is_none() || all.any(|p| one(&name, &p.to_lowercase().chars().take(60).collect::<Vec<_>>()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blob(name: &str, bytes: &[u8]) -> Blob {
        Blob { name: name.into(), mime: kind_of(bytes, name), bytes: bytes.to_vec().into() }
    }

    #[test]
    fn files_as_data() {
        assert_eq!(open(&blob("a.csv", b"n,t\n1,x"), "").unwrap(), json!([{ "n": 1, "t": "x" }]));
        assert_eq!(open(&blob("a.csv", b"n,t\n1,x"), "base64").unwrap(), json!("bix0CjEseA=="));
        assert_eq!(open(&blob("a.json", b"{\"a\":1}\n{\"a\":2}"), "").unwrap(), json!([{ "a": 1 }, { "a": 2 }]));
        assert_eq!(open(&blob("a.xml", b"<a><b>1</b></a>"), "").unwrap(), json!({ "a": { "b": "1" } }));
        assert_eq!(open(&blob("notes.log", "ಒಂದು line".as_bytes()), "").unwrap(), json!("ಒಂದು line"));
        assert!(open(&blob("a.json", b"nonsense"), "").is_err());
    }

    #[test]
    fn data_as_files() {
        let rows = json!([{ "ಹೆಸರು": "Asha & <co>", "phone": "0801", "n": 2.5 }, { "ಹೆಸರು": "Ravi", "n": -3 }]);
        let (end, _, bytes) = make("xlsx", &rows).unwrap();
        assert_eq!(end, "xlsx");
        assert_eq!(
            open(&blob("a.xlsx", &bytes), "rows").unwrap(),
            json!([{ "ಹೆಸರು": "Asha & <co>", "phone": "0801", "n": 2.5 }, { "ಹೆಸರು": "Ravi", "phone": "", "n": -3 }])
        );
        assert_eq!(open(&blob("a.csv", &make("csv", &rows).unwrap().2), "rows").unwrap()[0]["ಹೆಸರು"], "Asha & <co>");
        assert!(String::from_utf8(make("html", &json!("# Hi")).unwrap().2).unwrap().contains("<h1>Hi</h1>"));
        assert_eq!(make("txt", &json!({ "a": 1 })).unwrap().2, b"{\n  \"a\": 1\n}");
        assert_eq!([0, 25, 26, 51, 52, 701, 702].map(column), ["A", "Z", "AA", "AZ", "BA", "ZZ", "AAA"]);
        assert_eq!((safe_name("a/b:c?.txt"), safe_name(" .. ")), ("a-b-c-.txt".into(), "file".into()));
    }

    #[test]
    fn name_patterns() {
        assert!(fits("Report-07.PDF", "report-??.pdf") && fits("a.csv", "*.txt, *.csv") && fits("x", ""));
        assert!(!fits("a.csv.bak", "*.csv") && !fits("b", "a*"));
    }
}
