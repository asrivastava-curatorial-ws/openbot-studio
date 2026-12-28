//! Tools for agents and flows: made from an OpenAPI description, a `curl` command or an MCP server, tried
//! out, and compared with what their maker says about them today.

use crate::app::App;
use crate::auth::Editor;
use crate::error::{Error, Result};
use crate::publish::{host_allowed, host_of};
use crate::runtime::{self, Gear, Live};
use crate::{effects, files, mcp, signin};
use axum::extract::{Path, State};
use axum::Json;
use openbot_core::engine::{clip, Outcome};
use openbot_core::expr::to_text;
use openbot_core::model::{Header, Origin, Tool};
use openbot_core::{Effect, Session};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::time::Instant;

/// How deep references are followed. Descriptions come from strangers.
const DEEP: usize = 8;
/// The parts of a tool that its maker's description decides.
const FROM_MAKER: [&str; 8] = ["about", "schema", "method", "url", "query", "headers", "body", "encode"];

/// One thing a service can do.
pub struct Found {
    pub id: String,
    pub group: String,
    pub tool: Tool,
    /// What doesn't work the way it is described there.
    pub notes: Vec<String>,
}

pub struct Description {
    pub title: String,
    pub found: Vec<Found>,
    /// Keys that the service wants, by the names they will have in Settings.
    pub secrets: Vec<Key>,
}

/// A way in that a description names.
pub struct Key {
    id: String,
    /// The name it has in Settings.
    pub name: String,
    pub about: String,
    /// The values of a sign-in, where people or programs get tokens with OAuth 2.
    pub signin: Value,
}

/// A short name of letters, digits and `_`.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in openbot_core::text::fold(s).chars() {
        match c {
            'a'..='z' | '0'..='9' => out.push(c),
            _ if !out.is_empty() && !out.ends_with('_') => out.push('_'),
            _ => {}
        }
    }
    let out = clip(out.trim_matches('_'), 40).trim_end_matches('…').to_string();
    if out.is_empty() || out.starts_with(|c: char| c.is_ascii_digit()) {
        format!("x{out}")
    } else {
        out
    }
}

// ---- OpenAPI ----------------------------------------------------------------------------------------

fn follow<'a>(root: &'a Value, mut v: &'a Value) -> &'a Value {
    for _ in 0..DEEP {
        let Some(to) = v["$ref"].as_str() else { return v };
        let Some(next) = to.strip_prefix('#').and_then(|p| root.pointer(p)) else { return &Value::Null };
        v = next;
    }
    &Value::Null
}

/// A schema with its references filled in, as models want it.
fn whole(root: &Value, v: &Value, deep: usize) -> Value {
    if deep > DEEP {
        return json!({});
    }
    match follow(root, v) {
        Value::Object(m) => {
            let mut out = Map::new();
            for (k, x) in m {
                match k.as_str() {
                    // What models don't need, or don't take.
                    "example" | "examples" | "xml" | "externalDocs" | "discriminator" | "readOnly" | "writeOnly" | "deprecated" | "title" => {}
                    k if k.starts_with("x-") => {}
                    "allOf" => {
                        // One object with everything in it.
                        for part in x.as_array().into_iter().flatten() {
                            if let Value::Object(p) = whole(root, part, deep + 1) {
                                for (k, v) in p {
                                    match (out.get_mut(&k), v) {
                                        (Some(Value::Object(a)), Value::Object(b)) => a.extend(b),
                                        (Some(Value::Array(a)), Value::Array(b)) => a.extend(b),
                                        (_, v) => {
                                            out.insert(k, v);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    "properties" => {
                        let own: Map<String, Value> = x
                            .as_object()
                            .into_iter()
                            .flatten()
                            .filter(|(_, p)| follow(root, p)["readOnly"] != true)
                            .map(|(k, p)| (k.clone(), whole(root, p, deep + 1)))
                            .collect();
                        match out.get_mut("properties").and_then(Value::as_object_mut) {
                            Some(have) => have.extend(own),
                            None => _ = out.insert("properties".into(), own.into()),
                        }
                    }
                    _ => _ = out.insert(k.clone(), whole(root, x, deep + 1)),
                }
            }
            out.into()
        }
        Value::Array(a) => a.iter().map(|x| whole(root, x, deep + 1)).collect(),
        v => v.clone(),
    }
}

/// Reads an OpenAPI 3 or Swagger 2 description, as JSON or YAML. `from` is where it was found.
pub fn openapi(text: &str, from: &str) -> Result<Description> {
    let wrong = || Error::bad("This isn't an OpenAPI description. It should begin with \"openapi\" or \"swagger\".");
    let doc: Value = serde_json::from_str(text).or_else(|_| serde_yaml_ng::from_str(text)).map_err(|_| wrong())?;
    let old = doc["swagger"].is_string();
    if !old && !doc["openapi"].is_string() {
        return Err(wrong());
    }
    let title = to_text(&doc["info"]["title"]);
    let page = reqwest::Url::parse(from).ok();
    let base = address(&doc, old, page.as_ref());
    let name = slug(if title.trim().is_empty() { "service" } else { title.trim() });
    let schemes = if old { &doc["securityDefinitions"] } else { &doc["components"]["securitySchemes"] };
    let mut keys: Vec<Key> = Vec::new();
    let mut found = Vec::new();
    for (path, item) in doc["paths"].as_object().into_iter().flatten() {
        let item = follow(&doc, item);
        for (method, op) in item.as_object().into_iter().flatten().filter(|(m, _)| ["get", "post", "put", "patch", "delete", "head", "options"].contains(&m.as_str())) {
            // Closer to the operation counts more.
            let own = [&op["servers"], &item["servers"]].map(|s| server(s, page.as_ref())).into_iter().find(|s| !s.is_empty());
            let mut f = operation(&doc, path, method, item, op, old);
            f.tool.url = format!("{}{}", own.as_ref().unwrap_or(&base), f.tool.url);
            let wanted = if op["security"].is_array() { &op["security"] } else { &doc["security"] };
            secure(&doc, &name, wanted, schemes, &mut f, &mut keys);
            f.tool.origin = Origin { url: from.into(), id: f.id.clone(), name: to_text(&op["operationId"]), was: snapshot(&f.tool) };
            found.push(f);
        }
    }
    if found.is_empty() {
        return Err(Error::bad("There is nothing to call in this description."));
    }
    // Where a description names no server, the address has to be filled in by hand.
    if base.is_empty() || base.ends_with("://") {
        for f in &mut found {
            f.notes.push("The description doesn't say where the service is. Fill in the start of the address.".into());
            f.tool.url = format!("https://[server]{}", f.tool.url.trim_start_matches("https://").trim_start_matches("http://"));
        }
    } else if base.contains('[') {
        found.iter_mut().for_each(|f| f.notes.push(format!("Fill in what is in brackets in the address: {base}")));
    }
    Ok(Description { title, found, secrets: keys })
}

/// Where the whole service is.
fn address(doc: &Value, old: bool, page: Option<&reqwest::Url>) -> String {
    if !old {
        let named = server(&doc["servers"], page);
        // Without any, the service is where its description is.
        let beside = || page.and_then(|p| p.join("/").ok()).map(|u| u.as_str().trim_end_matches('/').to_string());
        return if named.is_empty() { beside().unwrap_or_default() } else { named };
    }
    let near = || page.and_then(|u| u.host_str().map(|h| u.port().map_or(h.to_string(), |p| format!("{h}:{p}"))));
    let host = doc["host"].as_str().map(String::from).or_else(near).unwrap_or_default();
    let schemes: Vec<&str> = doc["schemes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let scheme = match schemes.first() {
        None => page.map_or("https", |u| u.scheme()),
        Some(_) if schemes.contains(&"https") => "https",
        Some(first) => first,
    };
    format!("{scheme}://{host}{}", doc["basePath"].as_str().unwrap_or("").trim_end_matches('/'))
}

/// The first server's address, with its variables at their usual values.
fn server(servers: &Value, page: Option<&reqwest::Url>) -> String {
    let Some(s) = servers.as_array().and_then(|a| a.first()) else { return String::new() };
    let mut url = to_text(&s["url"]);
    for (k, v) in s["variables"].as_object().into_iter().flatten() {
        url = url.replace(&format!("{{{k}}}"), &to_text(&v["default"]));
    }
    // It may be given relative to the description.
    if !url.starts_with("http") {
        url = page.and_then(|p| p.join(&url).ok()).map_or(url, |u| u.to_string());
    }
    // What is left open is for the author to fill in.
    url.replace('{', "[").replace('}', "]").trim_end_matches('/').into()
}

fn operation(doc: &Value, path: &str, method: &str, item: &Value, op: &Value, old: bool) -> Found {
    let mut notes = Vec::new();
    let text = |v: &Value| v.as_str().unwrap_or("").trim().to_string();
    let (summary, long) = (text(&op["summary"]), text(&op["description"]));
    let readable = |id: &str| {
        let mut out = String::new();
        for c in id.chars() {
            if c == '_' || c == '-' || c == '.' || c == '/' {
                out.push(' ');
            } else if c.is_uppercase() && !out.is_empty() && !out.ends_with(|p: char| p.is_uppercase() || p == ' ') {
                out.push(' ');
                out.extend(c.to_lowercase());
            } else {
                out.push(c);
            }
        }
        let mut chars = out.trim().chars();
        chars.next().map(|c| c.to_uppercase().chain(chars).collect::<String>()).unwrap_or_default()
    };
    let name = if !summary.is_empty() {
        summary.trim_end_matches('.').to_string()
    } else if !text(&op["operationId"]).is_empty() {
        readable(&text(&op["operationId"]))
    } else {
        format!("{} {path}", method.to_uppercase())
    };
    let about = if long.is_empty() || long == summary {
        summary
    } else if summary.is_empty() || long.starts_with(&summary) {
        long
    } else {
        format!("{summary}. {long}")
    };
    let mut tool = Tool {
        name: clip(&name, 60),
        about: clip(&openbot_core::convert::plain(&about), 1000),
        method: method.to_uppercase(),
        url: path.into(),
        schema: Value::Null,
        ..Default::default()
    };
    let (mut properties, mut required): (Map<String, Value>, Vec<Value>) = (Map::new(), Vec::new());
    // Two inputs of the same name get different ones.
    let put = |name: &str, rule: Value, needed: bool, properties: &mut Map<String, Value>, required: &mut Vec<Value>| -> String {
        let plain: String = name.chars().map(|c| if c.is_alphanumeric() || c == '_' { c } else { '_' }).collect();
        let plain = if plain.starts_with(|c: char| c.is_ascii_digit()) { format!("_{plain}") } else { plain };
        let free = (1..).map(|n| if n == 1 { plain.clone() } else { format!("{plain}_{n}") }).find(|n| !properties.contains_key(n)).unwrap_or(plain);
        properties.insert(free.clone(), rule);
        if needed {
            required.push(free.clone().into());
        }
        free
    };
    let mut parameters: Vec<&Value> =
        item["parameters"].as_array().into_iter().flatten().chain(op["parameters"].as_array().into_iter().flatten()).map(|p| follow(doc, p)).collect();
    // What an operation says about a parameter counts more than what is said for all.
    for i in (0..parameters.len()).rev() {
        let same = |p: &&Value| p["name"] == parameters[i]["name"] && p["in"] == parameters[i]["in"];
        if parameters[i + 1..].iter().any(same) {
            parameters.remove(i);
        }
    }
    let mut form = Map::new();
    for p in parameters {
        let name = text(&p["name"]);
        let kind = text(&p["in"]);
        let mut rule = if p["schema"].is_object() {
            whole(doc, &p["schema"], 0)
        } else if let Some(c) = p["content"].as_object().and_then(|c| c.values().next()) {
            whole(doc, &c["schema"], 0)
        } else {
            let keep = ["type", "format", "enum", "items", "minimum", "maximum", "default"];
            Value::Object(keep.iter().filter(|k| !p[**k].is_null()).map(|k| (k.to_string(), whole(doc, &p[*k], 0))).collect())
        };
        if !rule.is_object() {
            rule = json!({ "type": "string" });
        }
        let about = text(&p["description"]);
        if !about.is_empty() {
            rule["description"] = clip(&about, 500).into();
        }
        let needed = p["required"] == true;
        match kind.as_str() {
            "path" => {
                let input = put(&name, rule, true, &mut properties, &mut required);
                tool.url = tool.url.replace(&format!("{{{name}}}"), &format!("{{{{input.{input}}}}}"));
            }
            "query" => {
                let many = rule["type"] == "array" && (p["explode"] == false || p["collectionFormat"] == "csv");
                let input = put(&name, rule, needed, &mut properties, &mut required);
                tool.query.push(Header { name, value: if many { format!("=join(input.{input}, \",\")") } else { format!("=input.{input}") } });
            }
            "header" if !["accept", "content-type", "authorization"].contains(&name.to_lowercase().as_str()) => {
                let input = put(&name, rule, needed, &mut properties, &mut required);
                tool.headers.push(Header { name, value: format!("{{{{input.{input}}}}}") });
            }
            "body" => body(&rule, needed, &mut tool, &mut properties, &mut required, &put),
            "formData" => {
                if p["type"] == "file" {
                    notes.push(format!("It also takes a file (\"{name}\"), which can't be sent from here."));
                    continue;
                }
                let input = put(&name, rule, needed, &mut properties, &mut required);
                form.insert(name, format!("=input.{input}").into());
            }
            "cookie" => notes.push(format!("It wants a cookie (\"{name}\"). Add it as a header if it is needed.")),
            _ => {}
        }
    }
    // Some descriptions forget to list what stands in the address.
    for part in path.split('{').skip(1).filter_map(|p| p.split_once('}')).map(|p| p.0) {
        if tool.url.replace("{{", "").contains(&format!("{{{part}}}")) {
            let input = put(part, json!({ "type": "string" }), true, &mut properties, &mut required);
            tool.url = tool.url.replace(&format!("{{{part}}}"), &format!("{{{{input.{input}}}}}"));
        }
    }
    if !form.is_empty() {
        tool.body = form.into();
        tool.encode = "form".into();
    }
    if !old {
        let request = follow(doc, &op["requestBody"]);
        let content = request["content"].as_object().cloned().unwrap_or_default();
        let kind = |name: &str| {
            content.iter().find(|(k, _)| k.split(';').next().unwrap_or("").trim() == name || (name == "application/json" && k.ends_with("+json"))).map(|(_, v)| v.clone())
        };
        if let Some(c) = kind("application/json").or_else(|| kind("*/*")) {
            body(&whole(doc, &c["schema"], 0), request["required"] == true, &mut tool, &mut properties, &mut required, &put);
        } else if let Some(c) = kind("application/x-www-form-urlencoded").or_else(|| kind("multipart/form-data")) {
            tool.encode = "form".into();
            body(&whole(doc, &c["schema"], 0), request["required"] == true, &mut tool, &mut properties, &mut required, &put);
            if kind("application/x-www-form-urlencoded").is_none() {
                notes.push("It wants a form with files, of which only the plain fields can be sent from here.".into());
            }
        } else if let Some((k, _)) = content.iter().next() {
            let input = put("body", json!({ "type": "string", "description": format!("The whole {k}") }), request["required"] == true, &mut properties, &mut required);
            tool.body = format!("{{{{input.{input}}}}}").into();
            tool.headers.push(Header { name: "Content-Type".into(), value: k.clone() });
        }
    }
    let mut schema = json!({ "type": "object", "properties": properties });
    if !required.is_empty() {
        schema["required"] = required.into();
    }
    tool.schema = schema;
    if op["deprecated"] == true {
        notes.push("Its maker is going to remove this one.".into());
    }
    let group = op["tags"][0].as_str().unwrap_or("").to_string();
    Found { id: format!("{} {path}", method.to_uppercase()), group, tool, notes }
}

type Put<'a> = &'a dyn Fn(&str, Value, bool, &mut Map<String, Value>, &mut Vec<Value>) -> String;

/// Makes inputs of what a request's body holds.
fn body(rule: &Value, needed: bool, tool: &mut Tool, properties: &mut Map<String, Value>, required: &mut Vec<Value>, put: Put) {
    match rule["properties"].as_object().filter(|p| !p.is_empty()) {
        Some(parts) => {
            let musts: Vec<&str> = rule["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let mut out = Map::new();
            for (name, part) in parts {
                let input = put(name, part.clone(), needed && musts.contains(&name.as_str()), properties, required);
                out.insert(name.clone(), format!("=input.{input}").into());
            }
            tool.body = out.into();
        }
        None => {
            let mut rule = if rule.is_object() { rule.clone() } else { json!({}) };
            if rule["description"].is_null() {
                rule["description"] = "What to send.".into();
            }
            let input = put("body", rule, needed, properties, required);
            tool.body = format!("=input.{input}").into();
        }
    }
}

/// Puts the keys that a service wants where it wants them. They are kept in Settings, never in the bot.
fn secure(doc: &Value, name: &str, wanted: &Value, schemes: &Value, f: &mut Found, keys: &mut Vec<Key>) {
    // One way in is enough; the first one that isn't "none".
    let Some(first) = wanted.as_array().and_then(|a| a.iter().find(|w| w.as_object().is_some_and(|o| !o.is_empty()))) else { return };
    let mut all: Vec<(&String, &Value, &Value)> = first.as_object().into_iter().flatten().map(|(id, wanted)| (id, wanted, follow(doc, &schemes[id]))).collect();
    // Some describe one sign-in several times over. The way that people and servers can use counts.
    all.sort_by_key(|(_, _, s)| s["type"] == "oauth2" && oauth(s).is_null());
    for (id, wanted, s) in all {
        let bearer = matches!(s["type"].as_str(), Some("oauth2" | "openIdConnect" | "basic")) || s["type"] == "http";
        if bearer && f.tool.headers.iter().any(|h| h.name == "Authorization") {
            continue;
        }
        // Most services want one key. Further ones get names of their own.
        let known = keys.iter().find(|k| k.id == *id).map(|k| k.name.clone());
        let key = known.unwrap_or_else(|| if keys.is_empty() { name.to_string() } else { format!("{name}_{}", slug(id)) });
        let mut head = |k: &str, v: String| f.tool.headers.push(Header { name: k.into(), value: v });
        let what = match (s["type"].as_str().unwrap_or(""), s["scheme"].as_str().unwrap_or("").to_lowercase().as_str(), s["in"].as_str().unwrap_or("")) {
            ("apiKey", _, "query") => {
                f.tool.query.push(Header { name: to_text(&s["name"]), value: format!("{{{{secret.{key}}}}}") });
                "An API key"
            }
            ("apiKey", _, "cookie") => {
                head("Cookie", format!("{}={{{{secret.{key}}}}}", to_text(&s["name"])));
                "the value of a cookie"
            }
            ("apiKey", ..) => {
                head(&to_text(&s["name"]), format!("{{{{secret.{key}}}}}"));
                "An API key"
            }
            ("basic", ..) | ("http", "basic", _) => {
                head("Authorization", format!("Basic {{{{base64(secret.{key})}}}}"));
                "A user name and password, written as name:password"
            }
            ("http" | "oauth2" | "openIdConnect", ..) => {
                head("Authorization", format!("Bearer {{{{secret.{key}}}}}"));
                "An access token"
            }
            _ => continue,
        };
        if !keys.iter().any(|k| k.id == *id) {
            let signin = oauth(s);
            keys.push(Key { id: id.clone(), name: key, about: if signin.is_null() { what } else { "An account to sign in with" }.into(), signin });
        }
        // What the operations need is collected, as nobody knows yet which of them will be chosen.
        if let Some(k) = keys.iter_mut().find(|k| k.id == *id && !k.signin.is_null()) {
            let mut all: Vec<String> = to_text(&k.signin["values"]["scopes"]).split_whitespace().map(String::from).collect();
            for one in wanted.as_array().into_iter().flatten().filter_map(Value::as_str) {
                if all.len() < 12 && !all.iter().any(|a| a == one) {
                    all.push(one.into());
                }
            }
            k.signin["values"]["scopes"] = all.join(" ").into();
        }
    }
}

/// How to get tokens for a scheme of the kind "oauth2", as the values of a sign-in. Null for others.
fn oauth(s: &Value) -> Value {
    if s["type"] != "oauth2" {
        return Value::Null;
    }
    // Newer descriptions have several ways side by side, older ones name the only one.
    let (person, program) = match s["flow"].as_str() {
        Some("accessCode") => (s, &Value::Null),
        Some("application") => (&Value::Null, s),
        Some(_) => return Value::Null,
        None => (&s["flows"]["authorizationCode"], &s["flows"]["clientCredentials"]),
    };
    let values = |flow: &Value| json!({ "authorize": flow["authorizationUrl"], "token": flow["tokenUrl"], "scopes": "" });
    if person["tokenUrl"].is_string() {
        json!({ "api": "oauth2", "values": values(person) })
    } else if program["tokenUrl"].is_string() {
        json!({ "api": "oauth2-program", "values": values(program) })
    } else {
        Value::Null
    }
}

// ---- curl --------------------------------------------------------------------------------------------

/// Divides a command into words, the way shells do.
fn words(line: &str) -> Vec<String> {
    let (mut out, mut word, mut open) = (Vec::new(), String::new(), false);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                open = true;
                word.extend(chars.by_ref().take_while(|c| *c != '\''));
            }
            '$' if chars.peek() == Some(&'\'') => {
                open = true;
                chars.next();
                while let Some(c) = chars.next().filter(|c| *c != '\'') {
                    let c = if c == '\\' {
                        match chars.next() {
                            Some('n') => '\n',
                            Some('t') => '\t',
                            Some('r') => '\r',
                            Some('u') => {
                                let code: String = chars.by_ref().take(4).collect();
                                u32::from_str_radix(&code, 16).ok().and_then(char::from_u32).unwrap_or('?')
                            }
                            Some(c) => c,
                            None => break,
                        }
                    } else {
                        c
                    };
                    word.push(c);
                }
            }
            '"' => {
                open = true;
                while let Some(c) = chars.next().filter(|c| *c != '"') {
                    match (c, chars.peek()) {
                        ('\\', Some('"' | '\\' | '$' | '`')) => word.extend(chars.next()),
                        ('\\', Some('\n')) => _ = chars.next(),
                        _ => word.push(c),
                    }
                }
            }
            '\\' | '^' if matches!(chars.peek(), Some('\n' | '\r')) => {
                // The command goes on in the next line.
                while matches!(chars.peek(), Some('\n' | '\r')) {
                    chars.next();
                }
            }
            '\\' => word.extend(chars.next()),
            c if c.is_whitespace() => {
                if open || !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
                open = false;
            }
            c => word.push(c),
        }
    }
    if open || !word.is_empty() {
        out.push(word);
    }
    out
}

/// What a `curl` command would send.
#[derive(Debug, Default, PartialEq)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub form: Vec<(String, String)>,
    pub user: String,
    pub notes: Vec<String>,
}

pub fn curl(command: &str) -> Result<Request> {
    let all = words(command.trim().trim_start_matches('$').trim());
    if all.first().is_none_or(|w| !matches!(w.rsplit(['/', '\\']).next(), Some("curl" | "curl.exe"))) {
        return Err(Error::bad("Paste a command that begins with curl."));
    }
    let mut r = Request::default();
    let mut data: Vec<String> = Vec::new();
    let (mut get, mut encoded, mut json_) = (false, false, false);
    let mut it = all.into_iter().skip(1);
    while let Some(w) = it.next() {
        // `--data=x` and `-XPOST` hold their value themselves.
        let (flag, mut given) = match w.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_string(), Some(v.to_string())),
            _ if w.starts_with('-') && !w.starts_with("--") && w.len() > 2 => {
                let (f, v) = w.split_at(2);
                if "XHduAebFo".contains(&f[1..]) {
                    (f.to_string(), Some(v.to_string()))
                } else {
                    (w.clone(), None)
                }
            }
            _ => (w.clone(), None),
        };
        let mut value = || given.take().or_else(|| it.next()).unwrap_or_default();
        match flag.as_str() {
            "-X" | "--request" => r.method = value().to_uppercase(),
            "-H" | "--header" => {
                let h = value();
                if let Some((k, v)) = h.split_once(':') {
                    r.headers.push((k.trim().into(), v.trim().into()));
                }
            }
            "-d" | "--data" | "--data-raw" | "--data-ascii" | "--data-binary" => {
                let v = value();
                if v.starts_with('@') && flag != "--data-raw" {
                    r.notes.push(format!("The command reads what to send from the file {}. Put it in here instead.", &v[1..]));
                } else {
                    data.push(v);
                }
            }
            "--data-urlencode" => {
                let v = value();
                encoded = true;
                let (k, v) = v.split_once('=').unwrap_or(("", &v));
                data.push(if k.is_empty() { openbot_core::template::url_escape(v.into()) } else { format!("{k}={}", openbot_core::template::url_escape(v.into())) });
            }
            "--json" => {
                json_ = true;
                data.push(value());
            }
            "-F" | "--form" | "--form-string" => {
                let v = value();
                let (k, v) = v.split_once('=').unwrap_or((&v, ""));
                if v.starts_with('@') {
                    r.notes.push(format!("It sends a file (\"{k}\"), which can't be done from here."));
                } else {
                    r.form.push((k.into(), v.into()));
                }
            }
            "-u" | "--user" => r.user = value(),
            "-A" | "--user-agent" => {
                let v = value();
                r.headers.push(("User-Agent".into(), v));
            }
            "-b" | "--cookie" => {
                let v = value();
                r.headers.push(("Cookie".into(), v));
            }
            "-e" | "--referer" => {
                let v = value();
                r.headers.push(("Referer".into(), v));
            }
            "--url" => r.url = value(),
            "-G" | "--get" => get = true,
            "-I" | "--head" => r.method = "HEAD".into(),
            "-o" | "--output" | "-m" | "--max-time" | "--connect-timeout" | "--retry" | "-w" | "--write-out" | "--cacert" | "--cert" | "--key" | "-x" | "--proxy" => {
                _ = value()
            }
            f if f.starts_with('-') => {}
            url => {
                if r.url.is_empty() {
                    r.url = url.into();
                }
            }
        }
    }
    if r.url.is_empty() {
        return Err(Error::bad("There is no address in this command."));
    }
    if !r.url.contains("://") {
        r.url = format!("https://{}", r.url);
    }
    let joined = data.join(if json_ { "" } else { "&" });
    if get {
        r.url.push_str(&format!("{}{joined}", if r.url.contains('?') { "&" } else { "?" }));
    } else {
        r.body = joined;
    }
    if let Some((base, q)) = r.url.clone().split_once('?') {
        r.query = url::form_urlencoded::parse(q.split('#').next().unwrap_or("").as_bytes()).map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
        r.url = base.into();
    }
    if r.method.is_empty() {
        r.method = if get || (r.body.is_empty() && r.form.is_empty()) { "GET" } else { "POST" }.into();
    }
    let kind = r.headers.iter().find(|h| h.0.eq_ignore_ascii_case("content-type")).map(|h| h.1.to_lowercase()).unwrap_or_default();
    // Without anything else said, curl sends what web forms send.
    let formlike = encoded || kind.contains("urlencoded") || (kind.is_empty() && !json_ && !r.body.trim_start().starts_with(['{', '[']) && r.body.contains('='));
    if formlike && !r.body.is_empty() {
        r.form.extend(url::form_urlencoded::parse(r.body.as_bytes()).map(|(k, v)| (k.into_owned(), v.into_owned())));
        r.body.clear();
    }
    Ok(r)
}

fn looks_secret(name: &str) -> bool {
    let n = name.to_lowercase();
    ["authorization", "api-key", "apikey", "api_key", "x-key", "token", "secret", "password", "access_key", "appid"].iter().any(|w| n.contains(w))
        || n == "key"
        || n == "auth"
}

/// The names and values of keys that were in a command.
type Keys = Vec<(String, String)>;

/// Makes a tool from a command, with remarks for the author. What was in it stays as the usual value,
/// and an agent may choose others. Keys come out separately, to be kept in Settings.
pub fn from_curl(command: &str) -> Result<(Tool, Keys, Vec<String>)> {
    let r = curl(command)?;
    let host = reqwest::Url::parse(&r.url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
    let name = slug(host.trim_start_matches("www.").trim_start_matches("api.").split('.').next().unwrap_or("service"));
    let mut secrets = Keys::new();
    let mut keep = |value: &str| -> String {
        let key = if secrets.is_empty() { name.clone() } else { format!("{name}_{}", secrets.len() + 1) };
        secrets.push((key.clone(), value.into()));
        format!("{{{{secret.{key}}}}}")
    };
    let mut properties = Map::new();
    let last = r.url.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string();
    let mut tool = Tool {
        name: clip(
            &format!(
                "{} {}",
                match r.method.as_str() {
                    "GET" => "Get",
                    "DELETE" => "Remove",
                    "PUT" | "PATCH" => "Change",
                    _ => "Send",
                },
                if last.is_empty() || last == host { name.clone() } else { last.replace(['-', '_'], " ") }
            ),
            60,
        ),
        method: r.method.clone(),
        url: r.url.replace("{{", "{ {"),
        ..Default::default()
    };
    let input = |name: &str, v: &Value, properties: &mut Map<String, Value>| -> String {
        let plain: String = name.chars().map(|c| if c.is_alphanumeric() || c == '_' { c } else { '_' }).collect();
        let plain = if plain.starts_with(|c: char| c.is_ascii_digit()) || plain.is_empty() { format!("_{plain}") } else { plain };
        let kind = match v {
            Value::Number(_) => "number",
            Value::Bool(_) => "boolean",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
            _ => "string",
        };
        let usual = v.to_string();
        properties.insert(plain.clone(), json!({ "type": kind, "description": format!("Usually {}", clip(&to_text(v), 80)) }));
        // Lists and objects as usual values would make a long expression, so those are read from text.
        if matches!(v, Value::Array(_) | Value::Object(_)) {
            format!("=default(input.{plain}, read_json({}))", json!(usual))
        } else {
            format!("=if(kind(input.{plain}) == \"nothing\", {usual}, input.{plain})")
        }
    };
    for (k, v) in &r.query {
        let value = if looks_secret(k) { keep(v) } else { input(k, &v.clone().into(), &mut properties) };
        tool.query.push(Header { name: k.clone(), value });
    }
    for (k, v) in &r.headers {
        if ["accept-encoding", "content-length", "host", "connection"].contains(&k.to_lowercase().as_str()) {
            continue;
        }
        let value = if looks_secret(k) {
            match v.split_once(' ').filter(|(s, _)| ["bearer", "basic", "token", "apikey"].contains(&s.to_lowercase().as_str())) {
                Some((scheme, key)) => format!("{scheme} {}", keep(key)),
                None => keep(v),
            }
        } else {
            v.clone()
        };
        tool.headers.push(Header { name: k.clone(), value });
    }
    if !r.user.is_empty() {
        let key = keep(&r.user);
        tool.headers.push(Header { name: "Authorization".into(), value: format!("Basic {}", key.replace("{{", "{{base64(").replace("}}", ")}}")) });
    }
    if !r.form.is_empty() {
        tool.encode = "form".into();
        tool.body =
            Value::Object(r.form.iter().map(|(k, v)| (k.clone(), if looks_secret(k) { keep(v) } else { input(k, &v.clone().into(), &mut properties) }.into())).collect());
    } else if !r.body.is_empty() {
        tool.body = match serde_json::from_str::<Value>(&r.body) {
            Ok(Value::Object(m)) => Value::Object(
                m.iter().map(|(k, v)| (k.clone(), if looks_secret(k) && v.is_string() { keep(&to_text(v)) } else { input(k, v, &mut properties) }.into())).collect(),
            ),
            Ok(v) => format!("={}", input("body", &v, &mut properties).trim_start_matches('=')).into(),
            Err(_) => r.body.replace("{{", "{ {").into(),
        };
    }
    tool.schema = json!({ "type": "object", "properties": properties });
    Ok((tool, secrets, r.notes))
}

// ---- Keeping up with changes ---------------------------------------------------------------------------

/// The parts that come from a description, for comparing later.
fn snapshot(t: &Tool) -> Value {
    let all = json!(t);
    Value::Object(FROM_MAKER.iter().map(|k| (k.to_string(), all[*k].clone())).collect())
}

/// What a description or a server offers today.
async fn today(app: &App, url: &str) -> Result<Vec<(String, Tool)>> {
    if let Some(id) = url.strip_prefix("mcp:") {
        let conn = app.settings().connection(id).cloned().ok_or_else(|| Error::bad("The MCP server is gone from Connections."))?;
        return Ok(mcp::list(app, &conn).await?.iter().map(|o| (o.name.clone(), from_offer(id, o))).collect());
    }
    let text = files::fetch(app, url).await?;
    Ok(openapi(&crate::knowledge::decode(&text.bytes)?, url)?.found.into_iter().map(|f| (f.id, f.tool)).collect())
}

fn from_offer(server: &str, o: &mcp::Offer) -> Tool {
    let d = mcp::describe(o);
    let mut t = Tool {
        name: clip(&to_text(&d["title"]), 60),
        about: clip(&to_text(&d["about"]), 2000),
        kind: "mcp".into(),
        schema: d["schema"].clone(),
        server: server.into(),
        tool: o.name.clone(),
        timeout: 60,
        ..Default::default()
    };
    t.origin = Origin { url: format!("mcp:{server}"), id: o.name.clone(), name: String::new(), was: snapshot(&t) };
    t
}

/// The tool in today's description: the same operation, or else the one with its name, or the one at the
/// same address in another version, as `/v2/shows` is for `/v1/shows`.
fn counterpart<'a>(mine: &Tool, all: &'a [(String, Tool)]) -> Option<&'a Tool> {
    fn bare(id: &str) -> String {
        let version = |p: &str| p.strip_prefix(['v', 'V']).is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit() || c == '.'));
        // Placeholders may have other names by now.
        id.split('/').filter(|p| !version(p)).map(|p| if p.starts_with('{') { "{}" } else { p }).collect::<Vec<_>>().join("/")
    }
    let origin = &mine.origin;
    // Only when there is no doubt which one it is.
    let only = |fits: &dyn Fn(&str, &Tool) -> bool| {
        let mut found = all.iter().filter(|(id, t)| fits(id, t));
        found.next().filter(|_| found.next().is_none()).map(|(_, t)| t)
    };
    only(&|id, _| id == origin.id)
        .or_else(|| only(&|_, t| !origin.name.is_empty() && t.origin.name == origin.name))
        .or_else(|| only(&|id, _| mine.kind == "http" && bare(id) == bare(&origin.id)))
}

/// Compares three versions: what the description said when the tool was made, what it says now, and what the
/// author has made of it. Gives the changes in words, and the tool with everything that can be taken over.
pub fn compare(mine: &Tool, now: &Tool) -> (Vec<Value>, Tool) {
    let was = &mine.origin.was;
    let (own, new) = (json!(mine), snapshot(now));
    let mut merged = own.clone();
    let mut out = Vec::new();
    for key in FROM_MAKER {
        let (w, n, m) = (&was[key], &new[key], &own[key]);
        if w == n || (key == "about" && now.kind != "mcp" && w == n) {
            continue;
        }
        // Untouched parts simply follow.
        let clash = m != w && m != n;
        let mut texts = Vec::new();
        if key == "schema" {
            let (merged_schema, said) = inputs(w, n, m);
            texts = said;
            merged[key] = merged_schema;
        } else if !clash {
            merged[key] = n.clone();
        }
        if texts.is_empty() {
            let name = match key {
                "about" => "The description",
                "method" => "The method",
                "url" => {
                    texts.push(format!("The address is now {}.", to_text(n)));
                    "The address"
                }
                "query" => "What is added to the address",
                "headers" => "The headers",
                "body" => "What is sent",
                "encode" => "How it is sent",
                _ => "What it needs to be told",
            };
            if texts.is_empty() {
                texts.push(format!("{name} has changed."));
            }
        }
        for text in texts {
            out.push(json!({ "field": key, "text": text, "was": w, "now": n, "mine": m, "clash": clash && key != "schema" }));
        }
    }
    let mut merged: Tool = serde_json::from_value(merged).unwrap_or_else(|_| mine.clone());
    merged.origin = Origin { url: mine.origin.url.clone(), was: new, ..now.origin.clone() };
    (out, merged)
}

/// Inputs, one by one: new ones are added, gone ones removed, changed ones follow unless the author changed
/// them as well.
fn inputs(was: &Value, now: &Value, mine: &Value) -> (Value, Vec<String>) {
    let empty = Map::new();
    let of = |v: &'_ Value| v["properties"].as_object().cloned().unwrap_or_else(|| empty.clone());
    let needs = |v: &Value| -> Vec<String> { v["required"].as_array().into_iter().flatten().map(to_text).collect() };
    let (w, n, mut m) = (of(was), of(now), of(mine));
    let (wn, nn, mut mn) = (needs(was), needs(now), needs(mine));
    let mut said = Vec::new();
    for (k, rule) in &n {
        match w.get(k) {
            None => {
                said.push(format!("New: \"{k}\"{}.", if nn.contains(k) { ", which it needs" } else { "" }));
                m.entry(k.clone()).or_insert_with(|| rule.clone());
            }
            Some(old) if old != rule => {
                said.push(format!("\"{k}\" has changed."));
                if m.get(k) == Some(old) {
                    m.insert(k.clone(), rule.clone());
                }
            }
            _ => {}
        }
        match (wn.contains(k), nn.contains(k)) {
            (false, true) => {
                if w.contains_key(k) {
                    said.push(format!("\"{k}\" is needed now."));
                }
                if !mn.contains(k) && m.contains_key(k) {
                    mn.push(k.clone());
                }
            }
            (true, false) => {
                said.push(format!("\"{k}\" isn't needed any more."));
                mn.retain(|x| x != k);
            }
            _ => {}
        }
    }
    for k in w.keys().filter(|k| !n.contains_key(*k)) {
        said.push(format!("Gone: \"{k}\"."));
        m.shift_remove(k);
        mn.retain(|x| x != k);
    }
    let mut out = mine.clone();
    if !out.is_object() {
        out = json!({ "type": "object" });
    }
    out["properties"] = m.into();
    if mn.is_empty() {
        out.as_object_mut().map(|o| o.shift_remove("required"));
    } else {
        out["required"] = mn.into();
    }
    (out, said)
}

// ---- Handlers ------------------------------------------------------------------------------------------

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Source {
    /// An OpenAPI description, or the address of one.
    text: String,
    url: String,
    curl: String,
    /// The connection to an MCP server.
    server: String,
}

/// Reads what a service offers, for the author to choose from. Nothing is saved.
pub async fn read(State(app): State<App>, Editor(_): Editor, Json(b): Json<Source>) -> Result<Json<Value>> {
    let hosts = app.settings().api_hosts.clone();
    let known = signin::names(&app);
    let shut = |all: &mut dyn Iterator<Item = &Tool>| -> Vec<String> {
        let mut out: Vec<String> = all.filter(|t| t.kind == "http").filter_map(|t| host_of(&t.url)).filter(|h| !host_allowed(&hosts, h)).collect();
        out.sort();
        out.dedup();
        out
    };
    if !b.curl.trim().is_empty() {
        let (tool, secrets, notes) = from_curl(&b.curl)?;
        return Ok(Json(json!({
            "title": tool.name, "shut": shut(&mut [&tool].into_iter()), "tools": [{ "id": "", "group": "", "notes": notes, "tool": tool }],
            // The author sees the key they pasted, to store it in Settings.
            "secrets": secrets.iter().map(|(k, v)| json!({ "name": k, "value": v, "about": "From the command", "have": known.contains(k) })).collect::<Vec<_>>(),
        })));
    }
    if !b.server.is_empty() {
        let conn = app.settings().connection(&b.server).cloned().ok_or_else(|| Error::missing("That MCP server"))?;
        let all = mcp::list(&app, &conn).await?;
        let tools: Vec<Value> =
            all.iter().map(|o| json!({ "id": o.name, "group": "", "notes": [], "destroys": mcp::describe(o)["destroys"], "tool": from_offer(&b.server, o) })).collect();
        return Ok(Json(json!({ "title": conn.name, "shut": [], "tools": tools, "secrets": [] })));
    }
    let (text, from) = if b.text.trim().is_empty() {
        let url = b.url.trim();
        let blob = files::fetch(&app, url).await?;
        (crate::knowledge::decode(&blob.bytes)?, url.to_string())
    } else {
        (b.text, b.url.trim().to_string())
    };
    let d = openapi(&text, &from)?;
    let shut = shut(&mut d.found.iter().map(|f| &f.tool));
    let tools: Vec<Value> = d.found.into_iter().take(2000).map(|f| json!({ "id": f.id, "group": f.group, "notes": f.notes, "tool": f.tool })).collect();
    Ok(Json(
        json!({ "title": d.title, "shut": shut, "tools": tools, "secrets": d.secrets.iter().map(|k| json!({ "name": k.name, "about": k.about, "signin": k.signin, "have": known.contains(&k.name) })).collect::<Vec<_>>() }),
    ))
}

/// Compares a bot's tools with what their makers say about them today.
pub async fn check(State(app): State<App>, Editor(_): Editor, Path(bot): Path<String>, body: Option<Json<Value>>) -> Result<Json<Value>> {
    let loaded = runtime::load_draft(&app, &bot)?;
    let only = body.and_then(|b| b.0["tool"].as_str().map(String::from));
    let mut out = Map::new();
    let wanted = loaded.bot.tools.iter().filter(|(id, t)| !t.origin.url.is_empty() && only.as_ref().is_none_or(|o| o == *id));
    // The same description isn't fetched for each of its tools.
    let mut read = std::collections::HashMap::new();
    for (id, t) in wanted {
        let from = t.origin.url.as_str();
        if !read.contains_key(from) {
            read.insert(from, today(&app, from).await.map_err(|e| e.text));
        }
        let said = match &read[from] {
            Err(e) => json!({ "problem": e }),
            Ok(all) => match counterpart(t, all) {
                None => json!({ "gone": true }),
                Some(now) => {
                    let (changes, tool) = compare(t, now);
                    json!({ "changes": changes, "tool": tool })
                }
            },
        };
        out.insert(id.clone(), said);
    }
    Ok(Json(out.into()))
}

/// Ready-made tools for services that many use. Once they are in a bot, they are the author's to change.
pub async fn services(State(app): State<App>, Editor(_): Editor) -> Json<Value> {
    let (s, known) = (app.settings(), signin::names(&app));
    let mut all: Value = serde_json::from_str(include_str!("../services.json")).unwrap_or_default();
    for one in all.as_array_mut().into_iter().flatten() {
        let shut: Vec<Value> = one["hosts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|h| !h.as_str().is_some_and(|h| s.api_hosts.iter().any(|a| a == h) || host_allowed(&s.api_hosts, h)))
            .cloned()
            .collect();
        one["shut"] = shut.into();
        for key in one["secrets"].as_array_mut().into_iter().flatten() {
            key["have"] = key["name"].as_str().is_some_and(|n| known.iter().any(|k| k == n)).into();
        }
    }
    Json(all)
}

#[derive(Deserialize)]
pub struct TryOut {
    tool: Tool,
    #[serde(default)]
    input: Value,
    /// Other variables the tool reads.
    #[serde(default)]
    vars: Map<String, Value>,
}

/// Uses a tool once, and shows what went out, what came back, and what a model would see of it.
pub async fn try_out(State(app): State<App>, Editor(_): Editor, Path(bot): Path<String>, Json(b): Json<TryOut>) -> Result<Json<Value>> {
    let loaded = runtime::load_draft(&app, &bot)?;
    let gear = Gear::of(&app, &loaded).await;
    let engine = gear.engine(&loaded.bot);
    let mut state: Session = engine.session("try", "", 1);
    state.vars.extend(b.vars);
    // Emails aren't an email's problem here, but its reader's.
    let input = openbot_core::schema::settle(&if b.tool.kind == "email" { Value::Null } else { b.tool.schema.clone() }, &b.input).map_err(Error::bad)?;
    let effect = engine.request(&state, &b.tool, &input).map_err(Error::bad)?;
    let asked = match &effect {
        Effect::Http { method, url, headers, body, .. } => {
            let heads: String = headers.iter().map(|h| format!("{}: {}\n", h.name, h.value)).collect();
            format!("{method} {url}\n{heads}{}", if body.is_empty() { String::new() } else { format!("\n{body}") })
        }
        Effect::Mcp { tool, input, .. } => format!("{tool}\n{}", serde_json::to_string_pretty(input)?),
        Effect::Email { to, subject, text, .. } => format!("To: {to}\nSubject: {subject}\n\n{text}"),
        _ => serde_json::to_string_pretty(&input)?,
    };
    let live = Live::quiet(crate::auth::random_id(), &bot, true, loaded.clone());
    let began = Instant::now();
    let outcome = effects::carry_out(&app, &live, &loaded, &state, effect).await;
    let ms = began.elapsed().as_millis() as u64;
    let (status, got) = match &outcome {
        Outcome::Http { status, body } => (Some(*status), body.clone()),
        Outcome::Value(v) if b.tool.kind == "code" => (None, v["result"].clone()),
        Outcome::Value(v) => (None, v.clone()),
        Outcome::Failed(e) => (None, json!({ "failed": e })),
        _ => (None, Value::Null),
    };
    let (seen, ok) = engine.read_tool(&state, &b.tool, &input, outcome);
    Ok(Json(json!({ "asked": engine.masked(&asked), "status": status, "got": got, "seen": seen, "ok": ok, "ms": ms })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use openbot_core::template::url_escape;

    const SHOP: &str = r##"
openapi: 3.1.0
info: { title: Ticket Office }
servers: [{ url: "https://{region}.tickets.example/v2/", variables: { region: { default: in } } }]
security: [{ key: [] }]
paths:
  /shows/{show-id}/tickets:
    parameters:
      - { name: show-id, in: path, required: true, schema: { type: string }, description: Which show }
    get:
      summary: Lists tickets
      tags: [Tickets]
      parameters:
        - { name: day, in: query, required: true, schema: { type: string, format: date } }
        - { name: halls, in: query, explode: false, schema: { type: array, items: { type: string } } }
        - { $ref: "#/components/parameters/Lang" }
    post:
      operationId: buyTicket
      description: <p>Buys tickets.</p>
      requestBody:
        required: true
        content:
          application/json:
            schema: { $ref: "#/components/schemas/Order" }
  /upload:
    post: { deprecated: true, requestBody: { content: { text/plain: { schema: { type: string } } } }, security: [{ login: [] }] }
components:
  parameters:
    Lang: { name: X-Lang, in: header, schema: { enum: [en, kn] } }
  securitySchemes:
    key: { type: apiKey, in: query, name: api_key }
    login: { type: http, scheme: basic }
  schemas:
    Order:
      allOf:
        - { type: object, properties: { people: { type: integer, minimum: 1 } }, required: [people] }
        - { type: object, properties: { id: { type: string, readOnly: true }, name: { type: string, example: Asha }, again: { $ref: "#/components/schemas/Order" } } }
"##;

    #[test]
    fn openapi_descriptions() {
        let d = openapi(SHOP, "https://x.example/spec.yaml").unwrap();
        assert_eq!((d.title.as_str(), d.found.len()), ("Ticket Office", 3));
        let keys: Vec<_> = d.secrets.iter().map(|k| (k.name.as_str(), k.about.as_str(), k.signin.is_null())).collect();
        assert_eq!(keys, [("ticket_office", "An API key", true), ("ticket_office_login", "A user name and password, written as name:password", true)]);
        let list = &d.found[0];
        assert_eq!((list.id.as_str(), list.group.as_str(), list.tool.name.as_str()), ("GET /shows/{show-id}/tickets", "Tickets", "Lists tickets"));
        assert_eq!(list.tool.url, "https://in.tickets.example/v2/shows/{{input.show_id}}/tickets");
        let q: Vec<String> = list.tool.query.iter().map(|h| format!("{} {}", h.name, h.value)).collect();
        assert_eq!(q, ["day =input.day", "halls =join(input.halls, \",\")", "api_key {{secret.ticket_office}}"]);
        assert_eq!((list.tool.headers[0].name.as_str(), list.tool.headers[0].value.as_str()), ("X-Lang", "{{input.X_Lang}}"));
        assert_eq!((&list.tool.schema["required"], &list.tool.schema["properties"]["show_id"]["description"]), (&json!(["show_id", "day"]), &json!("Which show")));
        let buy = &d.found[1].tool;
        assert_eq!((buy.name.as_str(), buy.about.as_str(), buy.method.as_str()), ("Buy ticket", "Buys tickets.", "POST"));
        assert_eq!(buy.body, json!({ "people": "=input.people", "name": "=input.name", "again": "=input.again" }), "what only the service fills in isn't asked for");
        assert_eq!(buy.schema["required"], json!(["show_id", "people"]));
        let up = &d.found[2];
        assert_eq!((up.tool.body.as_str(), up.notes.len()), (Some("{{input.body}}"), 1));
        assert!(up.tool.headers.iter().any(|h| h.value == "Basic {{base64(secret.ticket_office_login)}}"));
        for f in &d.found {
            let again: Tool = serde_json::from_value(json!(f.tool)).unwrap();
            assert_eq!(again, f.tool);
        }
    }

    #[test]
    fn older_descriptions() {
        let old = r#"{"swagger":"2.0","info":{"title":"Pets"},"host":"pets.example","basePath":"/v1/","schemes":["http","https"],"paths":{"/pets":{"post":{"summary":"Adds a pet","parameters":[{"in":"body","name":"pet","required":true,"schema":{"type":"object","properties":{"name":{"type":"string"}},"required":["name"]}}]},"get":{"parameters":[{"in":"query","name":"limit","type":"integer","description":"How many"}]}},"/login":{"post":{"parameters":[{"in":"formData","name":"user","type":"string"},{"in":"formData","name":"photo","type":"file"}]}}}}"#;
        let d = openapi(old, "").unwrap();
        assert_eq!(
            (d.found[0].tool.url.as_str(), &d.found[0].tool.body, &d.found[0].tool.schema["required"]),
            ("https://pets.example/v1/pets", &json!({ "name": "=input.name" }), &json!(["name"]))
        );
        assert_eq!(
            (d.found[1].tool.name.as_str(), &d.found[1].tool.schema["properties"]["limit"]),
            ("GET /pets", &json!({ "type": "integer", "description": "How many" }))
        );
        assert_eq!((d.found[2].tool.encode.as_str(), d.found[2].notes.len()), ("form", 1));
        assert!(openapi("{}", "").is_err() && openapi("hello", "").is_err());
        let bare = openapi("{\"openapi\":\"3.0.0\",\"paths\":{\"/a\":{\"get\":{}}}}", "").unwrap();
        assert_eq!(bare.found[0].tool.url, "https://[server]/a");
        let near = openapi("{\"openapi\":\"3.0.0\",\"servers\":[{\"url\":\"/api\"}],\"paths\":{\"/a\":{\"get\":{}}}}", "http://127.0.0.1:99/docs/spec.json").unwrap();
        assert_eq!(near.found[0].tool.url, "http://127.0.0.1:99/api/a");
        let beside = openapi("{\"openapi\":\"3.0.0\",\"paths\":{\"/a\":{\"get\":{}}}}", "http://127.0.0.1:99/docs/spec.json").unwrap();
        assert_eq!((beside.found[0].tool.url.as_str(), beside.found[0].notes.len()), ("http://127.0.0.1:99/a", 0));
        let open = openapi("{\"openapi\":\"3.0.0\",\"servers\":[{\"url\":\"https://{team}.example/api\"}],\"paths\":{\"/a/{id}\":{\"get\":{}}}}", "").unwrap();
        assert_eq!((open.found[0].tool.url.as_str(), open.found[0].notes.len()), ("https://[team].example/api/a/{{input.id}}", 1));
    }

    #[test]
    fn ready_made_tools() {
        let all: Vec<Value> = serde_json::from_str(include_str!("../services.json")).unwrap();
        let mut bot = openbot_core::engine::blank("b", "B", "en");
        for s in &all {
            for t in s["tools"].as_array().unwrap() {
                let tool: Tool = serde_json::from_value(t["tool"].clone()).unwrap();
                assert!(!tool.about.is_empty() && !tool.name.is_empty());
                let same: Value = json!(tool);
                for (k, v) in t["tool"].as_object().unwrap() {
                    assert_eq!(&same[k], v, "{}: {k} isn't a field of tools", s["id"]);
                }
                // The hosts it names are the ones it calls.
                if let Some(host) = host_of(&tool.url) {
                    let hosts: Vec<String> = s["hosts"].as_array().unwrap().iter().map(to_text).collect();
                    assert!(host_allowed(&hosts, &host), "{}: {host}", s["id"]);
                }
                bot.tools.insert(format!("{}_{}", s["id"].as_str().unwrap(), t["id"].as_str().unwrap()), tool);
            }
        }
        let wrong: Vec<String> = openbot_core::lint::check(&bot).into_iter().filter(|i| i.about.is_some()).map(|i| format!("{:?} {}", i.about, i.text)).collect();
        assert!(wrong.is_empty(), "{wrong:#?}");
        // Keys have one meaning each.
        let mut names: Vec<String> = all.iter().flat_map(|s| s["secrets"].as_array().unwrap().iter().map(|k| to_text(&k["name"]))).collect();
        let used = json!(bot.tools).to_string();
        for n in &names {
            assert!(used.contains(&format!("secret.{n}")), "{n} isn't used");
        }
        let n = names.len();
        names.sort();
        names.dedup();
        assert_eq!(n, names.len());

        // What they send and read, with answers as the services give them.
        let packs = openbot_core::Packs::default();
        let mut engine = openbot_core::Engine::new(&bot, &packs, crate::api::clock());
        let secrets = json!({ "razorpay": "id:key", "notion": "n" });
        engine.secrets = Some(&secrets);
        let s = engine.session("s", "en", 1);
        let run = |id: &str, input: Value, body: Value| {
            let t = &bot.tools[id];
            let input = openbot_core::schema::settle(&t.schema, &input).unwrap();
            let Effect::Http { url, body: sent, .. } = engine.request(&s, t, &input).unwrap() else { panic!() };
            let (seen, ok) = engine.read_tool(&s, t, &input, Outcome::Http { status: 200, body });
            (url, sent, seen, ok)
        };
        let (url, _, seen, _) = run(
            "wikipedia_search",
            json!({ "query": "Hampi", "lang": "kn" }),
            json!({ "query": { "search": [{ "title": "ಹಂಪೆ", "snippet": "<span>ಹಂಪೆ</span> ಒಂದು" }] } }),
        );
        assert!(url.starts_with("https://kn.wikipedia.org/w/api.php?action=query&list=search&srsearch=Hampi"), "{url}");
        assert!(seen.contains("ಹಂಪೆ ಒಂದು") && !seen.contains("span"), "{seen}");
        let (url, _, seen, ok) = run("wikipedia_read", json!({ "title": "Nothing" }), json!({ "query": { "pages": [{ "title": "Nothing", "missing": true }] } }));
        assert!(url.starts_with("https://en.") && url.contains("exintro=1") && !ok && seen.contains("no article"), "{url} {seen}");
        assert!(!run("wikipedia_read", json!({ "title": "X", "whole": true }), json!({})).0.contains("exintro"));
        let (_, sent, seen, _) = run(
            "razorpay_link",
            json!({ "amount": 150.5, "description": "Tickets", "name": "Asha" }),
            json!({ "short_url": "https://rzp.io/i/x", "status": "created", "id": "p" }),
        );
        assert_eq!(
            serde_json::from_str::<Value>(&sent).unwrap(),
            json!({ "amount": 15050, "currency": "INR", "description": "Tickets", "customer": { "name": "Asha" } })
        );
        assert!(seen.contains("https://rzp.io/i/x"));
        let (_, sent, ..) = run("notion_add", json!({ "parent": "p", "title": "T", "text": "one\ntwo" }), json!({}));
        assert_eq!(serde_json::from_str::<Value>(&sent).unwrap()["children"][1]["paragraph"]["rich_text"][0]["text"]["content"], "two");
        let (_, _, seen, ok) = run("slack_send", json!({ "channel": "#a", "text": "x" }), json!({ "ok": false, "error": "not_in_channel" }));
        assert!(!ok && seen.contains("not_in_channel"), "{seen}");
        let paper = json!({ "message": { "items": [{ "title": ["On bees"], "author": [{ "family": "Rao" }, { "family": "Das" }], "published": { "date-parts": [[2021, 5]] }, "DOI": "10.1/x", "container-title": ["J"] }, { "DOI": "10.1/y" }] } });
        let seen = run("crossref_search", json!({ "query": "bees" }), paper).2;
        assert!(seen.contains("Rao, Das") && seen.contains("2021") && seen.contains("https://doi.org/10.1/y"), "{seen}");
        assert_eq!(run("weather_forecast", json!({ "latitude": 12.97, "longitude": 77.59 }), json!({})).0.split("forecast_days=").nth(1), Some("3"));

        let (url, _, seen, _) = run(
            "google_sheet-read",
            json!({ "sheet": "1Ab_c", "range": "Visits!A1:B3" }),
            json!({ "range": "Visits!A1:B3", "values": [["Name", "Seats"], ["Asha", 4]] }),
        );
        assert!(url.starts_with("https://sheets.googleapis.com/v4/spreadsheets/1Ab_c/values/Visits%21A1%3AB3?"), "{url}");
        assert_eq!(serde_json::from_str::<Value>(&seen).unwrap(), json!([{ "Name": "Asha", "Seats": 4 }]));
        assert_eq!(run("microsoft_excel-read", json!({ "file": "f!1", "sheet": "Sheet1" }), json!({ "text": [["Name"], ["Ravi"]] })).2, "[{\"Name\":\"Ravi\"}]");
        let (url, sent, seen, _) =
            run("google_sheet-add", json!({ "sheet": "1Ab_c", "range": "Visits", "row": ["Ravi", 2, true] }), json!({ "updates": { "updatedRange": "Visits!A4:C4" } }));
        assert_eq!((url.contains("/values/Visits:append?"), serde_json::from_str::<Value>(&sent).unwrap()), (true, json!({ "values": [["Ravi", 2, true]] })), "{url}");
        assert!(seen.contains("Visits!A4:C4"));
        let days = json!({ "from": "2027-01-26", "to": "2027-01-27" });
        let (url, _, seen, _) = run(
            "google_events",
            days.clone(),
            json!({ "items": [{ "id": "e", "summary": "Parade", "start": { "date": "2027-01-26" }, "end": { "dateTime": "2027-01-26T10:00:00Z" } }] }),
        );
        let at = |date: &str| url_escape(to_text(&engine_eval(&format!("utc(\"{date}\")"))));
        assert!(
            url.contains("/calendars/primary/events?")
                && url.contains(&format!("timeMin={}", at("2027-01-26")))
                && url.contains(&format!("timeMax={}", at("2027-01-28")))
                && !url.contains("&q="),
            "{url}"
        );
        assert!(seen.contains("Parade") && seen.contains("\"start\":\"2027-01-26\"") && seen.contains("\"end\":\"2027-01-26 "), "{seen}");
        let (_, sent, ..) = run("google_mail-send", json!({ "to": "a@x.org\nBcc: b@x.org", "subject": "ಪ್ರವಾಸ", "text": "Dear Asha,\n40 seats?" }), json!({ "id": "m" }));
        let raw = to_text(&serde_json::from_str::<Value>(&sent).unwrap()["raw"]);
        let mail = String::from_utf8(base64::Engine::decode(&base64::prelude::BASE64_URL_SAFE, raw).unwrap()).unwrap();
        let read = mail_parser::MessageParser::default().parse(mail.as_bytes()).unwrap();
        assert_eq!(
            (read.subject(), read.body_text(0).as_deref(), read.bcc().is_none()),
            (Some("ಪ್ರವಾಸ"), Some("Dear Asha,\n40 seats?"), true),
            "nobody adds readers: {mail}"
        );
        let heads = json!([{ "name": "From", "value": "Asha <a@x.org>" }, { "name": "SUBJECT", "value": "Visit" }]);
        assert!(run("google_mail-read", json!({ "id": "m" }), json!({ "payload": { "headers": heads }, "snippet": "We are 40" })).2.contains("\"subject\":\"Visit\""));
        assert!(run("google_files", json!({ "query": "Asha's plan" }), json!({ "files": [] }))
            .0
            .contains(&url_escape("fullText contains 'Asha\\'s plan' and trashed = false".into())));
        assert!(run("microsoft_files", json!({ "query": "Asha's plan" }), json!({ "value": [] }))
            .0
            .starts_with("https://graph.microsoft.com/v1.0/me/drive/root/search(q='Asha%27%27s%20plan')?%24select=id"));
        let (_, _, seen, _) = run(
            "microsoft_events",
            days,
            json!({ "value": [{ "id": "e", "subject": "Parade", "start": { "dateTime": "2027-01-26T04:30:00.0000000", "timeZone": "UTC" }, "end": { "dateTime": "2027-01-26T06:00:00.0000000" } }] }),
        );
        assert!(seen.contains(&format!("\"start\":{}", engine_eval("from_unix(unix(\"2027-01-26T04:30:00Z\"))"))), "{seen}");
        let (_, sent, ..) = run("microsoft_event-add", json!({ "title": "Tour", "day": "2027-01-26", "from": "10:00", "to": "11:00" }), json!({}));
        assert_eq!(
            serde_json::from_str::<Value>(&sent).unwrap()["start"],
            json!({ "dateTime": to_text(&engine_eval("utc(\"2027-01-26 10:00\")")).trim_end_matches('Z'), "timeZone": "UTC" })
        );
        let (_, sent, seen, ok) = run("microsoft_mail-send", json!({ "to": " a@x.org ", "subject": "S", "text": "T" }), Value::Null);
        assert_eq!((serde_json::from_str::<Value>(&sent).unwrap()["message"]["toRecipients"][0]["emailAddress"]["address"].as_str(), ok), (Some("a@x.org"), true));
        assert!(seen.contains("was sent"), "{seen}");
    }

    fn engine_eval(expr: &str) -> Value {
        openbot_core::expr::eval_str(expr, &openbot_core::expr::Scope { vars: &Map::new(), extra: vec![], clock: crate::api::clock() }).unwrap()
    }

    #[test]
    fn sign_ins_in_descriptions() {
        let doc = r#"{"openapi":"3.1.0","info":{"title":"Sheets"},"servers":[{"url":"https://s.example"}],"paths":{
            "/a":{"get":{"security":[{"Old":["read"],"New":["read"]}]}},"/b":{"post":{"security":[{"New":["read","write"]},{"New":["admin"]}]}},"/c":{"get":{"security":[{"Program":[]}]}}},
            "components":{"securitySchemes":{"Old":{"type":"oauth2","flows":{"implicit":{"authorizationUrl":"https://s.example/o"}}},
            "New":{"type":"oauth2","flows":{"authorizationCode":{"authorizationUrl":"https://s.example/authorize","tokenUrl":"https://s.example/token","scopes":{}}}},
            "Program":{"type":"oauth2","flows":{"clientCredentials":{"tokenUrl":"https://s.example/token"}}}}}}"#;
        let d = openapi(doc, "").unwrap();
        let heads: Vec<usize> = d.found.iter().map(|f| f.tool.headers.iter().filter(|h| h.name == "Authorization").count()).collect();
        assert_eq!(heads, [1, 1, 1]);
        assert_eq!((d.secrets.len(), d.secrets[0].name.as_str()), (2, "sheets"));
        assert_eq!(
            d.secrets[0].signin,
            json!({ "api": "oauth2", "values": { "authorize": "https://s.example/authorize", "token": "https://s.example/token", "scopes": "read write" } })
        );
        assert_eq!(d.secrets[1].signin["api"], "oauth2-program");
        let old = r#"{"swagger":"2.0","info":{"title":"Pets"},"host":"p.example","security":[{"in":["w"]}],"securityDefinitions":{"in":{"type":"oauth2","flow":"accessCode","authorizationUrl":"https://p.example/a","tokenUrl":"https://p.example/t"}},"paths":{"/a":{"get":{}}}}"#;
        assert_eq!(openapi(old, "").unwrap().secrets[0].signin["values"], json!({ "authorize": "https://p.example/a", "token": "https://p.example/t", "scopes": "w" }));
    }

    #[test]
    fn curl_commands() {
        let r = curl("curl -X POST 'https://api.example.org/v1/send?a=1&b=two%20words' \\\n  -H 'Authorization: Bearer abc' -H \"X-A: \\\"q\\\"\" \\\n  --data '{\"to\": \"it'\\''s me\", \"n\": 2}'").unwrap();
        assert_eq!((r.method.as_str(), r.url.as_str()), ("POST", "https://api.example.org/v1/send"));
        assert_eq!((r.query[1].1.as_str(), r.headers[1].1.as_str(), r.body.as_str()), ("two words", "\"q\"", "{\"to\": \"it's me\", \"n\": 2}"));
        let r = curl("curl https://x.example -d a=1 -d 'b=x y' -u me:pw --compressed").unwrap();
        assert_eq!((r.method.as_str(), r.form.len(), r.user.as_str()), ("POST", 2, "me:pw"));
        let r = curl("curl -G x.example/find --data-urlencode 'q=a&b' -sS").unwrap();
        assert_eq!((r.method.as_str(), r.url.as_str(), r.query), ("GET", "https://x.example/find", vec![("q".to_string(), "a&b".to_string())]));
        let r = curl("curl --json $'{\"a\": \"\\u00e9\\n\"}' https://x.example -XPUT").unwrap();
        assert_eq!((r.method.as_str(), r.body.as_str()), ("PUT", "{\"a\": \"é\n\"}"));
        assert!(curl("wget x").is_err() && curl("curl -s").is_err() && curl("").is_err());
    }

    #[test]
    fn tools_from_commands() {
        let (t, secrets, _) = from_curl("curl 'https://api.weather.example/v1/now?city=Hampi&appid=k1' -H 'Authorization: Bearer t0k' -d '{\"days\": 3, \"tags\": [\"a\"], \"note\": \"say \\\"hi\\\"\"}'").unwrap();
        assert_eq!(secrets, [("weather".to_string(), "k1".to_string()), ("weather_2".to_string(), "t0k".to_string())]);
        assert_eq!((t.query[1].value.as_str(), t.headers[0].value.as_str()), ("{{secret.weather}}", "Bearer {{secret.weather_2}}"));
        assert!(!json!(t).to_string().contains("t0k"), "keys don't stay in the bot");
        // As it was pasted, it does the same; and an agent may say something else.
        let bot = openbot_core::engine::blank("b", "B", "en");
        let packs = openbot_core::Packs::default();
        let engine = openbot_core::Engine::new(&bot, &packs, crate::api::clock());
        let s = engine.session("s", "en", 1);
        let send = |input: Value| match engine.request(&s, &t, &input).unwrap() {
            Effect::Http { url, body, .. } => (url, serde_json::from_str::<Value>(&body).unwrap()),
            e => panic!("{e:?}"),
        };
        let (url, body) = send(json!({}));
        assert!(url.starts_with("https://api.weather.example/v1/now?city=Hampi"), "{url}");
        assert_eq!(body, json!({ "days": 3, "tags": ["a"], "note": "say \"hi\"" }));
        let (url, body) = send(json!({ "city": "Goa", "days": 0, "tags": ["b", "c"] }));
        assert!(url.contains("city=Goa"));
        assert_eq!((&body["days"], &body["tags"]), (&json!(0), &json!(["b", "c"])));
    }

    #[test]
    fn changes_are_found_and_taken_over() {
        let before = openapi(SHOP, "https://x.example/spec.yaml").unwrap();
        let mut mine = before.found[0].tool.clone();
        mine.about = "Finds free seats. Use it before you promise any.".into();
        mine.schema["properties"]["day"]["description"] = "The day of the visit".into();
        assert!(compare(&mine, &before.found[0].tool).0.is_empty(), "what the author changed is no news");
        let later = SHOP
            .replace("summary: Lists tickets", "summary: Lists all tickets")
            .replace("/v2/", "/v3/")
            .replace(
                "- { name: halls, in: query, explode: false, schema: { type: array, items: { type: string } } }",
                "- { name: hall, in: query, required: true, schema: { type: string } }",
            )
            .replace("format: date } }", "format: date-time } }");
        let now = openapi(&later, "https://x.example/spec.yaml").unwrap();
        let (changes, tool) = compare(&mine, &now.found[0].tool);
        let texts: Vec<&str> = changes.iter().map(|c| c["text"].as_str().unwrap()).collect();
        assert_eq!(
            texts,
            [
                "The description has changed.",
                "\"day\" has changed.",
                "New: \"hall\", which it needs.",
                "Gone: \"halls\".",
                "The address is now https://in.tickets.example/v3/shows/{{input.show_id}}/tickets.",
                "What is added to the address has changed."
            ]
        );
        assert_eq!((changes[0]["clash"].as_bool(), tool.about.as_str()), (Some(true), mine.about.as_str()), "the author's words stay");
        assert!(tool.url.contains("/v3/"));
        assert_eq!(tool.schema["properties"]["day"]["description"], "The day of the visit");
        assert!(tool.schema["properties"]["hall"].is_object() && tool.schema["properties"]["halls"].is_null());
        assert_eq!(tool.schema["required"], json!(["show_id", "day", "hall"]));
        assert!(compare(&tool, &now.found[0].tool).0.is_empty(), "taken over, there is nothing more to say");

        // An operation that has moved is found again, unless it could be more than one.
        let all = |d: Description| d.found.into_iter().map(|f| (f.id, f.tool)).collect::<Vec<_>>();
        let moved = all(openapi(&SHOP.replace("  /shows/", "  /v3/shows/"), "https://x.example/spec.yaml").unwrap());
        assert!(moved.iter().all(|(id, _)| *id != mine.origin.id), "{:?}", mine.origin.id);
        let next = counterpart(&mine, &moved).unwrap();
        assert_eq!(compare(&mine, next).1.origin.id, next.origin.id);
        let mut twice = moved.clone();
        twice.push(("GET /v4/shows/{show_id}/tickets".into(), moved.iter().find(|x| x.1.origin.id == next.origin.id).unwrap().1.clone()));
        assert!(counterpart(&mine, &twice).is_none());
    }
}
