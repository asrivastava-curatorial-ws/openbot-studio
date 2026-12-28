//! The engine behind an exported website, in the visitor's browser.
//!
//! The page passes JSON requests in and gets JSON back. The interface is four plain functions, so the
//! build needs no extra tools. Their plain names only leave the crate in the browser build: anywhere
//! else, `free` would replace the C library's own.

use openbot_core::expr::Clock;
use openbot_core::search::{Chunk, Index, Query};
use openbot_core::table::{self, Row, Table, Work};
use openbot_core::text::{speakable, split_sentences};
use openbot_core::{Bot, Engine, Input, Pack, Packs, Session};
use serde_json::{json, Value};
use std::cell::RefCell;

struct Page {
    bot: Bot,
    packs: Packs,
    index: Index,
    /// As they were when the site was made; what a visitor changes is gone when the page closes.
    tables: Vec<(Table, Vec<Row>)>,
    session: Session,
}

thread_local!(static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) });

/// Reserves memory for a request.
#[cfg_attr(target_arch = "wasm32", no_mangle)]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    let mut buf = Vec::<u8>::with_capacity(len);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

/// Frees a request or a reply.
///
/// # Safety
/// `ptr` and `len` must come from [`alloc`] or [`call`], and be freed once.
#[cfg_attr(target_arch = "wasm32", no_mangle)]
pub unsafe extern "C" fn free(ptr: *mut u8, len: usize) {
    drop(Vec::from_raw_parts(ptr, 0, len));
}

/// Answers a JSON request. The reply's address is in the high half of the result, its length in the low.
///
/// # Safety
/// `ptr` and `len` must describe memory from [`alloc`] that the page has filled.
#[cfg_attr(target_arch = "wasm32", no_mangle)]
pub unsafe extern "C" fn call(ptr: *const u8, len: usize) -> u64 {
    let request = std::slice::from_raw_parts(ptr, len);
    let reply = serde_json::from_slice(request).map_err(|e| e.to_string()).and_then(answer);
    let text = reply.unwrap_or_else(|e| json!({ "error": e })).to_string().into_bytes().into_boxed_slice();
    let len = text.len();
    let ptr = Box::into_raw(text).cast::<u8>();
    ((ptr as usize as u64) << 32) | len as u64
}

pub fn answer(req: Value) -> Result<Value, String> {
    let clock = Clock { unix: req["now"].as_i64().unwrap_or(0), offset_min: req["offset"].as_i64().unwrap_or(0) as i32 };
    PAGE.with_borrow_mut(|slot| {
        if req["op"] == "load" {
            let bundle = &req["bundle"];
            let bad = |e: serde_json::Error| e.to_string();
            let mut bot: Bot = serde_json::from_value(bundle["bot"].clone()).map_err(bad)?;
            // Nothing here can translate.
            bot.translate.clear();
            bot.check()?;
            let chunks: Vec<Chunk> = serde_json::from_value(bundle["chunks"].clone()).unwrap_or_default();
            let mut packs = Packs::default();
            let own: Vec<Pack> = serde_json::from_value(bundle["languages"].clone()).unwrap_or_default();
            own.into_iter().for_each(|p| packs.add(p));
            let tables: Vec<Table> = serde_json::from_value(bundle["tables"].clone()).unwrap_or_default();
            let numbered = |mut t: Table| {
                let rows = table::numbered(std::mem::take(&mut t.rows));
                (t, rows)
            };
            *slot = Some(Page { bot, packs, index: Index::new(chunks), tables: tables.into_iter().map(numbered).collect(), session: Session::default() });
            return Ok(json!({ "ok": true }));
        }
        let page = slot.as_mut().ok_or("the bot isn't loaded")?;
        let engine = Engine::new(&page.bot, &page.packs, clock);
        match req["op"].as_str().unwrap_or("") {
            "session" => {
                page.session = engine.session("page", req["lang"].as_str().unwrap_or(""), req["seed"].as_u64().unwrap_or(1));
                if let Some(vars) = req["vars"].as_object() {
                    page.session.vars.extend(vars.clone());
                }
                Ok(json!({ "lang": page.session.lang }))
            }
            "restore" => {
                page.session = serde_json::from_value(req["session"].clone()).map_err(|e| e.to_string())?;
                Ok(json!({ "events": engine.status(&page.session) }))
            }
            "advance" => {
                let input: Input = serde_json::from_value(req["input"].clone()).map_err(|e| e.to_string())?;
                let step = engine.advance(&mut page.session, input);
                Ok(json!({ "events": step.events, "effect": step.effect, "session": page.session, "patience": engine.patience(&page.session) }))
            }
            "search" => {
                let top = req["top"].as_u64().unwrap_or(3) as usize;
                let filler = page.packs.filler(&page.session.lang);
                let labels: Vec<String> = serde_json::from_value(req["labels"].clone()).unwrap_or_default();
                Ok(json!({ "hits": page.index.search(Query { text: req["query"].as_str().unwrap_or(""), filler: &filler, vector: None, labels: &labels, top, share: 0.0 }) }))
            }
            "table" => {
                let e = &req["effect"];
                let list = |k: &str| e[k].as_str().unwrap_or("").to_string();
                let work = Work {
                    op: list("op"),
                    filters: serde_json::from_value(e["filters"].clone()).unwrap_or_default(),
                    values: e["values"].as_object().cloned().unwrap_or_default(),
                    sort: list("sort"),
                    descending: e["descending"] == true,
                    top: e["top"].as_u64().unwrap_or(10) as usize,
                };
                let (t, rows) = page.tables.iter_mut().find(|(t, _)| e["table"] == t.id.as_str()).ok_or("this table isn't part of the website")?;
                let next = rows.iter().map(|r| r.n).max().unwrap_or(0) + 1;
                let (value, changes) = table::work(rows, &t.columns, &work, next);
                changes.apply(rows);
                Ok(json!({ "value": value }))
            }
            "sentences" => Ok(json!({ "sentences": split_sentences(&speakable(req["text"].as_str().unwrap_or(""))) })),
            other => Err(format!("unknown request {other}")),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(v: Value) -> Value {
        // Through the same door the page uses.
        let text = v.to_string();
        let ptr = alloc(text.len());
        // SAFETY: the buffer was just reserved with this length.
        unsafe {
            std::ptr::copy_nonoverlapping(text.as_ptr(), ptr, text.len());
            serde_json::from_slice(std::slice::from_raw_parts(ptr, text.len())).map(answer).unwrap().unwrap_or_else(|e| json!({ "error": e }))
        }
    }

    #[test]
    fn a_whole_conversation() {
        let example: Value = serde_json::from_str(include_str!("../../../examples/museum-guide.json")).unwrap();
        let bot = &example["bot"];
        assert!(ask(json!({ "op": "session" }))["error"].is_string());
        ask(json!({ "op": "load", "bundle": { "bot": bot, "chunks": [{ "doc": "d", "name": "guide.pdf", "text": "The dome opened in 1965." }] } }));
        assert_eq!(ask(json!({ "op": "session", "lang": "kn", "seed": 3 }))["lang"], "kn");
        let r = ask(json!({ "op": "advance", "input": { "t": "start" } }));
        assert!(r.to_string().contains("ವಸ್ತುಸಂಗ್ರಹಾಲಯಕ್ಕೆ ಸ್ವಾಗತ"));
        ask(json!({ "op": "session", "lang": "en", "seed": 3 }));
        ask(json!({ "op": "advance", "input": { "t": "start" } }));
        let r = ask(json!({ "op": "advance", "input": { "t": "text", "text": "is the dome from 1965" } }));
        assert_eq!(r["effect"]["t"], "search");
        let hits = ask(json!({ "op": "search", "query": r["effect"]["query"], "top": 3 }));
        let r = ask(json!({ "op": "advance", "input": { "t": "done", "outcome": { "hits": hits["hits"] } } }));
        assert!(r["events"].to_string().contains("The dome opened in 1965."), "{r}");
        let saved = r["session"].clone();
        assert_eq!(ask(json!({ "op": "restore", "session": saved }))["events"][2]["t"], "wait");
        assert_eq!(ask(json!({ "op": "sentences", "text": "**One.** Two!" }))["sentences"], json!(["One.", "Two!"]));
    }

    #[test]
    fn tables_live_in_the_page() {
        let bot = json!({ "id": "b", "name": "B", "languages": ["en"], "nodes": { "start": { "id": "start", "type": "start" } } });
        let shows = json!([{ "id": "t", "name": "Shows", "columns": [{ "name": "name" }, { "name": "left", "kind": "number" }], "rows": [{ "name": "Dome", "left": 4 }, { "name": "3D film", "left": 0 }] }]);
        ask(json!({ "op": "load", "bundle": { "bot": bot, "tables": shows } }));
        let go = |op: &str, filters: Value, values: Value| {
            ask(json!({ "op": "table", "effect": { "table": "t", "op": op, "filters": filters, "values": values, "top": 5 } }))["value"].clone()
        };
        let free = json!([{ "column": "left", "is": "more", "value": 0 }]);
        assert_eq!(go("find", free.clone(), json!({})), json!([{ "id": 1, "name": "Dome", "left": 4 }]));
        assert_eq!(go("change", free, json!({ "left": "3" })), 1);
        assert_eq!(go("add", json!([]), json!({ "name": "Tour" }))["id"], 3);
        assert_eq!(
            go("find", json!([]), json!({})),
            json!([{ "id": 1, "name": "Dome", "left": 3 }, { "id": 2, "name": "3D film", "left": 0 }, { "id": 3, "name": "Tour" }])
        );
        assert!(ask(json!({ "op": "table", "effect": { "table": "x" } }))["error"].is_string());
        assert_eq!(ask(json!({ "op": "session", "lang": "en", "vars": { "contact": { "name": "Asha" } } }))["lang"], "en");
    }
}
