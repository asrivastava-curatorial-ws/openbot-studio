//! Pages for people without an account: web forms that start a flow or an agent, and the page where someone
//! who was asked by email decides. They are plain HTML and work without JavaScript.

use crate::app::App;
use crate::auth::{identify, same, same_origin, ClientIp};
use crate::error::{Error, Result};
use crate::runtime::{self, find, Loaded};
use crate::{files, runs, visitor, web};
use axum::body::Bytes;
use axum::extract::{FromRequest, Multipart, Path, Query, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use openbot_core::convert::{self, escape};
use openbot_core::engine::clip;
use openbot_core::expr::to_text;
use openbot_core::model::{pick, Param, Routine};
use openbot_core::{Bot, Packs};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

/// Everything someone sends in one form, files included.
pub const MAX_FORM: usize = 60 << 20;
/// A field that people don't see. Programs that fill in everything give themselves away.
const TRAP: &str = "_site";

/// The bot's own phrases in the language of a page.
struct Words<'a> {
    packs: &'a Packs,
    lang: &'a str,
}

impl Words<'_> {
    fn say(&self, key: &str) -> String {
        self.packs.text(self.lang, key)
    }
}

/// One question on a page.
#[derive(Default)]
struct Field {
    name: String,
    label: String,
    about: String,
    /// text, long, number, date, time, yesno, email, phone, url, choice, choices, file or list
    kind: String,
    needed: bool,
    /// What is stored, and what people see.
    options: Vec<(String, String)>,
    /// What has been filled in so far.
    given: Vec<String>,
    wrong: String,
    min: String,
    max: String,
}

// ---- The look of a page -----------------------------------------------------------------------------

/// What a colour becomes behind a text, and the colour of the text, as on the chat page: dark on light
/// colours, and white on the others, which are deepened as far as white needs it to be read.
fn behind_text(accent: &str) -> (String, &'static str) {
    let hex = accent.trim_start_matches('#');
    let parts = [0, 2, 4].map(|i| hex.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()).map_or(50.0, f64::from));
    let light = |by: f64| {
        let [r, g, b] = parts.map(|v| v * by / 255.0).map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    if light(1.0) >= 0.4 {
        return (accent.into(), "#0d1117");
    }
    let by = (0..50).map(|i| 1.0 - f64::from(i) * 0.02).find(|by| light(*by) <= 0.18).unwrap_or(0.0);
    let [r, g, b] = parts.map(|v| (v * by).round() as u8);
    (format!("#{r:02x}{g:02x}{b:02x}"), "#fff")
}

const STYLE: &str = r#"
body{--deep:#010409;--bg:#0d1117;--raised:#161b22;--line:#30363d;--ink:#e6edf3;--dim:#9198a1;--link:#58a6ff;--red:#f85149;color-scheme:dark;height:auto;min-height:100%;margin:0;background:var(--deep);color:var(--ink);font-size:15px;line-height:1.6}
body.light{--deep:#f6f8fa;--bg:#fff;--raised:#f6f8fa;--line:#d1d9e0;--ink:#1f2328;--dim:#59636e;--link:#0969da;--red:#cf222e;color-scheme:light}
@media (prefers-color-scheme:light){body.auto{--deep:#f6f8fa;--bg:#fff;--raised:#f6f8fa;--line:#d1d9e0;--ink:#1f2328;--dim:#59636e;--link:#0969da;--red:#cf222e;color-scheme:light}}
*{box-sizing:border-box}
main{max-width:42rem;margin:0 auto;padding:clamp(20px,5vw,48px) clamp(16px,4vw,40px) 40px;background:var(--bg);min-height:100vh;border-inline:1px solid var(--line)}
header{display:flex;flex-wrap:wrap;align-items:baseline;justify-content:space-between;gap:8px 24px;margin-bottom:28px;padding-bottom:18px;border-bottom:3px solid var(--accent)}
h1{font-size:24px;line-height:1.35;margin:0;overflow-wrap:anywhere}
nav{display:flex;flex-wrap:wrap;gap:4px 14px}
nav a[aria-current]{color:var(--ink);text-decoration:none}
a{color:var(--link)}
.said{margin-bottom:24px;overflow-wrap:anywhere}.said>:first-child{margin-top:0}.said>:last-child{margin-bottom:0}
.said table{border-collapse:collapse;display:block;overflow-x:auto}.said :is(th,td){border:1px solid var(--line);padding:4px 10px;text-align:start}.said img{max-width:100%;height:auto}
.said pre{background:var(--raised);padding:10px 14px;overflow:auto;white-space:pre-wrap;overflow-wrap:anywhere}
form{display:flex;flex-direction:column;gap:22px}
.q{display:flex;flex-direction:column;gap:6px;border:0;padding:0;margin:0;min-width:0}
.q>:is(label:not(.tick),legend){font-weight:700;padding:0}.q>legend{margin-bottom:6px}
.need{color:var(--red);font-weight:400}
.about{color:var(--dim);font-size:13px}
.wrong{color:var(--red);font-size:14px}
input,select,textarea,button{font:inherit;color:inherit}
input:not([type=radio],[type=checkbox],[type=file]),select,textarea{width:100%;min-height:44px;padding:8px 12px;background:var(--deep);border:1px solid var(--line);border-radius:var(--round)}
textarea{min-height:120px;resize:vertical}
[aria-invalid]{border-color:var(--red)!important}
.tick{display:flex;gap:12px;align-items:center;min-height:44px;padding:8px 14px;border:1px solid var(--line);border-radius:var(--round);background:var(--deep);cursor:pointer}.tick:hover{border-color:var(--dim)}.tick:has(:checked){border-color:var(--accent)}
input:is([type=radio],[type=checkbox]){width:18px;height:18px;margin:0;flex:none;accent-color:var(--accent)}
input[type=file]{padding:10px;border:1px dashed var(--line);border-radius:var(--round);width:100%}
.ways{display:flex;flex-wrap:wrap;gap:12px}
button{min-height:46px;padding:8px 26px;border:1px solid var(--accent);border-radius:var(--round);background:none;font-weight:700;cursor:pointer}
button.go{border-color:var(--fill);background:var(--fill);color:var(--on)}
button:hover{filter:brightness(1.12)}button:disabled{opacity:.6;cursor:default}
:focus-visible{outline:2px solid var(--link);outline-offset:2px}
.trap{position:absolute;inset-inline-start:-9999px;width:1px;height:1px;overflow:hidden}
.files{list-style:none;padding:0}
"#;

/// Shows that something is going on. The form works without it.
const SCRIPT: &str = r#"document.querySelectorAll("form").forEach(f=>f.addEventListener("submit",e=>{const b=e.submitter;setTimeout(()=>{f.querySelectorAll("button").forEach(x=>x.disabled=true);if(b)b.textContent=f.dataset.wait},0)}));addEventListener("pageshow",e=>{if(e.persisted)location.reload()})"#;

struct Page<'a> {
    bot: &'a Bot,
    words: &'a Words<'a>,
    title: &'a str,
    body: String,
    /// Links to the same page in other languages.
    langs: Vec<(String, String, bool)>,
    status: StatusCode,
}

impl Page<'_> {
    fn respond(self) -> Response {
        let look = &self.bot.look;
        let accent: String =
            Some(look.accent.trim()).filter(|a| a.starts_with('#') && a.len() == 7 && a[1..].chars().all(|c| c.is_ascii_hexdigit())).unwrap_or("#2f81f7").into();
        let (fill, on) = behind_text(&accent);
        let sheets: String = web::styles("chat.html").iter().map(|s| format!("<link rel=\"stylesheet\" href=\"/{s}\">")).collect();
        let links: String = self
            .langs
            .iter()
            .map(|(code, name, on)| format!("<a href=\"?lang={0}\" lang=\"{0}\"{1}>{2}</a>", escape(code), if *on { " aria-current=\"true\"" } else { "" }, escape(name)))
            .collect();
        let nonce = crate::auth::random_id();
        let theme = ["light", "auto"].iter().find(|t| **t == look.theme).unwrap_or(&"dark");
        let html = format!(
            "<!doctype html>\n<html lang=\"{lang}\" dir=\"{dir}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><meta name=\"robots\" content=\"noindex\"><title>{title}</title><link rel=\"icon\" href=\"/favicon.svg\">{sheets}<style>{STYLE}</style></head>\n<body class=\"{theme}\" style=\"--accent:{accent};--fill:{fill};--on:{on};--round:{round}\"><main><header><h1>{title}</h1>{nav}</header>\n{body}\n</main><script nonce=\"{nonce}\">{SCRIPT}</script></body></html>\n",
            lang = escape(self.words.lang),
            dir = if self.words.packs.get(self.words.lang).rtl { "rtl" } else { "ltr" },
            title = escape(self.title),
            round = if look.corners == "square" { "0" } else { "10px" },
            nav = if links.is_empty() { String::new() } else { format!("<nav aria-label=\"{}\">{links}</nav>", escape(&self.words.say("language"))) },
            body = self.body,
        );
        let sites: Vec<String> = self.bot.access.sites.iter().map(|s| s.trim().replace([';', ',', ' ', '\''], "")).filter(|s| !s.is_empty()).collect();
        let who = if sites.is_empty() { "*".to_string() } else { format!("'self' {}", sites.join(" ")) };
        let csp = format!("default-src 'none'; style-src 'self' 'unsafe-inline'; font-src 'self' data:; img-src 'self' data: https:; script-src 'nonce-{nonce}'; form-action 'self'; base-uri 'none'; frame-ancestors {who}");
        let mut res = (self.status, Html(html)).into_response();
        let h = res.headers_mut();
        h.insert(header::CACHE_CONTROL, "no-store".parse().expect("static"));
        // The address of a decision is a secret of its own.
        h.insert(header::REFERRER_POLICY, "no-referrer".parse().expect("static"));
        if let Ok(v) = csp.parse() {
            h.insert(header::CONTENT_SECURITY_POLICY, v);
        }
        res
    }
}

/// The language of a page: the one asked for, one that the browser prefers, or the bot's own.
fn speaks(bot: &Bot, headers: &HeaderMap, wanted: &str) -> String {
    let short = |l: &str| l.split('-').next().unwrap_or("").to_lowercase();
    let has =
        |l: &str| bot.languages.iter().find(|b| b.eq_ignore_ascii_case(l)).or_else(|| bot.languages.iter().find(|b| !l.is_empty() && short(b) == short(l))).cloned();
    let prefers = headers.get(header::ACCEPT_LANGUAGE).and_then(|h| h.to_str().ok()).unwrap_or("");
    let found = has(wanted.trim()).or_else(|| prefers.split(',').map(|p| p.split(';').next().unwrap_or("").trim()).find_map(has));
    found.unwrap_or_else(|| bot.default_language.clone())
}

fn languages(bot: &Bot, packs: &Packs, lang: &str) -> Vec<(String, String, bool)> {
    if bot.languages.len() < 2 {
        return vec![];
    }
    bot.languages.iter().map(|l| (l.clone(), packs.get(l).native.clone(), l == lang)).collect()
}

fn input(f: &Field, words: &Words, nr: usize) -> String {
    let id = format!("q{nr}");
    let (name, value) = (escape(&f.name), escape(f.given.first().map_or("", String::as_str)));
    let mut more = String::new();
    if !f.wrong.is_empty() {
        more.push_str(" aria-invalid=\"true\"");
    }
    let told: Vec<String> = [(!f.about.is_empty()).then(|| format!("{id}a")), (!f.wrong.is_empty()).then(|| format!("{id}w"))].into_iter().flatten().collect();
    if !told.is_empty() {
        more.push_str(&format!(" aria-describedby=\"{}\"", told.join(" ")));
    }
    let must = if f.needed { " required" } else { "" };
    let mark = if f.needed { " <span class=\"need\" aria-hidden=\"true\">*</span>" } else { "" };
    let extra = format!(
        "{}{}",
        if f.about.is_empty() { String::new() } else { format!("<div class=\"about\" id=\"{id}a\">{}</div>", escape(&f.about)) },
        if f.wrong.is_empty() { String::new() } else { format!("<div class=\"wrong\" id=\"{id}w\">{}</div>", escape(&f.wrong)) }
    );
    let yesno = [("true".to_string(), words.say("yes")), ("false".to_string(), words.say("no"))];
    let options: &[(String, String)] = if f.kind == "yesno" { &yesno } else { &f.options };
    let several = f.kind == "choices";
    // A few choices are shown at once. Many go into a list to open.
    if f.kind == "yesno" || several || (f.kind == "choice" && options.len() <= 6) {
        let kind = if several { "checkbox" } else { "radio" };
        let rows: String = options
            .iter()
            .map(|(v, shown)| {
                let on = f.given.iter().any(|g| g == v || (f.kind == "yesno" && !g.is_empty() && said_yes(g) == (v == "true")));
                format!(
                    "<label class=\"tick\"><input type=\"{kind}\" name=\"{name}\" value=\"{}\"{}{}><span>{}</span></label>",
                    escape(v),
                    if on { " checked" } else { "" },
                    if several { "" } else { must },
                    escape(shown)
                )
            })
            .collect();
        return format!("<fieldset class=\"q\"{more}><legend>{}{mark}</legend>{rows}{extra}</fieldset>", escape(&f.label));
    }
    let limits: String =
        [("min", &f.min), ("max", &f.max)].iter().filter(|(_, v)| !v.is_empty() && !v.starts_with('=')).map(|(k, v)| format!(" {k}=\"{}\"", escape(v))).collect();
    let control = match f.kind.as_str() {
        "long" | "list" => format!("<textarea id=\"{id}\" name=\"{name}\" maxlength=\"50000\"{must}{more}>{value}</textarea>"),
        "choice" => {
            let rows: String = options
                .iter()
                .map(|(v, shown)| format!("<option value=\"{}\"{}>{}</option>", escape(v), if f.given.contains(v) { " selected" } else { "" }, escape(shown)))
                .collect();
            format!("<select id=\"{id}\" name=\"{name}\"{must}{more}><option value=\"\"></option>{rows}</select>")
        }
        "file" => format!("<input id=\"{id}\" type=\"file\" name=\"{name}\"{must}{more}>"),
        kind => {
            let (kind, step) = match kind {
                "number" | "rating" => ("number", " step=\"any\""),
                "date" => ("date", ""),
                "time" => ("time", ""),
                "email" => ("email", " autocomplete=\"email\""),
                "phone" => ("tel", " autocomplete=\"tel\""),
                "url" => ("url", ""),
                _ => ("text", " maxlength=\"2000\""),
            };
            format!("<input id=\"{id}\" type=\"{kind}\"{step} name=\"{name}\" value=\"{value}\"{limits}{must}{more}>")
        }
    };
    format!("<div class=\"q\"><label for=\"{id}\">{}{mark}</label>{control}{extra}</div>", escape(&f.label))
}

/// What came of a run, for people to read.
fn result(v: &Value) -> String {
    let file = |v: &Value| v["name"].is_string() && v["url"].as_str().is_some_and(|u| u.starts_with('/') || u.starts_with("http://") || u.starts_with("https://"));
    let link = |v: &Value| {
        let (url, name) = (escape(&to_text(&v["url"])), escape(&to_text(&v["name"])));
        let shows = v["mime"].as_str().is_some_and(|m| m.starts_with("image/") && m != "image/svg+xml");
        if shows {
            format!("<a href=\"{url}\"><img src=\"{url}\" alt=\"{name}\"></a>")
        } else {
            format!("<a href=\"{url}\" download=\"{name}\">{name}</a>")
        }
    };
    match v {
        Value::Null => String::new(),
        v if file(v) => format!("<p>{}</p>", link(v)),
        Value::Array(a) if !a.is_empty() && a.iter().all(file) => {
            format!("<ul class=\"files\">{}</ul>", a.iter().map(|f| format!("<li>{}</li>", link(f))).collect::<String>())
        }
        v => convert::html(&runs::shown(v)),
    }
}

// ---- What was filled in ------------------------------------------------------------------------------

#[derive(Default)]
struct Given {
    texts: HashMap<String, Vec<String>>,
    files: HashMap<String, Vec<(String, Bytes)>>,
}

impl Given {
    fn one(&self, name: &str) -> &str {
        self.texts.get(name).and_then(|v| v.first()).map_or("", |s| s.trim())
    }

    async fn read(req: Request, app: &App) -> Result<Self> {
        let kind = req.headers().get(header::CONTENT_TYPE).and_then(|h| h.to_str().ok()).unwrap_or("").to_string();
        let mut out = Self::default();
        let broken = |_| Error::bad("This form couldn't be read.");
        if !kind.starts_with("multipart/") {
            let body = Bytes::from_request(req, app).await.map_err(broken)?;
            for (k, v) in url::form_urlencoded::parse(&body) {
                out.texts.entry(k.into_owned()).or_default().push(v.into_owned());
            }
            return Ok(out);
        }
        let mut parts = Multipart::from_request(req, app).await.map_err(|_| Error::bad("This form couldn't be read."))?;
        while let Some(part) = parts.next_field().await.map_err(|e| Error::new(e.status(), "This form couldn't be read. It may be too large."))? {
            let name = part.name().unwrap_or("").to_string();
            let file = part.file_name().map(String::from);
            let bytes = part.bytes().await.map_err(|e| Error::new(e.status(), "This form is too large."))?;
            match file {
                // A file field that was left empty comes as a nameless, empty file.
                Some(file) if !bytes.is_empty() => out.files.entry(name).or_default().push((file, bytes)),
                Some(_) => {}
                None => out.texts.entry(name).or_default().push(String::from_utf8_lossy(&bytes).into_owned()),
            }
        }
        Ok(out)
    }
}

fn said_yes(text: &str) -> bool {
    !["false", "no", "0", "off", ""].contains(&text.trim().to_lowercase().as_str())
}

/// Checks one answer. Gives its value, or which of the bot's phrases tells people what is wrong.
fn check(f: &Field, texts: &[String]) -> std::result::Result<Value, &'static str> {
    let all: Vec<&str> = texts.iter().map(|t| t.trim()).filter(|t| !t.is_empty()).collect();
    let Some(&first) = all.first() else { return if f.needed { Err("retry") } else { Ok(Value::Null) } };
    let known = |t: &str| f.options.iter().find(|(v, shown)| v == t || shown == t).map(|(v, _)| Value::from(v.as_str())).ok_or("retryChoice");
    let number = |t: &str| t.replace(',', "").parse::<f64>().ok().filter(|n| n.is_finite());
    let day = |t: &str| chrono::NaiveDate::parse_from_str(t, "%Y-%m-%d").is_ok();
    // Dates and times compare as texts.
    let within = |fits: bool| if fits { Ok(()) } else { Err("retry") };
    Ok(match f.kind.as_str() {
        "number" | "rating" => {
            let n = number(first).ok_or("retryNumber")?;
            within(number(&f.min).is_none_or(|m| n >= m) && number(&f.max).is_none_or(|m| n <= m))?;
            openbot_core::expr::num(n)
        }
        "date" if !day(first) => return Err("retryDate"),
        "time" if chrono::NaiveTime::parse_from_str(first.get(..5).unwrap_or(first), "%H:%M").is_err() => return Err("retryTime"),
        "date" | "time" => {
            within((!day(&f.min) || first >= f.min.as_str()) && (!day(&f.max) || first <= f.max.as_str()))?;
            clip(first, 10).into()
        }
        "email" if !first.split_once('@').is_some_and(|(a, b)| !a.is_empty() && b.contains('.') && !first.contains(char::is_whitespace)) => return Err("retryEmail"),
        "phone" if first.chars().filter(char::is_ascii_digit).count() < 5 => return Err("retryPhone"),
        "yesno" => said_yes(first).into(),
        "choice" => known(first)?,
        "choices" => all.iter().map(|t| known(t)).collect::<std::result::Result<Vec<_>, _>>()?.into(),
        "list" => first.lines().map(str::trim).filter(|l| !l.is_empty()).map(Value::from).collect::<Vec<_>>().into(),
        _ => clip(first, 50_000).into(),
    })
}

/// The field a file came in, its name and what is in it.
type Uploaded = (String, String, Bytes);

/// Reads every field. Those with something wrong are marked, and then there is no result.
fn take(fields: &mut [Field], given: &Given, words: &Words) -> Option<(Map<String, Value>, Vec<Uploaded>)> {
    let (mut values, mut uploads) = (Map::new(), Vec::new());
    let mut fine = true;
    for f in fields {
        if f.kind == "file" {
            match given.files.get(&f.name).and_then(|l| l.first()) {
                Some((name, bytes)) if bytes.len() <= visitor::MAX_FILE => uploads.push((f.name.clone(), name.clone(), bytes.clone())),
                None if !f.needed => {}
                _ => {
                    fine = false;
                    f.wrong = words.say("retryFile");
                }
            }
            continue;
        }
        f.given = given.texts.get(&f.name).cloned().unwrap_or_default();
        match check(f, &f.given) {
            Ok(v) => _ = values.insert(f.name.clone(), v),
            Err(phrase) => {
                fine = false;
                f.wrong = words.say(phrase);
            }
        }
    }
    fine.then_some((values, uploads))
}

// ---- Forms -------------------------------------------------------------------------------------------

fn questions(bot: &Bot, r: &Routine, words: &Words) -> Vec<Field> {
    let (own, lang) = (&bot.default_language, words.lang);
    if !r.agent.is_empty() {
        // An agent is told in words.
        return vec![Field { name: "text".into(), label: words.say("placeholder"), kind: "long".into(), needed: true, ..Default::default() }];
    }
    let inputs = bot.flows.get(&r.flow).map(|f| f.inputs.as_slice()).unwrap_or_default();
    let field = |p: &Param| {
        let label = [pick(&p.label, lang, own), p.about.trim(), p.name.trim()].into_iter().find(|t| !t.is_empty()).unwrap_or("").to_string();
        let shown = |i: usize, o: &str| p.names.get(i).map(|n| pick(n, lang, own)).filter(|n| !n.is_empty()).unwrap_or(o).to_string();
        let options = p.options.iter().enumerate().filter(|(_, o)| !o.trim().is_empty()).map(|(i, o)| (o.trim().to_string(), shown(i, o.trim()))).collect();
        Field { name: p.name.trim().into(), label, kind: p.kind.clone(), needed: p.needed, options, ..Default::default() }
    };
    // What the author says itself isn't asked.
    let told = |p: &Param| r.values.iter().any(|v| v.var.trim() == p.name.trim() && !v.value.trim().is_empty());
    inputs.iter().filter(|p| !p.name.trim().is_empty() && !told(p)).map(field).collect()
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Asked {
    lang: String,
    #[serde(rename = "_again")]
    again: String,
    #[serde(flatten)]
    rest: HashMap<String, String>,
}

struct Open {
    loaded: std::sync::Arc<Loaded>,
    r: Routine,
    lang: String,
    who: String,
}

/// Finds a form, and whether this person may see it.
fn open(app: &App, headers: &HeaderMap, bot: &str, id: &str, q: &Asked) -> Result<std::result::Result<Open, Response>> {
    let (loaded, r) = runs::routine_of(app, bot, id, "form")?;
    let lang = speaks(&loaded.bot, headers, &q.lang);
    let user = identify(app, headers).filter(|_| same_origin(headers));
    if !r.open && user.is_none() {
        // A link from an email arrives without the cookie the first time. The same page then loads itself.
        if q.again.is_empty() {
            let page = "<!doctype html><meta charset=\"utf-8\"><meta http-equiv=\"refresh\" content=\"0;url=?_again=1\"><p><a href=\"?_again=1\">…</a></p>";
            return Ok(Err(([(header::CACHE_CONTROL, "no-store")], Html(page)).into_response()));
        }
        let packs = app.packs();
        let words = Words { packs: &packs, lang: &lang };
        let body = "<div class=\"said\"><p>This form is for colleagues. <a href=\"/\">Sign in</a>, then open it again.</p></div>".to_string();
        return Ok(Err(Page { bot: &loaded.bot, words: &words, title: &title(&loaded.bot, &r, &lang), body, langs: vec![], status: StatusCode::UNAUTHORIZED }.respond()));
    }
    Ok(Ok(Open { loaded, r, lang, who: user.map(|u| u.name).unwrap_or_default() }))
}

fn title(bot: &Bot, r: &Routine, lang: &str) -> String {
    let own = &bot.default_language;
    [pick(&r.title, lang, own), r.name.trim(), pick(&bot.look.title, lang, own), bot.name.trim()].into_iter().find(|t| !t.is_empty()).unwrap_or("").to_string()
}

fn form_page(app: &App, o: &Open, fields: &[Field], status: StatusCode) -> Response {
    let packs = app.packs();
    let (bot, words) = (&o.loaded.bot, Words { packs: &packs, lang: &o.lang });
    let own = &bot.default_language;
    let intro = pick(&o.r.text, &o.lang, own);
    let button = Some(pick(&o.r.button, &o.lang, own)).filter(|b| !b.is_empty()).map_or_else(|| words.say("send"), String::from);
    let body = format!(
        "{}<form method=\"post\" action=\"?lang={}\" enctype=\"multipart/form-data\" data-wait=\"{}\">{}<div class=\"trap\" aria-hidden=\"true\"><input name=\"{TRAP}\" tabindex=\"-1\" autocomplete=\"off\"></div><div class=\"ways\"><button class=\"go\">{}</button></div></form>",
        if intro.is_empty() { String::new() } else { format!("<div class=\"said\">{}</div>", convert::html(intro)) },
        escape(&o.lang),
        escape(&words.say("thinking")),
        fields.iter().enumerate().map(|(i, f)| input(f, &words, i)).collect::<String>(),
        escape(&button)
    );
    Page { bot, words: &words, title: &title(bot, &o.r, &o.lang), body, langs: languages(bot, &packs, &o.lang), status }.respond()
}

/// The empty form, or one that the address has filled in partly, as in `?hall=Engines`.
pub async fn show(State(app): State<App>, headers: HeaderMap, Path((bot, id)): Path<(String, String)>, Query(q): Query<Asked>) -> Result<Response> {
    let o = match open(&app, &headers, &bot, &id, &q)? {
        Ok(o) => o,
        Err(page) => return Ok(page),
    };
    let packs = app.packs();
    let mut fields = questions(&o.loaded.bot, &o.r, &Words { packs: &packs, lang: &o.lang });
    for f in &mut fields {
        f.given = q.rest.get(&f.name).map(|v| clip(v, 2000)).into_iter().collect();
    }
    Ok(form_page(&app, &o, &fields, StatusCode::OK))
}

/// Starts what the form is for, with what was filled in.
pub async fn send(
    State(app): State<App>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path((bot, id)): Path<(String, String)>,
    Query(q): Query<Asked>,
    req: Request,
) -> Result<Response> {
    app.hub.allow(&app, ip, "form", 20)?;
    let again = Asked { again: "1".into(), ..q };
    let o = match open(&app, &headers, &bot, &id, &again)? {
        Ok(o) => o,
        Err(page) => return Ok(page),
    };
    let given = Given::read(req, &app).await?;
    let packs = app.packs();
    let words = Words { packs: &packs, lang: &o.lang };
    let mut fields = questions(&o.loaded.bot, &o.r, &words);
    let Some((mut values, uploads)) = take(&mut fields, &given, &words) else {
        return Ok(form_page(&app, &o, &fields, StatusCode::UNPROCESSABLE_ENTITY));
    };
    let mut answer = None;
    // A program that filled in the trap is told that all went well.
    if given.one(TRAP).is_empty() {
        if !uploads.is_empty() {
            let keeper = runs::keeper(&app, &bot)?;
            for (field, name, bytes) in uploads {
                let name = files::safe_name(name.rsplit(['/', '\\']).next().unwrap_or(""));
                values.insert(field, files::keep(&app, &keeper, &name, &visitor::kind_of(&bytes, &name), &bytes)?);
            }
        }
        let event = json!({ "values": values, "lang": o.lang, "by": o.who });
        let started = runs::start(&app, runs::Order { values: values.clone(), lang: o.lang.clone(), ..runs::Order::of(&bot, &id, &o.r, event) })?;
        if o.r.reply {
            answer = tokio::time::timeout(runs::PATIENCE, started.answer).await.ok().and_then(std::result::Result::ok);
        }
    }
    let head = |a: &runs::Answer, name: &str| a.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
    if let Some(a) = &answer {
        // An "answer" step may send people somewhere else, or show a page of its own.
        if let Some(to) = head(a, "location").filter(|t| t.starts_with("https://") || t.starts_with("http://") || t.starts_with('/')) {
            return Ok(Redirect::to(&to).into_response());
        }
        if head(a, "content-type").is_some_and(|k| k.starts_with("text/html")) {
            return Ok(runs::respond(answer.expect("just looked at")));
        }
    }
    let (bot, own) = (&o.loaded.bot, &o.loaded.bot.default_language);
    let failed = answer.as_ref().is_some_and(|a| a.status >= 400);
    let mut body = String::from("<div class=\"said\" role=\"status\">");
    if failed {
        // Strangers don't need to know what went wrong inside.
        body.push_str(&format!("<p>{}</p>", escape(&words.say("unavailable"))));
        if let Some(why) = answer.as_ref().and_then(|a| a.body["error"].as_str()).filter(|_| !o.who.is_empty()) {
            body.push_str(&format!("<pre>{}</pre>", escape(why)));
        }
    } else {
        let got = answer.map(|a| a.body).unwrap_or_default();
        let said = pick(&o.r.done, &o.lang, own);
        let own_words = said.contains("{{");
        if !said.is_empty() {
            values.insert("result".into(), got.clone());
            let scope = openbot_core::expr::Scope { vars: &values, extra: vec![], clock: runtime::clock(bot) };
            body.push_str(&convert::html(&openbot_core::template::render(said, &scope)));
        }
        let shown = if own_words && said.contains("result") { String::new() } else { result(&got) };
        if said.is_empty() && shown.is_empty() {
            body.push_str(&format!("<p>{}</p>", escape(&words.say("thanks"))));
        }
        body.push_str(&shown);
    }
    body.push_str(&format!("</div><p><a href=\"?lang={}\">{}</a></p>", escape(&o.lang), escape(&words.say("restart"))));
    Ok(Page { bot, words: &words, title: &title(bot, &o.r, &o.lang), body, langs: vec![], status: if failed { StatusCode::BAD_GATEWAY } else { StatusCode::OK } }
        .respond())
}

// ---- Decisions ---------------------------------------------------------------------------------------

/// What has to be decided, as fields and buttons.
fn matter(asks: &Value) -> Matter {
    let text = |v: &Value| to_text(v).trim().to_string();
    if asks["tool"].is_string() {
        let what = serde_json::to_string_pretty(&asks["input"]).unwrap_or_default();
        let ways = vec![("yes".into(), "Allow".into()), ("no".into(), "Don't allow".into())];
        return Matter {
            title: format!("{} wants to do something", text(&asks["agent"])),
            text: format!("**{}**\n```\n{what}\n```", text(&asks["tool"])),
            fields: vec![],
            ways,
        };
    }
    let field = |f: &Value| {
        let options: Vec<(String, String)> = f["choices"].as_array().into_iter().flatten().map(|c| (text(&c["value"]), text(&c["label"]))).collect();
        let kind = match f["expect"].as_str().unwrap_or("") {
            "text" => "long",
            k if k.starts_with("entity:") => "choice",
            k => k,
        };
        let given = match &f["value"] {
            Value::Array(a) => a.iter().map(to_text).collect(),
            Value::Null => vec![],
            v => vec![to_text(v)],
        };
        Field {
            name: text(&f["var"]),
            label: text(&f["label"]),
            about: text(&f["about"]),
            kind: kind.into(),
            needed: f["optional"] != true,
            options,
            given,
            min: text(&f["min"]),
            max: text(&f["max"]),
            ..Default::default()
        }
    };
    let ways = asks["ways"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|w| (text(&w["id"]), Some(text(&w["name"])).filter(|n| !n.is_empty()).unwrap_or_else(|| text(&w["id"]))))
        .collect();
    let fields = asks["fields"].as_array().into_iter().flatten().filter(|f| f["expect"] != "file").map(field).collect();
    Matter { title: text(&asks["title"]), text: text(&asks["text"]), fields, ways }
}

fn decide_page(app: &App, bot: &Bot, title: &str, body: String, status: StatusCode) -> Response {
    let packs = app.packs();
    let title = if title.is_empty() { "Something to decide" } else { title };
    Page { bot, words: &Words { packs: &packs, lang: "en" }, title, body, langs: vec![], status }.respond()
}

/// What a colleague has to decide.
struct Matter {
    title: String,
    text: String,
    fields: Vec<Field>,
    /// The ids and names of the ways out.
    ways: Vec<(String, String)>,
}

fn decision(app: &App, bot: &Bot, about: &Matter, who: &str, note: &str, problem: &str) -> Response {
    let Matter { title, text, fields, ways } = about;
    let packs = app.packs();
    let words = Words { packs: &packs, lang: "en" };
    let mut all: String = fields.iter().enumerate().map(|(i, f)| input(f, &words, i)).collect();
    all.push_str(&input(&Field { name: "_note".into(), label: "Remark".into(), kind: "long".into(), given: vec![note.into()], ..Default::default() }, &words, 900));
    if who.is_empty() {
        all.push_str(&input(&Field { name: "_by".into(), label: "Your name".into(), kind: "text".into(), ..Default::default() }, &words, 901));
    }
    // Only the first way needs all the answers, so the browser doesn't insist on them for the others.
    let buttons: String = ways
        .iter()
        .enumerate()
        .map(|(i, (id, name))| {
            format!("<button name=\"_way\" value=\"{}\"{}>{}</button>", escape(id), if i == 0 { " class=\"go\"" } else { " formnovalidate" }, escape(name))
        })
        .collect();
    let body = format!(
        "{}{}<form method=\"post\" enctype=\"multipart/form-data\" data-wait=\"One moment…\">{all}<div class=\"ways\">{buttons}</div></form>",
        if text.is_empty() { String::new() } else { format!("<div class=\"said\">{}</div>", convert::html(text)) },
        if problem.is_empty() { String::new() } else { format!("<p class=\"wrong\" role=\"alert\">{}</p>", escape(problem)) },
    );
    decide_page(app, bot, title, body, if problem.is_empty() { StatusCode::OK } else { StatusCode::UNPROCESSABLE_ENTITY })
}

fn decided(app: &App, bot: &Bot, text: &str) -> Response {
    decide_page(app, bot, bot.name.trim(), format!("<div class=\"said\" role=\"status\"><p>{}</p></div>", escape(text)), StatusCode::OK)
}

fn checked(app: &App, id: &str, token: &str) -> Result<std::sync::Arc<runtime::Live>> {
    if !same(token, &runs::token(app, "decide", id)) {
        return Err(Error::new(StatusCode::NOT_FOUND, "There is nothing here."));
    }
    find(app, id)
}

pub async fn ask(State(app): State<App>, headers: HeaderMap, Path((id, token)): Path<(String, String)>) -> Result<Response> {
    let live = checked(&app, &id, &token)?;
    let loaded = live.loaded();
    let asks = runtime::asks(&app, &live, &*live.state.lock().await).await;
    let Some(asks) = asks else { return Ok(decided(&app, &loaded.bot, "This has been decided already.")) };
    let about = matter(&asks);
    let who = identify(&app, &headers).map(|u| u.name).unwrap_or_default();
    Ok(decision(&app, &loaded.bot, &about, &who, "", ""))
}

pub async fn settle(State(app): State<App>, ClientIp(ip): ClientIp, headers: HeaderMap, Path((id, token)): Path<(String, String)>, req: Request) -> Result<Response> {
    app.hub.allow(&app, ip, "form", 20)?;
    let live = checked(&app, &id, &token)?;
    let given = Given::read(req, &app).await?;
    let loaded = live.loaded();
    let asks = runtime::asks(&app, &live, &*live.state.lock().await).await;
    let Some(asks) = asks else { return Ok(decided(&app, &loaded.bot, "This has been decided already.")) };
    let mut about = matter(&asks);
    let (way, note) = (given.one("_way").to_string(), clip(given.one("_note"), 4000));
    let user = identify(&app, &headers).filter(|_| same_origin(&headers)).map(|u| u.name).unwrap_or_default();
    if about.ways.first().is_none_or(|w| w.0 != way) {
        about.fields.iter_mut().for_each(|f| f.needed = false);
    }
    let packs = app.packs();
    let Some((values, _)) = take(&mut about.fields, &given, &Words { packs: &packs, lang: "en" }) else {
        return Ok(decision(&app, &loaded.bot, &about, &user, &note, "Something is missing or doesn't fit."));
    };
    let by = if user.is_empty() { clip(given.one("_by"), 60) } else { user.clone() };
    match runtime::decide(&app, &live, &way, &by, &note, values.into()).await {
        Ok(()) => {
            app.db().log(if by.is_empty() { "By email" } else { &by }, "decided", &format!("{id}: {way}"));
            let name = about.ways.iter().find(|w| w.0 == way).map_or(way.as_str(), |w| w.1.as_str());
            Ok(decided(&app, &loaded.bot, &format!("Thank you. It was settled with \"{name}\".")))
        }
        Err(e) if e.status == StatusCode::CONFLICT => Ok(decided(&app, &loaded.bot, &e.text)),
        Err(e) => Ok(decision(&app, &loaded.bot, &about, &user, &note, &e.text)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(kind: &str, needed: bool) -> Field {
        Field { kind: kind.into(), needed, options: vec![("a".into(), "ಅ".into()), ("b".into(), "B".into())], ..Default::default() }
    }

    #[test]
    fn answers_are_checked() {
        let say = |kind: &str, texts: &[&str]| check(&field(kind, true), &texts.iter().map(|t| t.to_string()).collect::<Vec<_>>());
        assert_eq!(say("number", &["1,250.5"]), Ok(json!(1250.5)));
        assert_eq!(say("number", &["many"]), Err("retryNumber"));
        assert_eq!(say("date", &["2026-02-30"]), Err("retryDate"));
        assert_eq!(say("date", &["2026-02-28"]), Ok(json!("2026-02-28")));
        assert_eq!(say("time", &["25:00"]), Err("retryTime"));
        assert_eq!(say("time", &["ಎಂಟು"]), Err("retryTime"));
        assert_eq!((say("email", &["a@b"]), say("email", &["a@b.in"])), (Err("retryEmail"), Ok(json!("a@b.in"))));
        assert_eq!((say("choice", &["ಅ"]), say("choice", &["c"])), (Ok(json!("a")), Err("retryChoice")));
        assert_eq!(say("choices", &["b", "a"]), Ok(json!(["b", "a"])));
        assert_eq!(say("list", &["x\n\n y "]), Ok(json!(["x", "y"])));
        assert_eq!((say("yesno", &["false"]), say("text", &["  "])), (Ok(json!(false)), Err("retry")));
        assert_eq!(check(&field("number", false), &[]), Ok(Value::Null));
        let limits = Field { min: "2".into(), max: "5".into(), ..field("number", true) };
        assert!(check(&limits, &["6".into()]).is_err() && check(&limits, &["5".into()]).is_ok());
    }

    #[test]
    fn pages_escape_what_people_write() {
        let packs = Packs::default();
        let f = Field {
            name: "x\"><script>".into(),
            label: "<b>".into(),
            kind: "text".into(),
            given: vec!["\"><img src=x>".into()],
            wrong: "<i>".into(),
            ..Default::default()
        };
        let html = input(&f, &Words { packs: &packs, lang: "en" }, 1);
        assert!(!html.contains("<script>") && !html.contains("<img") && !html.contains("<b>") && !html.contains("<i>"), "{html}");
        assert!(!result(&json!({ "url": "javascript:alert(1)\"", "name": "<x>" })).contains("<x>"));
        assert_eq!((behind_text("#ffffff"), behind_text("#0d1117")), (("#ffffff".into(), "#0d1117"), ("#0d1117".into(), "#fff")));
        assert_eq!((behind_text("#2f81f7"), behind_text("#3fb950")), (("#2972d9".into(), "#fff"), ("#2d853a".into(), "#fff")));
    }

    #[test]
    fn languages_of_a_page() {
        let mut bot = openbot_core::engine::blank("b", "B", "en");
        bot.languages = vec!["en".into(), "kn".into(), "pt-BR".into()];
        let mut h = HeaderMap::new();
        assert_eq!(speaks(&bot, &h, ""), "en");
        assert_eq!(speaks(&bot, &h, "kn-IN"), "kn");
        h.insert(header::ACCEPT_LANGUAGE, "ta, pt;q=0.9, en;q=0.5".parse().unwrap());
        assert_eq!(speaks(&bot, &h, ""), "pt-BR");
        assert_eq!(speaks(&bot, &h, "xx"), "pt-BR");
    }
}
