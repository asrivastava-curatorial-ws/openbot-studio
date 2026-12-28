//! Opening apps from Dify and workflows from n8n. Their steps become steps here with the same names and
//! places, and what they pass on becomes variables. What has no counterpart stays as an empty step, so
//! that the author sees where something is missing.

use super::*;
use openbot_core::expr;
use std::cell::RefCell;
use std::collections::BTreeSet;

/// Left of the first step, for the questions around a conversation.
const ROOM: f64 = 960.0;
/// What a chat begins with when its author wrote nothing.
const HELLO: &str = "Hello! What can I do for you?";

/// A line from an exit of one step to another.
type Wire = (String, String, String);

/// Where a step of theirs begins and ends here, when it takes more than one of ours.
type Placed = HashMap<String, (String, String)>;

fn text(v: &Value) -> String {
    to_text(v).trim().to_string()
}

fn each(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

/// A text as part of a formula.
fn quoted(t: &str) -> String {
    Value::from(t).to_string()
}

/// A short name for what a step finds, which no other has.
fn unique(used: &mut BTreeSet<String>, title: &str) -> String {
    let mut name = var(&title.to_lowercase()).split('_').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("_");
    name = name.chars().take(32).collect::<String>().trim_matches('_').to_string();
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
        name = format!("step_{name}").trim_end_matches('_').into();
    }
    if ["last", "lang", "event", "it", "i", "true", "false", "and", "or", "not", "in", "open", "bot", "channel", "contact", "secret", "query", "result", "item"]
        .contains(&name.as_str())
    {
        name.push_str("_1");
    }
    let base = name.clone();
    let mut n = 2;
    while !used.insert(name.clone()) {
        name = format!("{base}_{n}");
        n += 1;
    }
    name
}

/// Steps that can be reached from one, itself included.
fn reach(wires: &[Wire], from: &str) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut todo = vec![from.to_string()];
    while let Some(at) = todo.pop() {
        if seen.insert(at.clone()) {
            todo.extend(wires.iter().filter(|w| w.0 == at).map(|w| w.2.clone()));
        }
    }
    seen
}

impl Draft {
    /// Draws the lines. Where one exit led to several steps, they ran side by side over there; here one
    /// follows the other, before what comes after all of them.
    fn connect(&mut self, mut wires: Vec<Wire>) {
        let ports = |bot: &Bot, id: &str| -> Vec<String> {
            let Some(n) = bot.nodes.get(id) else { return vec![] };
            let decides = matches!(n.kind, Kind::Condition(_) | Kind::Route(_) | Kind::Question(_));
            bot.ports(n).into_iter().filter(|p| decides || p == "next").collect()
        };
        let mut side_by_side = false;
        for _ in 0..5000 {
            let mut seen = BTreeSet::new();
            wires.retain(|w| seen.insert(w.clone()));
            let two = wires.iter().enumerate().find_map(|(i, a)| wires[i + 1..].iter().position(|b| a.0 == b.0 && a.1 == b.1).map(|j| (i, i + 1 + j)));
            let Some((i, j)) = two else { break };
            side_by_side = true;
            let (a, b) = (wires[i].2.clone(), wires[j].2.clone());
            let (from_a, from_b) = (reach(&wires, &a), reach(&wires, &b));
            if from_b.contains(&a) {
                wires.remove(i);
                continue;
            }
            wires.remove(j);
            if from_a.contains(&b) {
                continue;
            }
            // Everything that only the first way has leads on to the second.
            let own: BTreeSet<String> = from_a.difference(&from_b).cloned().collect();
            for w in wires.iter_mut().filter(|w| own.contains(&w.0) && !own.contains(&w.2)) {
                w.2.clone_from(&b);
            }
            for id in &own {
                for p in ports(&self.bot, id) {
                    if !wires.iter().any(|w| w.0 == *id && w.1 == p) {
                        wires.push((id.clone(), p, b.clone()));
                    }
                }
            }
        }
        if side_by_side {
            self.note("Steps that ran at the same time now run one after the other. “Several at once” runs flows side by side.");
        }
        for (from, port, to) in wires {
            self.wire(&from, &port, &to);
        }
    }

    fn place(&mut self, id: &str, x: &Value, y: &Value, shift: (f64, f64)) {
        if let (Some(n), Some(x), Some(y)) = (self.bot.nodes.get_mut(id), x.as_f64(), y.as_f64()) {
            (n.x, n.y) = (x - shift.0, y - shift.1);
        }
    }

    /// A flow of its own, with its beginning. Gives both ids.
    fn flow(&mut self, name: &str) -> (String, String) {
        let mut id = var(&name.to_lowercase());
        while self.bot.flows.contains_key(&id) || id == MAIN || id.is_empty() {
            id.push('2');
        }
        let order = self.bot.flows.len() as f64 + 1.0;
        self.bot.flows.insert(id.clone(), FlowInfo { name: name.trim().into(), order, ..Default::default() });
        let start = self.add(&id, "", Kind::Start(Start::default()));
        (id, start)
    }

    /// The conversation around a flow that answered one message: a question first, and another one
    /// after each answer. Gives both.
    fn talk(&mut self, hello: &str) -> (String, String) {
        let lang = self.lang();
        let hello = if hello.trim().is_empty() { HELLO } else { hello.trim() };
        let mut ask = |title: &str, words: &str| {
            let q = Question { text: l10n(&lang, words), var: "query".into(), ..Default::default() };
            self.add(MAIN, title, Kind::Question(q))
        };
        (ask("What is it about?", hello), ask("Anything else?", "Can I do anything else for you?"))
    }

    /// A step for something that has to be chosen or made here first.
    fn missing(&mut self, flow: &str, title: &str, name: &str, what: &str) -> String {
        self.note(format!(
            "\"{title}\" used {what}. Add a tool for it under Tools, from the service's OpenAPI description or a curl command, and choose it in the step."
        ));
        self.add(flow, title, Kind::Tool(UseTool { var: name.into(), ..Default::default() }))
    }

    /// Says how a step or tool gets into its service.
    fn key(&mut self, title: &str, service: &str) {
        self.note(match service {
            "google" => format!("\"{title}\" needs a sign-in to Google with the name google: Settings, Passwords and keys."),
            "microsoft" => format!("\"{title}\" needs a sign-in to Microsoft 365 with the name microsoft: Settings, Passwords and keys."),
            _ => format!("\"{title}\" uses a ready-made tool. Give it its key: open it under Tools."),
        });
    }

    /// Whether a step or an agent uses a tool already.
    fn used(&self, id: &str) -> bool {
        let named = format!("tool:{id}");
        self.bot.nodes.values().any(|n| matches!(&n.kind, Kind::Tool(t) if t.tool == id)) || self.bot.agents.values().any(|a| a.uses.iter().any(|u| u.id == named))
    }

    /// One of the ready-made tools for services.
    fn ready(&mut self, service: &str, tool: &str) -> Option<String> {
        let id = format!("{service}_{tool}");
        if !self.bot.tools.contains_key(&id) {
            let all: Vec<Value> = serde_json::from_str(include_str!("../../services.json")).unwrap_or_default();
            let one = all.iter().find(|s| s["id"] == service)?["tools"].as_array()?.iter().find(|t| t["id"] == tool)?.clone();
            self.bot.tools.insert(id.clone(), serde_json::from_value(one["tool"].clone()).ok()?);
        }
        Some(id)
    }
}

/// `Name: value` lines, or a list of `{key, value}`.
fn pairs(v: &Value) -> Vec<(String, String)> {
    match v {
        Value::Array(a) => a
            .iter()
            .filter(|h| h["disabled"] != true)
            .map(|h| (text(if h["key"].is_null() { &h["name"] } else { &h["key"] }), text(&h["value"])))
            .filter(|h| !h.0.is_empty())
            .collect(),
        v => to_text(v).lines().filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).filter(|h| !h.0.is_empty()).collect(),
    }
}

/// What has to be found out, from a JSON Schema or an example of the answer.
fn wanted(schema: &Value) -> Vec<Param> {
    let kind = |v: &Value| match (v["type"].as_str().unwrap_or(""), v["format"].as_str()) {
        ("number" | "integer", _) => "number",
        ("boolean", _) => "yesno",
        ("array", _) => "list",
        ("object", _) => "any",
        (_, Some("date")) => "date",
        (_, Some("email")) => "email",
        _ => "text",
    };
    let names = |v: &Value| -> Vec<String> { v.as_object().into_iter().flatten().map(|(k, _)| k.clone()).collect() };
    if let Some(parts) = schema["properties"].as_object() {
        let needed: Vec<String> = each(&schema["required"]).map(text).collect();
        return parts
            .iter()
            .map(|(k, v)| {
                let options: Vec<String> = each(&v["enum"]).map(text).collect();
                Param {
                    name: var(k),
                    about: text(&v["description"]),
                    kind: if options.is_empty() { kind(v) } else { "choice" }.into(),
                    needed: needed.contains(k),
                    options: if options.is_empty() { names(&v["items"]["properties"]) } else { options },
                    ..Default::default()
                }
            })
            .collect();
    }
    let like = |v: &Value| match v {
        Value::Number(_) => "number",
        Value::Bool(_) => "yesno",
        Value::Array(_) => "list",
        Value::Object(_) => "any",
        _ => "text",
    };
    let example = schema.as_object().into_iter().flatten();
    example.map(|(k, v)| Param { name: var(k), about: format!("Such as {}", to_text(v)), kind: like(v).into(), options: names(&v[0]), ..Default::default() }).collect()
}

fn request(method: &str, url: String, query: Vec<(String, String)>, headers: Vec<(String, String)>, body: String, name: &str, value: &str) -> Kind {
    let more: Vec<String> = query.into_iter().map(|(k, v)| format!("{k}={v}")).collect();
    let url = if more.is_empty() { url } else { format!("{url}{}{}", if url.contains('?') { "&" } else { "?" }, more.join("&")) };
    Kind::Api(Api {
        method: if method.trim().is_empty() { "GET".into() } else { method.to_uppercase() },
        url,
        headers: headers.into_iter().map(|(name, value)| Header { name, value }).collect(),
        body,
        timeout: 30,
        save: vec![Assign { var: name.into(), value: value.into() }],
    })
}

// ---- Dify --------------------------------------------------------------------------------------------

/// The names under which steps keep what they find: the variable, and the kind of step.
struct Names {
    of: HashMap<String, (String, String)>,
    /// What `{{#context#}}` means where it stands.
    context: String,
}

impl Names {
    /// A path such as `["1711527784865", "text"]` in our words.
    fn path(&self, parts: &[String]) -> String {
        let join =
            |first: &str, rest: &[String]| [first.to_string()].into_iter().chain(rest.iter().filter(|p| !p.is_empty()).map(|p| var(p))).collect::<Vec<_>>().join(".");
        let (Some(first), rest) = (parts.first(), parts.get(1..).unwrap_or(&[])) else { return "last".into() };
        let second = rest.first().map_or("", String::as_str);
        let system = |what: &str| match what {
            "query" => "query".to_string(),
            "files" => "files".into(),
            other => var(other),
        };
        match first.as_str() {
            "sys" => system(second),
            "conversation" | "env" => join(&var(second), rest.get(1..).unwrap_or(&[])),
            "context" => self.context.clone(),
            id => match self.of.get(id) {
                None => join(&var(id), rest),
                Some((_, kind)) if kind == "start" => second.strip_prefix("sys.").map_or_else(|| join(&var(second), rest.get(1..).unwrap_or(&[])), system),
                Some((name, kind)) => {
                    // Steps with one result keep it as it is.
                    let whole = match kind.as_str() {
                        "llm" | "document-extractor" => ["text", "structured_output", "reasoning_content"].contains(&second),
                        "template-transform" | "variable-aggregator" | "variable-assigner" => second == "output",
                        "knowledge-retrieval" => second == "result",
                        "iteration" if second == "item" || second == "index" => return second.into(),
                        "iteration" => second == "output",
                        "question-classifier" => return format!("{name}.topic"),
                        "http-request" if second == "status_code" => return format!("{name}.status"),
                        _ => false,
                    };
                    join(name, if whole { &rest[1..] } else { rest })
                }
            },
        }
    }

    fn selector(&self, v: &Value) -> String {
        self.path(&each(v).map(text).collect::<Vec<_>>())
    }

    /// `{{#1711527784865.text#}}` in a text becomes `{{name}}`.
    fn fill(&self, t: &str) -> String {
        let mut out = String::new();
        let mut rest = t;
        while let Some(from) = rest.find("{{#") {
            let Some(len) = rest[from..].find("#}}") else { break };
            let inside = rest[from + 3..from + len].trim();
            out.push_str(&rest[..from]);
            rest = &rest[from + len + 3..];
            if inside != "histories" {
                let parts: Vec<String> = inside.split('.').map(String::from).collect();
                // Braces of the text itself must not run into ours.
                let (before, after) = (if out.ends_with('{') { " " } else { "" }, if rest.starts_with('}') { " " } else { "" });
                out.push_str(&format!("{before}{{{{{}}}}}{after}", self.path(&parts)));
            }
        }
        out + rest
    }

    /// A value that is one of these texts, as part of a formula.
    fn value(&self, v: &Value) -> String {
        match v {
            Value::String(t) => {
                let filled = self.fill(t);
                match filled.trim().strip_prefix("{{").and_then(|x| x.strip_suffix("}}")) {
                    Some(path) if !path.contains("{{") => path.trim().into(),
                    _ => quoted(&filled),
                }
            }
            Value::Null => "\"\"".into(),
            Value::Array(a) => format!("[{}]", a.iter().map(|x| self.value(x)).collect::<Vec<_>>().join(", ")),
            v => v.to_string(),
        }
    }
}

/// The parts of a Jinja template: texts, values, loops and conditions.
enum Bit {
    Text(String),
    Value(String),
    /// The list, and what is written for each of its entries.
    Each(String, Vec<Bit>),
    If(Vec<(String, Vec<Bit>)>),
}

/// A template in Dify's language as one of ours, if everything in it has a counterpart.
fn jinja(template: &str, mut known: HashMap<String, String>) -> Option<String> {
    let mut rest = template;
    let bits = jinja_bits(&mut rest, &mut known, false)?.0;
    let whole = |b: &Bit| match b {
        Bit::Text(t) => t.clone(),
        b => format!("{{{{{}}}}}", jinja_formula(std::slice::from_ref(b))),
    };
    let out: String = bits.iter().map(whole).collect();
    openbot_core::template::parts(&out).into_iter().flatten().all(|e| expr::parse(e).is_ok()).then_some(out)
}

/// Several parts as one formula.
fn jinja_formula(bits: &[Bit]) -> String {
    let one = |b: &Bit| match b {
        Bit::Text(t) => quoted(t),
        Bit::Value(v) => format!("text({v})"),
        Bit::Each(list, body) => format!("join(map({list}, {}), \"\")", jinja_formula(body)),
        Bit::If(ways) => {
            ways.iter().rev().fold(
                "\"\"".to_string(),
                |other, (when, body)| if when.is_empty() { jinja_formula(body) } else { format!("if({when}, {}, {other})", jinja_formula(body)) },
            )
        }
    };
    match bits {
        [] => "\"\"".into(),
        [Bit::Value(v)] => v.clone(),
        all => all.iter().map(one).collect::<Vec<_>>().join(" + "),
    }
}

/// Reads up to the end, or to the word that ends a loop or a condition. Gives that word.
fn jinja_bits(rest: &mut &str, known: &mut HashMap<String, String>, inside: bool) -> Option<(Vec<Bit>, String)> {
    let mut out = Vec::new();
    loop {
        let Some(at) = rest
            .find('{')
            .map(|first| {
                (first..rest.len())
                    .find(|i| rest.is_char_boundary(*i) && (rest[*i..].starts_with("{{") || rest[*i..].starts_with("{%") || rest[*i..].starts_with("{#")))
                    .unwrap_or(rest.len())
            })
            .filter(|i| *i < rest.len())
        else {
            out.push(Bit::Text(rest.to_string()));
            *rest = "";
            return (!inside).then_some((out, String::new()));
        };
        if at > 0 {
            out.push(Bit::Text(rest[..at].to_string()));
        }
        let close = match &rest[at..at + 2] {
            "{{" => "}}",
            "{%" => "%}",
            _ => "#}",
        };
        let len = rest[at..].find(close)?;
        let (word, inner) = (&rest[at..at + 2], rest[at + 2..at + len].trim_matches(['-', ' ', '\n', '\t']).to_string());
        *rest = &rest[at + len + 2..];
        match word {
            "{#" => continue,
            "{{" => out.push(Bit::Value(jinja_value(&inner, known)?)),
            _ => {
                let (what, about) = inner.split_once(char::is_whitespace).unwrap_or((&inner, ""));
                match what {
                    "for" => {
                        let (item, list) = about.split_once(" in ")?;
                        let list = jinja_value(list, known)?;
                        let before = known.insert(item.trim().into(), "it".into());
                        known.insert("loop.index".into(), "i".into());
                        let (body, end) = jinja_bits(rest, known, true)?;
                        known.remove(item.trim());
                        known.extend(before.map(|b| (item.trim().to_string(), b)));
                        out.push(Bit::Each(list, (end == "endfor").then_some(body)?));
                    }
                    "if" => {
                        let mut ways = Vec::new();
                        let mut when = jinja_value(about, known)?;
                        loop {
                            let (body, end) = jinja_bits(rest, known, true)?;
                            ways.push((when, body));
                            when = match end.split_once(' ').unwrap_or((&end, "")) {
                                ("endif", _) => break,
                                ("else", _) => String::new(),
                                ("elif", next) => jinja_value(next, known)?,
                                _ => return None,
                            };
                        }
                        out.push(Bit::If(ways));
                    }
                    "endfor" | "endif" | "else" | "elif" if inside => return Some((out, inner)),
                    _ => return None,
                }
            }
        }
    }
}

/// `names | join(", ")` as `join(names, ", ")`.
fn jinja_value(src: &str, known: &HashMap<String, String>) -> Option<String> {
    // Cut at the filters, but not inside quotes.
    let mut parts = vec![String::new()];
    let mut quote = None;
    for c in src.chars() {
        match (quote, c) {
            (None, '|') => {
                parts.push(String::new());
                continue;
            }
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if q == c => quote = None,
            _ => {}
        }
        parts.last_mut()?.push(c);
    }
    let name = |src: &str| -> String {
        let mut out = String::new();
        let mut word = String::new();
        let mut quote = None;
        for c in src.chars().chain(['\0']) {
            if quote.is_none() && (expr::is_name_char(c) || c == '.') {
                word.push(c);
                continue;
            }
            if !word.is_empty() {
                let (first, rest) = word.split_once('.').map_or((word.as_str(), String::new()), |(f, r)| (f, format!(".{r}")));
                out.push_str(&known.get(&word).cloned().unwrap_or_else(|| known.get(first).map_or_else(|| word.clone(), |k| format!("{k}{rest}"))));
                word.clear();
            }
            match quote {
                None if c == '"' || c == '\'' => quote = Some(c),
                Some(q) if q == c => quote = None,
                _ => {}
            }
            if c != '\0' {
                out.push(c);
            }
        }
        out.trim().to_string()
    };
    let mut value = name(&parts[0]);
    for (ours, end) in [("not empty", " is defined"), ("empty", " is not defined"), ("empty", " is none")] {
        if let Some(v) = value.strip_suffix(end) {
            value = format!("{ours}({v})");
        }
    }
    for f in &parts[1..] {
        let f = f.trim();
        let (word, args) = f.split_once('(').map_or((f, String::new()), |(w, a)| (w, name(a.trim_end().strip_suffix(')').unwrap_or(a))));
        let with = |n: &str, usual: &str| format!("{n}({value}, {})", if args.trim().is_empty() { usual } else { args.trim() });
        value = match word.trim() {
            "join" => with("join", "\"\""),
            "default" | "d" => with("default", "\"\""),
            "replace" => with("replace", "\"\""),
            "round" => with("round", "0"),
            "truncate" => with("cut", "255"),
            "length" | "count" => format!("len({value})"),
            "upper" | "lower" | "trim" | "title" | "sort" | "unique" | "reverse" | "sum" => format!("{}({value})", word.trim()),
            "capitalize" => format!("title({value})"),
            "tojson" => format!("json({value})"),
            "int" | "float" => format!("number({value})"),
            "string" => format!("text({value})"),
            "first" => format!("item({value}, 1)"),
            "last" => format!("item({value}, -1)"),
            "safe" | "e" | "escape" => value,
            _ => return None,
        };
    }
    expr::parse(&value).ok().map(|_| value)
}

/// A comparison as a formula. Both tools use nearly the same words for them.
fn compare(a: &str, op: &str, b: &str) -> String {
    let number = |x: &str| if x.trim_matches('"').parse::<f64>().is_ok() { x.trim_matches('"').to_string() } else { format!("number({x})") };
    match op {
        "contains" | "exists in" => format!("{a} contains {b}"),
        "not contains" | "notContains" => format!("not ({a} contains {b})"),
        "start with" | "startsWith" => format!("starts({a}, {b})"),
        "notStartsWith" => format!("not starts({a}, {b})"),
        "end with" | "endsWith" => format!("ends({a}, {b})"),
        "notEndsWith" => format!("not ends({a}, {b})"),
        "is not" | "≠" | "notEquals" | "notEqual" => format!("{a} != {b}"),
        "empty" | "null" | "not exists" | "isEmpty" | "notExists" => format!("empty({a})"),
        "not empty" | "not null" | "exists" | "isNotEmpty" | "notEmpty" => format!("not empty({a})"),
        ">" | "gt" | "larger" => format!("number({a}) > {}", number(b)),
        "<" | "lt" | "smaller" => format!("number({a}) < {}", number(b)),
        "≥" | ">=" | "gte" | "largerEqual" => format!("number({a}) >= {}", number(b)),
        "≤" | "<=" | "lte" | "smallerEqual" => format!("number({a}) <= {}", number(b)),
        "after" | "afterOrEquals" => format!("unix({a}) >= unix({b})"),
        "before" | "beforeOrEquals" => format!("unix({a}) <= unix({b})"),
        "in" => format!("{b} contains {a}"),
        "not in" => format!("not ({b} contains {a})"),
        "regex" => format!("matches({a}, {b})"),
        "notRegex" => format!("not matches({a}, {b})"),
        "true" => a.into(),
        "false" => format!("not {a}"),
        "lengthEquals" => format!("len({a}) == {}", number(b)),
        "lengthGt" => format!("len({a}) > {}", number(b)),
        "lengthLt" => format!("len({a}) < {}", number(b)),
        _ => format!("{a} == {b}"),
    }
}

/// What people fill in, as inputs of a flow.
fn dify_input(v: &Value) -> Param {
    let kind = match v["type"].as_str().unwrap_or("") {
        "paragraph" => "long",
        "number" => "number",
        "select" => "choice",
        "checkbox" => "yesno",
        "file" => "file",
        "file-list" => "list",
        _ => "",
    };
    Param {
        name: var(&text(&v["variable"])),
        about: text(&v["label"]),
        kind: kind.into(),
        needed: v["required"] == true,
        options: each(&v["options"]).map(text).collect(),
        label: L10n::from([("en".to_string(), text(&v["label"]))]),
        ..Default::default()
    }
}

/// The same inputs as questions, for a conversation.
fn ask_inputs(d: &mut Draft, inputs: &[Param]) -> Option<String> {
    let lang = d.lang();
    let fields: Vec<Question> = inputs
        .iter()
        .enumerate()
        .map(|(n, p)| Question {
            id: format!("f{n}"),
            label: l10n(&lang, p.about.clone()),
            text: l10n(&lang, if p.about.ends_with(['?', ':', '.']) { p.about.clone() } else { format!("{}?", p.about) }),
            expect: match p.kind.as_str() {
                "number" | "choice" | "yesno" | "file" => p.kind.clone(),
                _ => "text".into(),
            },
            var: p.name.clone(),
            choices: p.options.iter().enumerate().map(|(i, o)| Choice { id: format!("c{i}"), label: l10n(&lang, o.clone()), ..Default::default() }).collect(),
            optional: !p.needed,
            ..Default::default()
        })
        .collect();
    (!fields.is_empty()).then(|| d.add(MAIN, "What it needs to know", Kind::Form(Form { fields, ..Default::default() })))
}

pub(super) fn dify(d: &mut Draft, v: &Value) {
    let app = &v["app"];
    d.bot.name = text(&app["name"]);
    d.bot.description = text(&app["description"]);
    let icon = text(&app["icon"]);
    if !icon.is_empty() && !icon.is_ascii() {
        d.bot.look.avatar.clone_from(&icon);
    }
    d.bot.ai.max_tokens = 1000;
    if v["workflow"].is_object() {
        dify_flow(d, &v["workflow"], app["mode"] == "advanced-chat");
        return;
    }
    // One prompt with a chat around it is an agent here.
    let m = &v["model_config"];
    let lang = d.lang();
    let names = Names { of: HashMap::new(), context: String::new() };
    let asks: Vec<Param> = each(&m["user_input_form"])
        .filter_map(|f| f.as_object()?.iter().next())
        .map(|(kind, f)| dify_input(&json!({ "type": kind, "variable": f["variable"], "label": f["label"], "required": f["required"], "options": f["options"] })))
        .collect();
    let complete = app["mode"] == "completion";
    let params = &m["model"]["completion_params"];
    let agent = Agent {
        name: d.bot.name.clone(),
        icon: if d.bot.look.avatar.is_empty() { "🧭".into() } else { d.bot.look.avatar.clone() },
        about: d.bot.description.clone(),
        instructions: names.fill(&text(&m["pre_prompt"])),
        temperature: params["temperature"].as_f64().unwrap_or(0.3),
        max_tokens: params["max_tokens"].as_u64().unwrap_or(0) as u32,
        style: "text".into(),
        documents: if each(&m["dataset_configs"]["datasets"]["datasets"]).next().is_some() { "first".into() } else { String::new() },
        greeting: match text(&m["opening_statement"]) {
            hello if hello.trim().is_empty() && !complete => l10n(&lang, HELLO),
            hello => l10n(&lang, hello),
        },
        suggest: each(&m["suggested_questions"]).map(|q| l10n(&lang, text(q))).filter(|q| !q[&lang].is_empty()).collect(),
        rounds: m["agent_mode"]["max_iteration"].as_u64().unwrap_or(10) as u32,
        ..Default::default()
    };
    if !agent.documents.is_empty() {
        d.note("The documents aren't in this file. Add them again under Documents.");
    }
    let tools: Vec<String> = each(&m["agent_mode"]["tools"])
        .filter(|t| t["enabled"] != false)
        .map(|t| text(if t["tool_label"].is_string() { &t["tool_label"] } else { &t["tool_name"] }))
        .collect();
    if !tools.is_empty() {
        d.note(format!("The agent used these tools, which have to be added under Tools and allowed on its page: {}.", tools.join(", ")));
    }
    d.note(format!("It used the model {}. The bot now uses the one chosen in Settings, AI model.", text(&m["model"]["name"])));
    d.bot.agents.insert("agent".into(), agent);
    let step = Employ {
        agent: "agent".into(),
        keep_going: !complete,
        start: if complete { "now" } else { "auto" }.into(),
        input: if complete { "Do it now, with what you were told.".into() } else { "{{last}}".into() },
        ..Default::default()
    };
    let form = ask_inputs(d, &asks);
    let title = d.bot.name.clone();
    let talk = d.add(MAIN, &title, Kind::Agent(step));
    match form {
        Some(f) => {
            d.wire("start", "next", &f);
            d.wire(&f, "next", &talk);
        }
        None => d.wire("start", "next", &talk),
    }
}

/// The plain words of a note, which Dify keeps as a tree.
fn note_text(v: &Value, out: &mut String) {
    match v {
        Value::Object(m) => {
            if let Some(t) = m.get("text").and_then(Value::as_str) {
                out.push_str(t);
            }
            if let Some(inside) = m.get("children") {
                note_text(inside, out);
            }
            if m.get("type").is_some_and(|t| t == "paragraph" || t == "heading" || t == "listitem") {
                out.push('\n');
            }
        }
        Value::Array(a) => a.iter().for_each(|x| note_text(x, out)),
        _ => {}
    }
}

fn dify_flow(d: &mut Draft, w: &Value, chat: bool) {
    let graph = &w["graph"];
    let nodes: Vec<&Value> = each(&graph["nodes"]).collect();
    let data = |n: &Value| n["data"].clone();
    let kind_of = |n: &Value| text(&n["data"]["type"]);
    let mut used = BTreeSet::new();
    let mut names = Names { of: HashMap::new(), context: String::new() };
    for v in each(&w["conversation_variables"]).chain(each(&w["environment_variables"])) {
        let name = var(&text(&v["name"]));
        used.insert(name.clone());
        if v["value_type"] == "secret" {
            d.note(format!("Keep the key \"{name}\" under Settings, Passwords and keys, and write {{{{secret.{name}}}}} where it is used."));
        } else {
            d.bot.variables.insert(name, v["value"].clone());
        }
    }
    let begins = |k: &str| k == "start" || k.starts_with("trigger-");
    for n in &nodes {
        let kind = kind_of(n);
        if kind == "start" {
            each(&n["data"]["variables"]).for_each(|v| _ = used.insert(var(&text(&v["variable"]))));
        }
        if !kind.is_empty() {
            let title = text(&n["data"]["title"]);
            let name = if begins(&kind) { "event".into() } else { unique(&mut used, &title) };
            names.of.insert(text(&n["id"]), (name, kind));
        }
    }
    // Conversations stay in the main flow. Anything else gets a flow with inputs, a page to run it, and an address.
    let inputs: Vec<Param> = nodes.iter().filter(|n| kind_of(n) == "start").flat_map(|n| each(&n["data"]["variables"])).map(dify_input).collect();
    let (main, start) = if chat { (MAIN.to_string(), "start".to_string()) } else { d.flow(&d.bot.name.clone()) };
    let mut placed: Placed = HashMap::new();
    let mut wires: Vec<Wire> = Vec::new();
    let mut flow_of: HashMap<String, String> = HashMap::new();
    let mut last_step: HashMap<String, String> = HashMap::new();
    if !chat {
        if let Some(f) = d.bot.flows.get_mut(&main) {
            (f.inputs, f.output) = (inputs.clone(), "result".into());
        }
    }
    // Each iteration is a flow of its own, run for every item.
    for n in nodes.iter().filter(|n| ["iteration", "loop"].contains(&kind_of(n).as_str())) {
        let (flow, begin) = d.flow(&text(&n["data"]["title"]));
        let result = names.selector(&n["data"]["output_selector"]);
        if let Some(f) = d.bot.flows.get_mut(&flow) {
            f.inputs = vec![Param { name: "item".into(), kind: "any".into(), about: "One of the list".into(), ..Default::default() }];
            f.output = "result".into();
        }
        let done = d.add(&flow, "Result", Kind::Set(SetVars { items: vec![Assign { var: "result".into(), value: format!("={result}") }] }));
        let end = d.add(&flow, "", Kind::End(End { back: true, ..Default::default() }));
        wires.push((done.clone(), "next".into(), end));
        let inner = text(&n["data"]["start_node_id"]);
        placed.insert(format!("{}#start", text(&n["id"])), (begin.clone(), begin.clone()));
        if !nodes.iter().any(|x| x["id"] == inner.as_str() && kind_of(x).ends_with("-start")) && !inner.is_empty() {
            wires.push((begin, "next".into(), format!("@{inner}")));
        }
        last_step.insert(flow.clone(), done);
        flow_of.insert(text(&n["id"]), flow);
    }
    let of = |n: &Value| {
        [&n["parentId"], &n["data"]["iteration_id"], &n["data"]["loop_id"]].into_iter().find_map(|p| flow_of.get(p.as_str()?)).cloned().unwrap_or_else(|| main.clone())
    };
    let left = |flow: &str| {
        let at =
            |k: &str| nodes.iter().filter(|n| of(n) == flow && n["data"]["type"].is_string()).filter_map(|n| n["position"][k].as_f64()).fold(f64::INFINITY, f64::min);
        (at("x") - if flow == MAIN { ROOM } else { 80.0 }, at("y") - 80.0)
    };
    let mut models = BTreeSet::new();
    for n in &nodes {
        let (id, kind, v, flow) = (text(&n["id"]), kind_of(n), data(n), of(n));
        let title = text(&v["title"]);
        let name = names.of.get(&id).map(|x| x.0.clone()).unwrap_or_default();
        let shift = left(&flow);
        if n["type"] == "custom-note" {
            let mut words = String::new();
            note_text(&serde_json::from_str(&text(&v["text"])).unwrap_or(Value::Null), &mut words);
            if !words.trim().is_empty() {
                let (x, y) = (n["position"]["x"].as_f64().unwrap_or(0.0) - shift.0, n["position"]["y"].as_f64().unwrap_or(0.0) - shift.1);
                let note = Note {
                    flow,
                    x,
                    y,
                    w: v["width"].as_f64().unwrap_or(240.0),
                    h: v["height"].as_f64().unwrap_or(120.0),
                    text: words.trim().into(),
                    ..Default::default()
                };
                d.bot.notes.insert(format!("n{id}"), note);
            }
            continue;
        }
        names.context = names.selector(&v["context"]["variable_selector"]);
        if let Some(m) = v["model"]["name"].as_str() {
            models.insert(m.to_string());
        }
        let step = match kind.as_str() {
            "" => continue,
            "start" => {
                d.place(&start, &n["position"]["x"], &n["position"]["y"], shift);
                placed.insert(id, (start.clone(), start.clone()));
                continue;
            }
            k if k.starts_with("trigger-") => {
                placed.insert(id, (start.clone(), start.clone()));
                let (when, cron) = match k {
                    "trigger-schedule" => ("cron", text(&v["cron_expression"])),
                    "trigger-webhook" => ("call", String::new()),
                    _ => {
                        d.note(format!("\"{title}\" started the workflow when a service had news. Choose what starts it under Automate."));
                        ("call", String::new())
                    }
                };
                let mut r = Routine { name: title, on: true, when: when.into(), flow: main.clone(), ..Default::default() };
                if !cron.is_empty() {
                    r.cron = cron;
                } else if k == "trigger-schedule" {
                    d.note(format!("Set the times of \"{}\" again under Automate.", r.name));
                }
                d.bot.routines.insert(format!("r{}", d.bot.routines.len() + 1), r);
                continue;
            }
            k if k.ends_with("-start") => {
                let begin = placed.get(&format!("{}#start", text(&n["parentId"]))).cloned();
                placed.extend(begin.map(|b| (id, b)));
                continue;
            }
            "llm" => {
                let mut said: Vec<(String, String)> = match &v["prompt_template"] {
                    Value::Array(a) => {
                        a.iter().map(|m| (text(&m["role"]), names.fill(&text(if m["edition_type"] == "jinja2" { &m["jinja2_text"] } else { &m["text"] })))).collect()
                    }
                    one => vec![("user".into(), names.fill(&text(&one["text"])))],
                };
                said.retain(|m| !m.1.is_empty());
                // The last thing the user says is what it answers. Without that, the instructions are the task.
                let input = said.iter().rposition(|m| m.0 == "user").or(said.len().checked_sub(1)).map(|i| said.remove(i).1).unwrap_or_default();
                let instructions = said
                    .iter()
                    .map(|m| if m.0 == "system" { m.1.clone() } else { format!("{}: {}", if m.0 == "user" { "User" } else { "You" }, m.1) })
                    .collect::<Vec<_>>()
                    .join("\n\n");
                if v["vision"]["enabled"] == true {
                    d.note(format!("\"{title}\" looked at pictures. Say which under “Pictures” in the step."));
                }
                let history =
                    if v["memory"].is_object() { v["memory"]["window"]["size"].as_u64().filter(|_| v["memory"]["window"]["enabled"] == true).unwrap_or(10) } else { 0 };
                Kind::Ai(Ai {
                    instructions,
                    input,
                    start: "answer".into(),
                    use_knowledge: false,
                    say: false,
                    history: history.min(50) as u32,
                    results: if v["structured_output_enabled"] == true { wanted(&v["structured_output"]["schema"]) } else { vec![] },
                    max_tokens: v["model"]["completion_params"]["max_tokens"].as_u64().unwrap_or(0) as u32,
                    var: name.clone(),
                    ..Default::default()
                })
            }
            "knowledge-retrieval" => {
                d.note("The documents aren't in this file. Add them again under Documents.");
                let top = v["multiple_retrieval_config"]["top_k"].as_u64().unwrap_or(3) as u32;
                Kind::Knowledge(Knowledge {
                    query: format!("{{{{{}}}}}", names.selector(&v["query_variable_selector"])),
                    start: "answer".into(),
                    top,
                    say: false,
                    var: name.clone(),
                    ..Default::default()
                })
            }
            "question-classifier" => {
                let classes: Vec<(String, String)> = each(&v["classes"]).map(|c| (text(&c["id"]), text(&c["name"]))).collect();
                let topic = Param {
                    name: "topic".into(),
                    about: "What it is about".into(),
                    kind: "choice".into(),
                    needed: true,
                    options: classes.iter().map(|c| c.1.clone()).collect(),
                    ..Default::default()
                };
                let first = d.add(
                    &flow,
                    &title,
                    Kind::Ai(Ai {
                        instructions: names.fill(&format!("Say which of the topics the text is about. {}", text(&v["instructions"]))),
                        input: format!("{{{{{}}}}}", names.selector(&v["query_variable_selector"])),
                        start: "answer".into(),
                        use_knowledge: false,
                        history: 0,
                        say: false,
                        results: vec![topic],
                        var: name.clone(),
                        ..Default::default()
                    }),
                );
                let branches = classes.iter().map(|(id, c)| Branch { id: id.clone(), label: c.clone(), expr: format!("{name}.topic == {}", quoted(c)) }).collect();
                let then = d.add(&flow, "By topic", Kind::Condition(Condition { branches }));
                d.place(&first, &n["position"]["x"], &n["position"]["y"], shift);
                d.place(&then, &json!(n["position"]["x"].as_f64().unwrap_or(0.0) + 10.0), &json!(n["position"]["y"].as_f64().unwrap_or(0.0) + 200.0), shift);
                wires.push((first.clone(), "next".into(), then.clone()));
                placed.insert(id, (first, then));
                continue;
            }
            "parameter-extractor" => {
                let results = each(&v["parameters"])
                    .map(|p| {
                        let options: Vec<String> = each(&p["options"]).map(text).collect();
                        let kind = match p["type"].as_str().unwrap_or("") {
                            "number" => "number",
                            "bool" | "boolean" => "yesno",
                            t if t.starts_with("array") => "list",
                            _ if !options.is_empty() => "choice",
                            _ => "text",
                        };
                        Param {
                            name: var(&text(&p["name"])),
                            about: text(&p["description"]),
                            kind: kind.into(),
                            needed: p["required"] == true,
                            options,
                            ..Default::default()
                        }
                    })
                    .collect();
                let instructions = names.fill(&text(&v["instruction"]));
                Kind::Ai(Ai {
                    instructions: if instructions.is_empty() { "Find these in the text.".into() } else { instructions },
                    input: format!("{{{{{}}}}}", names.selector(&v["query"])),
                    start: "answer".into(),
                    use_knowledge: false,
                    history: 0,
                    say: false,
                    results,
                    var: name.clone(),
                    ..Default::default()
                })
            }
            "agent" => {
                let part = |k: &str| names.fill(&text(&v["agent_parameters"][k]["value"]));
                let key = name.clone();
                let tools: Vec<String> =
                    each(&v["agent_parameters"]["tools"]["value"]).map(|t| text(if t["tool_label"].is_string() { &t["tool_label"] } else { &t["tool_name"] })).collect();
                if !tools.is_empty() {
                    d.note(format!("\"{title}\" used these tools, which have to be added under Tools and allowed on its page: {}.", tools.join(", ")));
                }
                d.bot.agents.insert(
                    key.clone(),
                    Agent {
                        name: title.clone(),
                        instructions: part("instruction"),
                        documents: String::new(),
                        style: "text".into(),
                        rounds: part("maximum_iterations").parse().unwrap_or(10),
                        ..Default::default()
                    },
                );
                Kind::Agent(Employ {
                    agent: key,
                    input: Some(part("query")).filter(|q| !q.is_empty()).unwrap_or_else(|| "{{query}}".into()),
                    start: "answer".into(),
                    keep_going: false,
                    say: false,
                    var: name.clone(),
                    ..Default::default()
                })
            }
            "if-else" => {
                let cases: Vec<Value> = v["cases"]
                    .as_array()
                    .cloned()
                    .unwrap_or_else(|| vec![json!({ "case_id": "true", "conditions": v["conditions"], "logical_operator": v["logical_operator"] })]);
                let branches = cases
                    .iter()
                    .map(|c| {
                        let tests: Vec<String> = each(&c["conditions"])
                            .map(|t| compare(&names.selector(&t["variable_selector"]), &text(&t["comparison_operator"]), &names.value(&t["value"])))
                            .collect();
                        let id = text(if c["case_id"].is_null() { &c["id"] } else { &c["case_id"] });
                        Branch { id, label: String::new(), expr: tests.join(if c["logical_operator"] == "or" { " or " } else { " and " }) }
                    })
                    .collect();
                Kind::Condition(Condition { branches })
            }
            "code" => {
                let given: Vec<String> = each(&v["variables"])
                    .map(|x| format!("{}: vars.{}", quoted(&text(&x["variable"])), names.selector(&x["value_selector"]).replace('.', "?.")))
                    .collect();
                let code = to_text(&v["code"]);
                let code = if text(&v["code_language"]).starts_with("python") {
                    d.note(format!("\"{title}\" is written in Python, which doesn't run here. Its lines are kept as a remark: write them again in JavaScript."));
                    let lines: String = code.lines().map(|l| format!("// {l}\n")).collect();
                    format!("const given = {{ {} }};\n\n{lines}\nthrow new Error(\"Write this step again in JavaScript.\");", given.join(", "))
                } else {
                    format!("{}\n\nreturn main({{ {} }});", code.trim(), given.join(", "))
                };
                Kind::Code(Code { code, save: vec![Assign { var: name.clone(), value: "=result".into() }], timeout: 10 })
            }
            "template-transform" => {
                let known = each(&v["variables"]).map(|x| (text(&x["variable"]), names.selector(&x["value_selector"]))).collect();
                let template = to_text(&v["template"]);
                let words = jinja(&template, known).unwrap_or_else(|| {
                    d.note(format!("\"{title}\" has something in its text that has to be written again as a formula, such as {{{{join(map(rows, it.name), \", \")}}}}."));
                    template.replace("{{", "[").replace("}}", "]").replace("{%", "[").replace("%}", "]")
                });
                Kind::Set(SetVars { items: vec![Assign { var: name.clone(), value: words.trim().into() }] })
            }
            "variable-aggregator" | "variable-assigner" => {
                let all: Vec<String> = each(&v["variables"]).map(|x| names.selector(x)).collect();
                let one = all.iter().rev().skip(1).fold(all.last().cloned().unwrap_or_else(|| "\"\"".into()), |rest, x| format!("default({x}, {rest})"));
                Kind::Set(SetVars { items: vec![Assign { var: name.clone(), value: format!("={one}") }] })
            }
            "assigner" => {
                let one = |target: String, op: &str, value: String| {
                    let value = match op {
                        "clear" => return Assign { var: target, value: String::new() },
                        "append" => format!("push({target}, {value})"),
                        "extend" => format!("merge({target}, {value})"),
                        "remove-first" => format!("filter({target}, i > 1)"),
                        "remove-last" => format!("filter({target}, i < {})", format_args!("len({target})")),
                        "+=" | "-=" | "*=" | "/=" => format!("{target} {} {value}", &op[..1]),
                        _ => value,
                    };
                    Assign { var: target, value: format!("={value}") }
                };
                let value =
                    |x: &Value, kind: &Value| if kind == "variable" || x.is_array() && each(x).all(Value::is_string) { names.selector(x) } else { names.value(x) };
                let mut items: Vec<Assign> =
                    each(&v["items"]).map(|x| one(names.selector(&x["variable_selector"]), &text(&x["operation"]), value(&x["value"], &x["input_type"]))).collect();
                if items.is_empty() {
                    items.push(one(names.selector(&v["assigned_variable_selector"]), &text(&v["write_mode"]), value(&v["input_variable_selector"], &json!("variable"))));
                }
                Kind::Set(SetVars { items })
            }
            "http-request" => {
                let fill = |l: Vec<(String, String)>| l.into_iter().map(|(k, v)| (names.fill(&k), names.fill(&v))).collect::<Vec<_>>();
                let mut headers = fill(pairs(&v["headers"]));
                if v["authorization"]["type"] == "api-key" {
                    let c = &v["authorization"]["config"];
                    let head = Some(text(&c["header"])).filter(|h| !h.is_empty()).unwrap_or_else(|| "Authorization".into());
                    let scheme = match c["type"].as_str() {
                        Some("bearer") => "Bearer ",
                        Some("basic") => "Basic ",
                        _ => "",
                    };
                    d.note(format!("\"{title}\" needs a key. Keep it under Settings, Passwords and keys, as \"{name}\"."));
                    headers.push((head, format!("{scheme}{{{{secret.{name}}}}}")));
                }
                let b = &v["body"];
                let parts = |b: &Value| if b["data"].is_array() { pairs(&b["data"]) } else { pairs(&json!(to_text(&b["data"]))) };
                let body = match b["type"].as_str().unwrap_or("none") {
                    "none" => String::new(),
                    "form-data" | "x-www-form-urlencoded" => {
                        headers.push(("Content-Type".into(), "application/x-www-form-urlencoded".into()));
                        fill(parts(b)).iter().map(|(k, v)| format!("{k}={}", v.replace("{{", "{{encode(").replace("}}", ")}}"))).collect::<Vec<_>>().join("&")
                    }
                    _ if b["data"].is_array() => names.fill(&each(&b["data"]).map(|x| to_text(&x["value"])).collect::<String>()),
                    _ => names.fill(&to_text(&b["data"])),
                };
                request(&text(&v["method"]), names.fill(&text(&v["url"])), fill(pairs(&v["params"])), headers, body, &name, "={body: response, status: status}")
            }
            "iteration" | "loop" => {
                let inner = flow_of.get(&id).cloned().unwrap_or_default();
                let list = if kind == "loop" {
                    d.note(format!("\"{title}\" was a loop with a condition for its end. It now runs a fixed number of times: check it."));
                    format!("range(1, {})", v["loop_count"].as_u64().unwrap_or(10))
                } else {
                    names.selector(&v["iterator_selector"])
                };
                let at_once = if v["is_parallel"] == true { v["parallel_nums"].as_u64().unwrap_or(4) as u32 } else { 1 };
                Kind::Batch(Batch { flow: inner, list, at_once, var: name.clone(), ..Default::default() })
            }
            "document-extractor" => Kind::File(FileWork {
                file: format!("{{{{{}}}}}", names.selector(&v["variable_selector"])),
                form: "text".into(),
                var: name.clone(),
                ..Default::default()
            }),
            "list-operator" => {
                let mut ops = Vec::new();
                if v["filter_by"]["enabled"] == true {
                    let tests = each(&v["filter_by"]["conditions"]).map(|c| {
                        let key = text(&c["key"]);
                        compare(&if key.is_empty() { "it".into() } else { format!("it.{}", var(&key)) }, &text(&c["comparison_operator"]), &names.value(&c["value"]))
                    });
                    ops.push(Op { what: "filter".into(), expr: tests.collect::<Vec<_>>().join(" and "), ..Default::default() });
                }
                if v["order_by"]["enabled"] == true {
                    ops.push(Op { what: "sort".into(), columns: vec![text(&v["order_by"]["key"])], descending: v["order_by"]["value"] == "desc", ..Default::default() });
                }
                if v["limit"]["enabled"] == true {
                    ops.push(Op { what: "limit".into(), count: text(&v["limit"]["size"]), ..Default::default() });
                }
                let list = d.add(&flow, &title, Kind::Data(openbot_core::model::Data { list: names.selector(&v["variable"]), ops, var: format!("{name}_list") }));
                let parts = d.add(
                    &flow,
                    "Its parts",
                    Kind::Set(SetVars {
                        items: vec![Assign {
                            var: name.clone(),
                            value: format!("={{result: {name}_list, first_record: item({name}_list, 1), last_record: item({name}_list, -1)}}"),
                        }],
                    }),
                );
                d.place(&list, &n["position"]["x"], &n["position"]["y"], shift);
                d.place(&parts, &json!(n["position"]["x"].as_f64().unwrap_or(0.0) + 10.0), &json!(n["position"]["y"].as_f64().unwrap_or(0.0) + 180.0), shift);
                wires.push((list.clone(), "next".into(), parts.clone()));
                placed.insert(id, (list, parts));
                continue;
            }
            "human-input" => {
                d.note(format!("\"{title}\" asked a person. Look at its buttons and who is asked."));
                let ways: Vec<Exit> = each(&v["user_actions"]).map(|a| Exit { id: text(&a["id"]), name: text(&a["title"]), about: String::new() }).collect();
                let usual = Approve::default();
                Kind::Approve(Approve {
                    title: title.clone(),
                    text: names.fill(&text(&v["form_content"])),
                    ways: if ways.is_empty() { usual.ways.clone() } else { ways },
                    var: name.clone(),
                    ..usual
                })
            }
            "answer" => Kind::Message(Message { texts: vec![l10n("en", names.fill(&text(&v["answer"])))], ..Default::default() }),
            "end" | "output" => {
                let outs: Vec<(String, String)> = each(&v["outputs"]).map(|o| (var(&text(&o["variable"])), names.selector(&o["value_selector"]))).collect();
                let value = match &outs[..] {
                    [(_, one)] => format!("={one}"),
                    all => format!("={{{}}}", all.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join(", ")),
                };
                let set = d.add(&flow, "Result", Kind::Set(SetVars { items: vec![Assign { var: "result".into(), value }] }));
                let end = d.add(&flow, &title, Kind::End(End { back: true, ..Default::default() }));
                d.place(&set, &n["position"]["x"], &n["position"]["y"], shift);
                d.place(&end, &json!(n["position"]["x"].as_f64().unwrap_or(0.0) + 290.0), &n["position"]["y"], shift);
                wires.push((set.clone(), "next".into(), end.clone()));
                placed.insert(id, (set, end));
                continue;
            }
            "tool" => {
                let what =
                    format!("the tool \"{}\" of {}", text(if v["tool_label"].is_string() { &v["tool_label"] } else { &v["tool_name"] }), text(&v["provider_name"]));
                let step = d.missing(&flow, &title, &name, &what);
                let values = v["tool_parameters"].as_object().into_iter().flatten().filter(|(_, p)| !p["value"].is_null()).map(|(k, p)| {
                    let value = if p["type"] == "variable" { format!("={}", names.selector(&p["value"])) } else { names.fill(&text(&p["value"])) };
                    Assign { var: var(k), value }
                });
                if let Some(Kind::Tool(t)) = d.bot.nodes.get_mut(&step).map(|n| &mut n.kind) {
                    t.values = values.collect();
                    // Dify's tools give a text or JSON; ours give what the service said.
                    t.save = vec![Assign { var: name.clone(), value: format!("={{text: {name}, json: {name}}}") }];
                }
                d.place(&step, &n["position"]["x"], &n["position"]["y"], shift);
                placed.insert(id, (step.clone(), step));
                continue;
            }
            other => {
                let step = d.missing(&flow, &title, &name, &format!("a step of the kind \"{other}\""));
                d.place(&step, &n["position"]["x"], &n["position"]["y"], shift);
                placed.insert(id, (step.clone(), step));
                continue;
            }
        };
        let step = d.add(&flow, &title, step);
        d.place(&step, &n["position"]["x"], &n["position"]["y"], shift);
        placed.insert(id, (step.clone(), step));
    }
    for e in each(&graph["edges"]) {
        let port = match e["sourceHandle"].as_str().unwrap_or("source") {
            "source" | "success-branch" => "next",
            "fail-branch" | "false" | "__timeout" => "else",
            other => other,
        };
        if let (Some(from), Some(to)) = (placed.get(&text(&e["source"])), placed.get(&text(&e["target"]))) {
            wires.push((from.1.clone(), port.into(), to.0.clone()));
        }
    }
    // The first step of an iteration, as older files name it.
    wires.retain_mut(|w| match w.2.strip_prefix('@') {
        Some(theirs) => placed.get(theirs).map(|p| w.2.clone_from(&p.0)).is_some(),
        None => true,
    });
    spare_answers(d, &mut wires);
    finish_flows(d, &mut wires, &last_step);
    if chat {
        let hello = text(&w["features"]["opening_statement"]);
        let (first, again) = d.talk(&hello);
        let form = ask_inputs(d, &inputs);
        around(d, &mut wires, form, &first, &again);
    } else if d.bot.routines.is_empty() {
        let name = d.bot.name.clone();
        d.bot.routines.insert("form".into(), Routine { title: l10n("en", name.clone()), name, on: true, when: "form".into(), flow: main, ..Default::default() });
    }
    if !models.is_empty() {
        d.note(format!("It used {}. The bot now uses the model chosen in Settings, AI model.", models.into_iter().collect::<Vec<_>>().join(", ")));
    }
    d.connect(wires);
}

/// Where a model's answer was only passed on to be said, the model says it itself, as it is written.
fn spare_answers(d: &mut Draft, wires: &mut Vec<Wire>) {
    let says: Vec<(String, String)> = d
        .bot
        .nodes
        .values()
        .filter_map(|n| match &n.kind {
            Kind::Message(m) if m.texts.len() == 1 && m.image.is_empty() => {
                Some((n.id.clone(), m.texts[0].get("en")?.trim().strip_prefix("{{")?.strip_suffix("}}")?.to_string()))
            }
            _ => None,
        })
        .collect();
    for (id, name) in says {
        let before: Vec<Wire> = wires.iter().filter(|w| w.2 == id).cloned().collect();
        let [(model, port, _)] = &before[..] else { continue };
        let alone = wires.iter().filter(|w| w.0 == *model && w.1 == *port).count() == 1;
        let Some(node) = d.bot.nodes.get_mut(model).filter(|_| alone && port == "next") else { continue };
        match &mut node.kind {
            Kind::Ai(a) if a.var == name && a.results.is_empty() => a.say = true,
            Kind::Agent(a) if a.var == name => a.say = true,
            _ => continue,
        }
        let model = model.clone();
        wires.retain(|w| w.2 != id);
        wires.iter_mut().filter(|w| w.0 == id).for_each(|w| w.0.clone_from(&model));
        d.bot.nodes.remove(&id);
    }
}

/// Leads every loose end of the flows that a list runs through to their result.
fn finish_flows(d: &mut Draft, wires: &mut Vec<Wire>, last: &HashMap<String, String>) {
    for (flow, done) in last {
        let loose: Vec<String> = d
            .bot
            .nodes
            .values()
            .filter(|n| n.flow == *flow && n.id != *done && !matches!(n.kind, Kind::End(_)))
            .filter(|n| !wires.iter().any(|w| w.0 == n.id))
            .map(|n| n.id.clone())
            .collect();
        wires.extend(loose.into_iter().map(|id| (id, "next".to_string(), done.clone())));
    }
}

/// Puts the conversation around what answered one message.
fn around(d: &mut Draft, wires: &mut Vec<Wire>, form: Option<String>, first: &str, again: &str) {
    let begins: Vec<String> = wires.iter().filter(|w| w.0 == "start").map(|w| w.2.clone()).collect();
    wires.retain(|w| w.0 != "start");
    let y = begins.first().and_then(|id| d.bot.nodes.get(id)).map_or(80.0, |n| n.y);
    let row = [("start", 0.0, 0.0), (form.as_deref().unwrap_or(""), 300.0, 0.0), (first, 620.0, 0.0), (again, 620.0, 230.0)];
    for (id, right, down) in row {
        if let Some(n) = d.bot.nodes.get_mut(id) {
            (n.x, n.y) = (80.0 + right, y + down);
        }
    }
    let next = |a: &str, b: &str| (a.to_string(), "next".to_string(), b.to_string());
    for to in &begins {
        wires.extend([next(first, to), next(again, to)]);
    }
    match &form {
        Some(f) => wires.extend([next("start", f), next(f, first)]),
        None => wires.push(next("start", first)),
    }
    // Whatever has nothing after it goes back to listening.
    let own = [first.to_string(), again.to_string(), "start".to_string()];
    let ends: Vec<(String, Vec<String>)> = d
        .bot
        .nodes
        .values()
        .filter(|n| n.flow == MAIN && !own.contains(&n.id) && Some(&n.id) != form.as_ref() && !matches!(n.kind, Kind::End(_)))
        .map(|n| (n.id.clone(), if matches!(n.kind, Kind::Condition(_)) { d.bot.ports(n) } else { vec!["next".into()] }))
        .collect();
    for (id, ports) in ends {
        for p in ports {
            if !wires.iter().any(|w| w.0 == id && w.1 == p) {
                wires.push((id.clone(), p, again.into()));
            }
        }
    }
}

// ---- n8n ---------------------------------------------------------------------------------------------

/// What a node over there passes on, and how it is called here.
#[derive(Clone, Default)]
struct Source {
    name: String,
    /// Its fields are variables of their own, as the answers of a form are.
    loose: bool,
}

struct Nodes<'a> {
    all: HashMap<String, &'a Value>,
    sources: HashMap<String, Source>,
    /// The node before each, by the first line that leads to it.
    before: HashMap<String, String>,
    /// Fields of a trigger that steps use, and which step it was.
    asked: RefCell<BTreeSet<(String, String)>>,
}

const N8N: &str = "n8n-nodes-base.";
const CHAIN: &str = "@n8n/n8n-nodes-langchain.";

fn short(n: &Value) -> String {
    let t = text(&n["type"]);
    t.strip_prefix(N8N).map(String::from).or_else(|| t.strip_prefix(CHAIN).map(|x| format!("ai.{x}"))).unwrap_or(t)
}

/// Nodes that hand on what they were given.
fn passes(kind: &str) -> bool {
    ["if", "switch", "filter", "wait", "noOp", "merge", "stopAndError", "respondToWebhook", "limit", "sort", "removeDuplicates"].contains(&kind)
}

impl Nodes<'_> {
    /// Where the data comes from that a node sees as `$json`.
    fn json(&self, node: &str) -> Source {
        let mut at = node.to_string();
        for _ in 0..100 {
            let Some(before) = self.before.get(&at) else { break };
            if let Some(s) = self.sources.get(before) {
                return s.clone();
            }
            at.clone_from(before);
        }
        Source { name: "event".into(), loose: false }
    }

    /// A formula over there as one here, if everything in it is known here.
    fn formula(&self, node: &str, theirs: &str) -> Option<String> {
        let mut src = theirs.trim().trim_end_matches(';').to_string();
        // `$('Name').item.json` and its older forms.
        let mut marks: Vec<Source> = Vec::new();
        let mut mark = |s: Source| {
            marks.push(s);
            format!("\u{1}{}\u{2}", marks.len() - 1)
        };
        for (open, close) in [("$('", "')"), ("$(\"", "\")"), ("$node[\"", "\"]"), ("$node['", "']"), ("$items(\"", "\")")] {
            while let Some(from) = src.find(open) {
                let len = src[from + open.len()..].find(close)?;
                let name = src[from + open.len()..][..len].to_string();
                let mut at = name.clone();
                let found = loop {
                    if let Some(s) = self.sources.get(&at) {
                        break s.clone();
                    }
                    at = self.before.get(&at)?.clone();
                };
                let m = mark(found);
                src.replace_range(from..from + open.len() + len + close.len(), &m);
            }
        }
        for t in [".item.json", ".first().json", ".last().json", ".itemMatching(0).json", "[0].json", ".all()"] {
            src = src.replace(&format!("\u{2}{t}"), "\u{2}");
        }
        src = src.replace("\u{2}.json", "\u{2}");
        let own = self.json(node);
        for t in ["$input.item.json", "$input.first().json", "$input.last().json", "$input.all()", "$json", "$binary"] {
            while let Some(from) = src.find(t) {
                let m = mark(own.clone());
                src.replace_range(from..from + t.len(), &m);
            }
        }
        for (theirs, ours) in [
            ("$now.toISO()", "stamp()"),
            ("$now.toISODate()", "today()"),
            ("$today.toISODate()", "today()"),
            ("$now", "stamp()"),
            ("$today", "today()"),
            ("$execution.id", "event.run"),
            ("===", "=="),
            ("!==", "!="),
        ] {
            src = src.replace(theirs, ours);
        }
        // Each mark becomes the name, with the first field folded in where fields stand on their own.
        let mut out = String::new();
        let mut rest = src.as_str();
        while let Some(from) = rest.find('\u{1}') {
            out.push_str(&rest[..from]);
            let len = rest[from..].find('\u{2}')?;
            let s = &marks[rest[from + 1..from + len].parse::<usize>().ok()?];
            rest = &rest[from + len + 1..];
            if s.loose {
                let (field, after) = if let Some(r) = rest.strip_prefix("[\"").or_else(|| rest.strip_prefix("['")) {
                    let end = r.find(['"', '\''])?;
                    (r[..end].to_string(), r[end + 1..].strip_prefix(']')?)
                } else {
                    let r = rest.strip_prefix("?.").or_else(|| rest.strip_prefix('.'))?;
                    let end = r.find(|c: char| !expr::is_name_char(c) || c == '.').unwrap_or(r.len());
                    (r[..end].to_string(), &r[end..])
                };
                self.asked.borrow_mut().insert((node.to_string(), field_name(&field)));
                out.push_str(&field_name(&field));
                rest = after;
            } else {
                out.push_str(&s.name);
            }
        }
        out.push_str(rest);
        let mut out = out.replace("?.", ".");
        // A few methods at the end of a value.
        for _ in 0..4 {
            let Some((value, call)) = out
                .trim()
                .strip_suffix(')')
                .and_then(|x| x.rsplit_once('('))
                .and_then(|(head, arg)| head.rsplit_once('.').map(|(v, m)| (v.to_string(), (m.to_string(), arg.trim().to_string()))))
            else {
                break;
            };
            let one = |f: &str| format!("{f}({value})");
            out = match (call.0.as_str(), call.1.as_str()) {
                ("toUpperCase", "") => one("upper"),
                ("toLowerCase", "") => one("lower"),
                ("trim", "") => one("trim"),
                ("toString", "") => one("text"),
                ("first", "") => format!("item({value}, 1)"),
                ("last", "") => format!("item({value}, -1)"),
                ("join", a) => format!("join({value}, {})", if a.is_empty() { "\",\"" } else { a }),
                ("split", a) => format!("split({value}, {a})"),
                ("includes", a) => format!("contains({value}, {a})"),
                ("startsWith", a) => format!("starts({value}, {a})"),
                ("endsWith", a) => format!("ends({value}, {a})"),
                ("toFormat" | "format", a) => format!("format({value}, {a})"),
                ("stringify", a) if value == "JSON" => format!("json({a})"),
                ("parse", a) if value == "JSON" => format!("read_json({a})"),
                _ => break,
            };
        }
        if let Some(value) = out.trim().strip_suffix(".length") {
            out = format!("len({value})");
        }
        expr::parse(&out).ok().map(|_| out.trim().to_string())
    }

    /// A field's text: as it is, or with formulas in it when it starts with `=`.
    fn text(&self, d: &mut Draft, node: &str, v: &Value) -> String {
        let raw = to_text(v);
        let Some(src) = raw.strip_prefix('=') else { return raw };
        let mut out = String::new();
        let mut rest = src;
        while let Some(from) = rest.find("{{") {
            let Some(len) = rest[from..].find("}}") else { break };
            out.push_str(&rest[..from]);
            let theirs = &rest[from + 2..from + len];
            match self.formula(node, theirs) {
                Some(ours) => out.push_str(&format!("{{{{{ours}}}}}")),
                None => {
                    d.note(format!("\"{node}\" has a formula that has to be written again: {}", theirs.trim()));
                    out.push_str(&format!("[{}]", theirs.trim()));
                }
            }
            rest = &rest[from + len + 2..];
        }
        out + rest
    }

    /// The same as a value: a formula where the whole field is one.
    fn value(&self, d: &mut Draft, node: &str, v: &Value) -> String {
        let filled = self.text(d, node, v);
        match filled.trim().strip_prefix("{{").and_then(|x| x.strip_suffix("}}")) {
            Some(one) if !one.contains("{{") && v.as_str().is_some_and(|t| t.starts_with('=')) => format!("={one}"),
            _ => filled,
        }
    }

    /// The same as part of a formula.
    fn part(&self, d: &mut Draft, node: &str, v: &Value) -> String {
        if !v.is_string() {
            return if v.is_null() { "\"\"".into() } else { v.to_string() };
        }
        let t = self.value(d, node, v);
        t.strip_prefix('=').map_or_else(|| quoted(&t), String::from)
    }
}

fn field_name(label: &str) -> String {
    let name = var(&label.trim().to_lowercase()).split('_').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("_");
    if name == "chatinput" {
        "query".into()
    } else {
        name
    }
}

/// One or several tests of an "If", a "Switch" or a "Filter" as a formula. It has had several forms.
fn n8n_tests(d: &mut Draft, nodes: &Nodes, node: &str, c: &Value) -> String {
    let mut tests = Vec::new();
    let and = c["combinator"] != "or" && c["combineOperation"] != "any";
    if let Some(list) = c["conditions"].as_array() {
        for t in list {
            let op = text(&t["operator"]["operation"]);
            tests.push(compare(&nodes.part(d, node, &t["leftValue"]), &op, &nodes.part(d, node, &t["rightValue"])));
        }
    } else {
        for (kind, list) in c.as_object().into_iter().flatten() {
            for t in each(list) {
                let op = t["operation"].as_str().unwrap_or(if kind == "number" { "smaller" } else { "equal" });
                tests.push(compare(&nodes.part(d, node, &t["value1"]), op, &nodes.part(d, node, &t["value2"])));
            }
        }
    }
    if tests.is_empty() {
        "true".into()
    } else {
        tests.join(if and { " and " } else { " or " })
    }
}

/// The questions of a form over there.
fn n8n_fields(v: &Value) -> Vec<Param> {
    each(&v["formFields"]["values"])
        .filter(|f| !["html", "hiddenField"].contains(&text(&f["fieldType"]).as_str()))
        .map(|f| {
            let label = text(if f["fieldLabel"].is_string() { &f["fieldLabel"] } else { &f["fieldName"] });
            let kind = match f["fieldType"].as_str().unwrap_or("text") {
                "textarea" => "long",
                "number" => "number",
                "date" => "date",
                "email" => "email",
                "dropdown" | "radio" => "choice",
                "file" => "file",
                _ => "",
            };
            let options = each(&f["fieldOptions"]["values"]).map(|o| text(&o["option"])).collect();
            Param {
                name: field_name(&label),
                about: label.clone(),
                kind: kind.into(),
                needed: f["requiredField"] == true,
                options,
                label: l10n("en", label),
                ..Default::default()
            }
        })
        .collect()
}

/// When a schedule runs, as one of our automations.
fn n8n_times(d: &mut Draft, r: &mut Routine, v: &Value) {
    let rule = &v["rule"]["interval"][0];
    let n = |k: &str, usual: u64| rule[k].as_u64().unwrap_or(usual);
    let at = format!("{:02}:{:02}", n("triggerAtHour", 0), n("triggerAtMinute", 0));
    if each(&v["rule"]["interval"]).count() > 1 {
        d.note(format!("\"{}\" had more than one rule for its times. The first one was taken.", r.name));
    }
    match rule["field"].as_str().unwrap_or("days") {
        "seconds" => (r.when, r.every) = ("every".into(), 1),
        "minutes" => (r.when, r.every) = ("every".into(), n("minutesInterval", 5) as u32),
        "hours" => (r.when, r.every) = ("every".into(), 60 * n("hoursInterval", 1) as u32),
        "weeks" => {
            // Sunday is 0 there, and Monday is 0 here.
            let days = each(&rule["triggerAtDay"]).filter_map(Value::as_u64).map(|x| ((x + 6) % 7) as u32).collect();
            (r.when, r.at, r.days) = ("time".into(), at, days);
        }
        "months" => (r.when, r.cron) = ("cron".into(), format!("{} {} {} * *", n("triggerAtMinute", 0), n("triggerAtHour", 0), n("triggerAtDayOfMonth", 1))),
        "cronExpression" => {
            // It may begin with seconds, which we don't count.
            let words = text(&rule["expression"]).trim_start_matches('=').to_string();
            let parts: Vec<&str> = words.split_whitespace().collect();
            (r.when, r.cron) = ("cron".into(), if parts.len() == 6 { parts[1..].join(" ") } else { words.clone() });
        }
        _ => (r.when, r.at) = ("time".into(), at),
    }
}

/// Lets code that was written for n8n find its data where it expects it.
fn n8n_code(nodes: &Nodes, node: &str, code: &str) -> String {
    let list: Vec<String> = nodes
        .sources
        .iter()
        .filter(|(k, _)| code.contains(k.as_str()))
        .map(|(k, s)| format!("{}: {}", quoted(k), if s.loose { "vars".into() } else { format!("vars.{}", s.name) }))
        .collect();
    let own = nodes.json(node);
    let given = if own.loose { "vars".to_string() } else { format!("vars.{}", own.name) };
    format!(
        "// What n8n's code expects: $json, $input, items and $('Name').\nconst wrap = (v) => [].concat(v ?? []).map((json) => (json && json.json ? json : {{ json }}));\nconst items = wrap({given}), $json = items[0]?.json ?? {{}};\nconst view = (all) => ({{ all: () => all, first: () => all[0], last: () => all.at(-1), item: all[0] }});\nconst $input = view(items), known = {{ {} }}, $ = (name) => view(wrap(known[name]));\n\nconst out = (() => {{\n{}\n}})();\n\nconst plain = [].concat(out ?? []).map((x) => (x && x.json ? x.json : x));\nreturn plain.length === 1 ? plain[0] : plain;",
        list.join(", "),
        code.trim()
    )
}

pub(super) fn n8n(d: &mut Draft, v: &Value) {
    if !text(&v["name"]).is_empty() {
        d.bot.name = text(&v["name"]);
    }
    // Its steps are drawn smaller than ours, and closer together.
    let wider: Vec<Value> = each(&v["nodes"])
        .cloned()
        .map(|mut n| {
            let grow = |v: &mut Value, by: f64| *v = json!(v.as_f64().unwrap_or(0.0) * by);
            if n["position"].as_array().is_some_and(|p| p.len() == 2) {
                grow(&mut n["position"][0], 1.55);
                grow(&mut n["position"][1], 1.2);
            }
            if n["parameters"]["width"].is_number() {
                grow(&mut n["parameters"]["width"], 1.55);
            }
            if n["parameters"]["height"].is_number() {
                grow(&mut n["parameters"]["height"], 1.2);
            }
            n
        })
        .collect();
    let all: Vec<&Value> = wider.iter().collect();
    let mut nodes = Nodes { all: all.iter().map(|n| (text(&n["name"]), *n)).collect(), sources: HashMap::new(), before: HashMap::new(), asked: RefCell::default() };
    // The lines between steps, and what belongs to an agent or a model step.
    let mut lines: Vec<(String, usize, String)> = Vec::new();
    let mut parts: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for n in &all {
        let name = text(&n["name"]);
        for (kind, outs) in v["connections"][&name].as_object().into_iter().flatten() {
            for (i, out) in each(outs).enumerate() {
                for to in each(out).map(|t| text(&t["node"])).filter(|t| nodes.all.contains_key(t)) {
                    if kind == "main" {
                        nodes.before.entry(to.clone()).or_insert_with(|| name.clone());
                        lines.push((name.clone(), i, to));
                    } else {
                        parts.entry(to).or_default().push((kind.clone(), name.clone()));
                    }
                }
            }
        }
    }
    let begins = |kind: &str| {
        kind.ends_with("Trigger")
            || ["webhook", "cron", "interval", "start", "emailReadImap"].contains(&kind)
            || kind == "ai.chatTrigger"
            || kind == "ai.manualChatTrigger"
            || kind == "ai.mcpTrigger"
    };
    let mut used = BTreeSet::new();
    for n in &all {
        let (name, kind) = (text(&n["name"]), short(n));
        let source = if ["formTrigger", "executeWorkflowTrigger", "ai.chatTrigger", "ai.manualChatTrigger"].contains(&kind.as_str()) {
            Source { name: "event".into(), loose: true }
        } else if kind == "form" {
            Source { name: String::new(), loose: true }
        } else if begins(&kind) {
            Source { name: "event".into(), loose: false }
        } else if passes(&kind) || kind == "stickyNote" {
            continue;
        } else {
            Source { name: unique(&mut used, &name), loose: false }
        };
        nodes.sources.insert(name, source);
    }

    // Everything that a trigger leads to is one flow. Where two triggers share steps, they share the flow.
    let wires: Vec<Wire> = lines.iter().map(|(a, _, b)| (a.clone(), String::new(), b.clone())).collect();
    let mut groups: Vec<(BTreeSet<String>, Vec<String>)> = Vec::new();
    let mut starts: Vec<String> = all.iter().filter(|n| begins(&short(n))).map(|n| text(&n["name"])).collect();
    let led: BTreeSet<String> = wires.iter().map(|w| w.2.clone()).collect();
    // Steps that nothing leads to begin a flow as well.
    let known: BTreeSet<String> = starts.iter().flat_map(|s| reach(&wires, s)).collect();
    let helpers: BTreeSet<&String> = parts.values().flatten().map(|p| &p.1).collect();
    starts.extend(
        all.iter()
            .map(|n| (text(&n["name"]), short(n)))
            .filter(|(n, k)| !known.contains(n) && !led.contains(n) && !helpers.contains(n) && k != "stickyNote")
            .map(|x| x.0),
    );
    for s in starts {
        let mine = reach(&wires, &s);
        match groups.iter_mut().find(|g| g.0.iter().any(|x| mine.contains(x))) {
            Some(g) => {
                g.0.extend(mine);
                g.1.push(s);
            }
            None => groups.push((mine, vec![s])),
        }
    }
    let kinds = |g: &[String]| g.iter().map(|s| short(nodes.all[s])).collect::<Vec<_>>();
    let mut flow_of: HashMap<String, (String, String)> = HashMap::new();
    let mut talks = false;
    for (steps, begins) in &groups {
        let chat = kinds(begins).iter().any(|k| k.contains("hatTrigger")) && !talks;
        let made = if chat {
            talks = true;
            (MAIN.to_string(), "start".to_string())
        } else {
            let first = nodes.all[&begins[0]];
            let title = if groups.len() == 1 || short(first) != "manualTrigger" { d.bot.name.clone() } else { text(&first["name"]) };
            d.flow(&title)
        };
        for s in steps {
            flow_of.insert(s.clone(), made.clone());
        }
    }
    if groups.iter().any(|g| kinds(&g.1).contains(&"executeWorkflowTrigger".into())) {
        for (_, (flow, _)) in flow_of.iter().filter(|(k, _)| nodes.all.get(*k).is_some_and(|n| short(n) == "executeWorkflowTrigger")) {
            if let Some(f) = d.bot.flows.get_mut(flow).filter(|f| f.name == d.bot.name) {
                f.name = format!("{} (sub-workflow)", f.name);
            }
        }
    }

    let mut placed: Placed = HashMap::new();
    let mut ours: Vec<Wire> = Vec::new();
    let mut models = BTreeSet::new();
    let edge = |k: usize, flow: &str| {
        let own = all.iter().filter(|n| flow_of.get(&text(&n["name"])).is_some_and(|f| f.0 == flow));
        own.filter_map(|n| n["position"][k].as_f64()).fold(f64::INFINITY, f64::min) - if flow == MAIN && k == 0 { ROOM } else { 80.0 }
    };
    let shifts: HashMap<String, (f64, f64)> = flow_of.values().map(|f| (f.0.clone(), (edge(0, &f.0), edge(1, &f.0)))).collect();
    for n in &all {
        let (title, kind, p) = (text(&n["name"]), short(n), &n["parameters"]);
        if kind == "stickyNote" {
            // It belongs to the flow whose steps are nearest.
            let at = |v: &Value| (v["position"][0].as_f64().unwrap_or(0.0), v["position"][1].as_f64().unwrap_or(0.0));
            let (x, y) = at(n);
            let near = all.iter().filter_map(|o| Some((flow_of.get(&text(&o["name"]))?, at(o)))).min_by(|a, b| {
                let far = |q: &(f64, f64)| (q.0 - x).powi(2) + (q.1 - y).powi(2);
                far(&a.1).total_cmp(&far(&b.1))
            });
            let (flow, shift) = near.map_or((MAIN.to_string(), (0.0, 0.0)), |(f, _)| (f.0.clone(), shifts[&f.0]));
            let note = Note {
                flow,
                x: x - shift.0,
                y: y - shift.1,
                w: p["width"].as_f64().unwrap_or(240.0),
                h: p["height"].as_f64().unwrap_or(160.0),
                text: text(&p["content"]),
                ..Default::default()
            };
            d.bot.notes.insert(format!("n{}", d.bot.notes.len() + 1), note);
            continue;
        }
        let Some((flow, start)) = flow_of.get(&title).cloned() else { continue };
        let shift = shifts[&flow];
        let name = nodes.sources.get(&title).map(|s| s.name.clone()).unwrap_or_default();
        let near = |k: &str| parts.get(&title).into_iter().flatten().filter(|x| x.0 == k).map(|x| x.1.clone()).collect::<Vec<_>>();
        for m in near("ai_languageModel") {
            let model = &nodes.all[&m]["parameters"]["model"];
            let model = text(if model.is_object() { &model["value"] } else { model });
            models.insert(if model.is_empty() { m } else { model });
        }
        // What the model beside it was set to.
        let set = |names: &[&str]| near("ai_languageModel").iter().find_map(|m| names.iter().find_map(|k| nodes.all[m]["parameters"]["options"][*k].as_f64()));
        let max_tokens = set(&["maxTokens", "maxTokensToSample", "maxOutputTokens", "numPredict"]).unwrap_or(0.0).max(0.0) as u32;
        if begins(&kind) {
            placed.insert(title.clone(), (start.clone(), start.clone()));
            d.place(&start, &n["position"][0], &n["position"][1], shift);
            let mut r = Routine { name: title.clone(), on: true, flow: flow.clone(), ..Default::default() };
            match kind.as_str() {
                "manualTrigger" | "start" | "executeWorkflowTrigger" | "ai.chatTrigger" | "ai.manualChatTrigger" => {
                    if kind == "executeWorkflowTrigger" {
                        let kind = |v: &Value| match v["type"].as_str().unwrap_or("") {
                            "number" => "number",
                            "boolean" => "yesno",
                            "array" => "list",
                            "object" => "any",
                            _ => "",
                        };
                        let wants =
                            each(&p["workflowInputs"]["values"]).map(|f| Param { name: field_name(&text(&f["name"])), kind: kind(f).into(), ..Default::default() });
                        if let Some(f) = d.bot.flows.get_mut(&flow) {
                            // An agent that uses it may have said more about them already.
                            for p in wants {
                                match f.inputs.iter_mut().find(|i| i.name == p.name) {
                                    Some(i) if i.kind.is_empty() => i.kind = p.kind,
                                    Some(_) => {}
                                    None => f.inputs.push(p),
                                }
                            }
                        }
                    }
                    continue;
                }
                "scheduleTrigger" | "cron" | "interval" => n8n_times(d, &mut r, p),
                "webhook" => {
                    (r.when, r.reply) = ("call".into(), p["responseMode"].as_str().is_some_and(|m| m != "onReceived"));
                    r.open = p["authentication"].as_str().is_none_or(|a| a == "none");
                    d.note(format!("\"{title}\" has a new address, shown under Automate. Programs that call it need that one."));
                }
                "formTrigger" => {
                    (r.when, r.open) = ("form".into(), true);
                    (r.title, r.text) = (l10n("en", text(&p["formTitle"])), l10n("en", text(&p["formDescription"])));
                    if let Some(f) = d.bot.flows.get_mut(&flow) {
                        f.inputs = n8n_fields(p);
                    }
                }
                "rssFeedReadTrigger" => (r.when, r.source) = ("feed".into(), text(&p["feedUrl"])),
                "errorTrigger" => r.when = "failed".into(),
                "localFileTrigger" => {
                    (r.when, r.source) = ("folder".into(), text(&p["path"]));
                    d.note(format!("Allow the folder of \"{title}\" under Settings, Safety."));
                }
                "emailReadImap" | "gmailTrigger" | "microsoftOutlookTrigger" => {
                    r.when = "mail".into();
                    d.note(format!("Choose the mailbox of \"{title}\" under Automate. Mailboxes are connected in Settings, Email."));
                }
                _ => {
                    r.when = "call".into();
                    d.note(format!(
                        "\"{title}\" started when a service had news. Let the service call the automation's address, or choose something else under Automate."
                    ));
                }
            }
            d.bot.routines.insert(format!("r{}", d.bot.routines.len() + 1), r);
            continue;
        }
        let head = |list: &Value| each(list).map(|h| (text(&h["name"]), h["value"].clone())).collect::<Vec<_>>();
        // A chat answers with what its last step found.
        let last = !lines.iter().any(|l| l.0 == title);
        let say = flow == MAIN && last;
        let step = match kind.as_str() {
            "set" => {
                let mut fields: Vec<(String, Value)> = head(&p["assignments"]["assignments"]);
                for t in each(&p["fields"]["values"]) {
                    let value = t.as_object().and_then(|m| m.iter().find(|(k, _)| k.ends_with("Value"))).map_or(Value::Null, |x| x.1.clone());
                    fields.push((text(&t["name"]), value));
                }
                for (_, list) in p["values"].as_object().into_iter().flatten() {
                    fields.extend(head(list));
                }
                let own = nodes.json(&title);
                let keep = p["includeOtherFields"] == true || p["include"] == "all";
                let mut all: Vec<String> = if keep && !own.loose { vec![format!("...{}", own.name)] } else { vec![] };
                all.extend(fields.iter().map(|(k, v)| format!("{}: {}", quoted(k), nodes.part(d, &title, v))));
                let value =
                    if p["jsonOutput"].is_string() { format!("=read_json({})", nodes.part(d, &title, &p["jsonOutput"])) } else { format!("={{{}}}", all.join(", ")) };
                Kind::Set(SetVars { items: vec![Assign { var: name.clone(), value }] })
            }
            "if" | "filter" => {
                let expr = n8n_tests(d, &nodes, &title, &p["conditions"]);
                Kind::Condition(Condition { branches: vec![Branch { id: "yes".into(), label: String::new(), expr }] })
            }
            "switch" => {
                let mut branches = Vec::new();
                for (i, r) in each(&p["rules"]["values"]).enumerate() {
                    branches.push(Branch { id: format!("o{i}"), label: text(&r["outputKey"]), expr: n8n_tests(d, &nodes, &title, &r["conditions"]) });
                }
                for r in each(&p["rules"]["rules"]) {
                    let expr = compare(&nodes.part(d, &title, &p["value1"]), r["operation"].as_str().unwrap_or("equal"), &nodes.part(d, &title, &r["value2"]));
                    branches.push(Branch { id: format!("o{}", r["output"].as_u64().unwrap_or(0)), label: String::new(), expr });
                }
                Kind::Condition(Condition { branches })
            }
            "httpRequest" => {
                let mut list = |v: &Value| head(v).into_iter().map(|(k, v)| (k, nodes.text(d, &title, &v))).collect::<Vec<_>>();
                let (query, headers) = (list(&p["queryParameters"]["parameters"]), list(&p["headerParameters"]["parameters"]));
                let body = if p["sendBody"] == true || p["jsonParameters"] == true {
                    let fields = head(&p["bodyParameters"]["parameters"]);
                    if fields.is_empty() {
                        nodes.text(d, &title, if p["jsonBody"].is_null() { &p["body"] } else { &p["jsonBody"] })
                    } else {
                        let all: Map<String, Value> = fields.into_iter().map(|(k, v)| (k, nodes.text(d, &title, &v).into())).collect();
                        serde_json::to_string_pretty(&all).unwrap_or_default()
                    }
                } else {
                    String::new()
                };
                if p["authentication"].is_string() && p["authentication"] != "none" {
                    d.note(format!("\"{title}\" needs a key. Keep it under Settings, Passwords and keys, and add the header that the service wants."));
                }
                let method = p["method"].as_str().or(p["requestMethod"].as_str()).unwrap_or("GET").to_string();
                let url = nodes.text(d, &title, &p["url"]);
                request(&method, url, query, headers, body, &name, "=response")
            }
            "code" | "function" | "functionItem" => {
                let code = to_text(if p["jsCode"].is_string() { &p["jsCode"] } else { &p["functionCode"] });
                let code = if p["language"] == "python" || p["pythonCode"].is_string() {
                    d.note(format!("\"{title}\" is written in Python, which doesn't run here. Its lines are kept as a remark: write them again in JavaScript."));
                    let lines: String = to_text(&p["pythonCode"]).lines().map(|l| format!("// {l}\n")).collect();
                    format!("{lines}\nthrow new Error(\"Write this step again in JavaScript.\");")
                } else {
                    n8n_code(&nodes, &title, &code)
                };
                Kind::Code(Code { code, save: vec![Assign { var: name.clone(), value: "=result".into() }], timeout: 10 })
            }
            "splitInBatches" => Kind::Loop(Loop { list: nodes.json(&title).name, item: name.clone(), ..Default::default() }),
            "splitOut" | "itemLists" => {
                let field = text(if p["fieldToSplitOut"].is_string() { &p["fieldToSplitOut"] } else { &p["fieldToSplit"] });
                Kind::Set(SetVars {
                    items: vec![Assign {
                        var: name.clone(),
                        value: format!("={}{}", nodes.json(&title).name, if field.is_empty() { String::new() } else { format!(".{field}") }),
                    }],
                })
            }
            "sort" | "limit" | "removeDuplicates" => {
                let from = nodes.json(&title).name;
                let first = &p["sortFieldsUi"]["sortField"][0];
                let op = match kind.as_str() {
                    "sort" => Op { what: "sort".into(), columns: vec![text(&first["fieldName"])], descending: first["order"] == "descending", ..Default::default() },
                    "limit" => Op { what: "limit".into(), count: p["maxItems"].as_u64().unwrap_or(1).to_string(), ..Default::default() },
                    _ => Op { what: "unique".into(), ..Default::default() },
                };
                Kind::Data(openbot_core::model::Data { list: from.clone(), ops: vec![op], var: from })
            }
            "aggregate" | "summarize" => {
                let from = nodes.json(&title).name;
                let fields: Vec<String> = each(&p["fieldsToAggregate"]["fieldToAggregate"]).map(|f| text(&f["fieldToAggregate"])).collect();
                let value = if fields.is_empty() {
                    format!("={{data: {from}}}")
                } else {
                    format!("={{{}}}", fields.iter().map(|f| format!("{}: column({from}, {})", quoted(f), quoted(f))).collect::<Vec<_>>().join(", "))
                };
                if kind == "summarize" {
                    d.note(format!("\"{title}\" summed up a list. Use “Work on a list”, Group and count, for it."));
                }
                Kind::Set(SetVars { items: vec![Assign { var: name.clone(), value }] })
            }
            "wait" => {
                let unit = p["unit"].as_str().unwrap_or("hours").to_string();
                let call = p["resume"].as_str().is_some_and(|r| r == "webhook" || r == "form");
                Kind::Pause(Pause { seconds: p["amount"].as_f64().unwrap_or(1.0), unit, call, typing: false, ..Default::default() })
            }
            "noOp" | "merge" => {
                // Nothing happens here, but the line has to go on.
                Kind::Set(SetVars { items: vec![] })
            }
            "executeWorkflow" => {
                d.note(format!("\"{title}\" ran another workflow. Import that one too, and choose its flow in the step."));
                Kind::Flow(Call::default())
            }
            "respondToWebhook" => {
                let body = nodes.value(d, &title, if p["respondWith"] == "redirect" { &p["redirectURL"] } else { &p["responseBody"] });
                let own = nodes.json(&title).name;
                let to = body.clone();
                Kind::Answer(Answer {
                    status: p["options"]["responseCode"].as_u64().unwrap_or(if p["respondWith"] == "redirect" { 302 } else { 200 }) as u32,
                    headers: if p["respondWith"] == "redirect" {
                        vec![Header { name: "Location".into(), value: to.strip_prefix('=').map_or(to.clone(), |x| format!("{{{{{x}}}}}")) }]
                    } else {
                        vec![]
                    },
                    body: if p["respondWith"] == "redirect" || p["respondWith"] == "noData" {
                        String::new()
                    } else if body.is_empty() {
                        format!("={own}")
                    } else {
                        body
                    },
                })
            }
            "emailSend" | "gmail" | "microsoftOutlook" if kind == "emailSend" || p["operation"].is_null() || p["operation"] == "send" => {
                let mut field = |keys: &[&str]| keys.iter().find(|k| p[**k].is_string()).map(|k| nodes.text(d, &title, &p[*k])).unwrap_or_default();
                Kind::Email(Email {
                    to: field(&["toEmail", "sendTo", "toRecipients"]),
                    subject: l10n("en", field(&["subject"])),
                    text: l10n("en", field(&["text", "message", "html", "bodyContent"])),
                    ..Default::default()
                })
            }
            "stopAndError" => Kind::End(End { failed: nodes.text(d, &title, &p["errorMessage"]), ..Default::default() }),
            "form" => {
                let fields = n8n_fields(p);
                if fields.is_empty() {
                    let words = nodes.text(d, &title, if p["completionMessage"].is_string() { &p["completionMessage"] } else { &p["completionTitle"] });
                    Kind::Message(Message { texts: vec![l10n("en", words)], ..Default::default() })
                } else {
                    d.note(format!("\"{title}\" was a further page of a form. Put its questions into the first one, under the flow's “Name and details”."));
                    if let Some(f) = d.bot.flows.get_mut(&flow) {
                        let new: Vec<Param> = fields.into_iter().filter(|x| !f.inputs.iter().any(|i| i.name == x.name)).map(|x| Param { needed: false, ..x }).collect();
                        f.inputs.extend(new);
                    }
                    Kind::Set(SetVars { items: vec![] })
                }
            }
            "readWriteFile" | "extractFromFile" | "spreadsheetFile" => {
                let file = text(if p["fileSelector"].is_string() { &p["fileSelector"] } else { &p["filePath"] });
                Kind::File(FileWork { file: if file.is_empty() { "{{event.file.url}}".into() } else { file }, var: name.clone(), ..Default::default() })
            }
            "postgres" | "mySql" | "microsoftSql" => {
                d.note(format!("Choose the database of \"{title}\" in the step. Databases are connected in Settings, Tools and data."));
                Kind::Sql(Sql { query: nodes.text(d, &title, &p["query"]), var: name.clone(), ..Default::default() })
            }
            "rssFeedRead" => {
                let url = nodes.text(d, &title, &p["url"]);
                request("GET", url, vec![], vec![], String::new(), &name, "=read_feed(response)")
            }
            "html" if p["operation"].as_str().is_some_and(|o| o.starts_with("extract")) => {
                let from = nodes.json(&title).name;
                let from = p["dataPropertyName"].as_str().map_or(from.clone(), |f| if f == "data" { from.clone() } else { format!("{from}.{f}") });
                let fields = each(&p["extractionValues"]["values"]).map(|x| {
                    let all = format!(
                        "select({from}, {}{})",
                        quoted(&text(&x["cssSelector"])),
                        if x["returnValue"] == "html" {
                            ", \"html\"".into()
                        } else if x["returnValue"] == "attribute" {
                            format!(", {}", quoted(&text(&x["attribute"])))
                        } else {
                            String::new()
                        }
                    );
                    format!("{}: {}", quoted(&text(&x["key"])), if x["returnArray"] == true { all } else { format!("item({all}, 1)") })
                });
                Kind::Set(SetVars { items: vec![Assign { var: name.clone(), value: format!("={{{}}}", fields.collect::<Vec<_>>().join(", ")) }] })
            }
            "xml" => Kind::Set(SetVars { items: vec![Assign { var: name.clone(), value: format!("=read_xml({})", nodes.json(&title).name) }] }),
            "googleSheets" if matches!(p["operation"].as_str(), None | Some("read" | "append" | "appendOrUpdate")) => {
                let reads = matches!(p["operation"].as_str(), None | Some("read"));
                let Some(id) = d.ready("google", if reads { "sheet-read" } else { "sheet-add" }) else { continue };
                let mut values = n8n_sheet(d, &nodes, &title, p);
                if !reads {
                    let columns = p["columns"]["value"].as_object().filter(|c| !c.is_empty());
                    let row = match columns {
                        Some(c) => {
                            let cells: Vec<String> = c
                                .values()
                                .map(|v| {
                                    let v = nodes.value(d, &title, v);
                                    v.strip_prefix('=').map_or_else(|| quoted(&v), String::from)
                                })
                                .collect();
                            d.note(format!(
                                "\"{title}\" writes its values from left to right: {}. Check that the columns stand in this order.",
                                c.keys().cloned().collect::<Vec<_>>().join(", ")
                            ));
                            format!("=[{}]", cells.join(", "))
                        }
                        None => format!("=values({})", nodes.json(&title).name),
                    };
                    values.push(Assign { var: "row".into(), value: row });
                }
                d.key(&title, "google");
                Kind::Tool(UseTool { tool: id, values, var: name.clone(), ..Default::default() })
            }
            "slack" | "telegram" | "discord" => {
                let (tool, fields): (&str, &[(&str, &str)]) = match kind.as_str() {
                    "slack" => ("send", &[("channel", "channelId"), ("text", "text")]),
                    "telegram" => ("send", &[("chat_id", "chatId"), ("text", "text")]),
                    _ => ("send", &[("content", "content"), ("text", "content")]),
                };
                match d.ready(&kind, tool) {
                    Some(id) => {
                        let has = |d: &Draft, k: &str| d.bot.tools[&id].schema["properties"][k].is_object();
                        let mut values = Vec::new();
                        for (ours, theirs) in fields {
                            let v = if p[*theirs].is_object() { &p[*theirs]["value"] } else { &p[*theirs] };
                            if has(d, ours) && !v.is_null() {
                                values.push(Assign { var: (*ours).into(), value: nodes.value(d, &title, v) });
                            }
                        }
                        d.key(&title, &kind);
                        Kind::Tool(UseTool { tool: id, values, var: name.clone(), ..Default::default() })
                    }
                    None => {
                        placed.insert(title.clone(), {
                            let s = d.missing(&flow, &title, &name, &format!("n8n's {kind} node"));
                            (s.clone(), s)
                        });
                        continue;
                    }
                }
            }
            "ai.agent" | "ai.conversationalAgent" | "ai.toolsAgent" => {
                let words = |d: &mut Draft, v: &Value| nodes.text(d, &title, v);
                let key = name.clone();
                let mut uses = Vec::new();
                for t in near("ai_tool") {
                    for u in n8n_tool(d, &nodes, &t, &flow_of) {
                        if !uses.iter().any(|x: &Use| x.id == u.id) {
                            uses.push(u);
                        }
                    }
                }
                let memory = near("ai_memory").first().map(|m| nodes.all[m]["parameters"]["contextWindowLength"].as_u64().unwrap_or(5) * 2).unwrap_or(0);
                let mut results = vec![];
                for o in near("ai_outputParser") {
                    results.extend(n8n_results(&nodes, &parts, &o));
                }
                let instructions = words(d, &p["options"]["systemMessage"]);
                let agent = Agent {
                    name: title.clone(),
                    instructions: if instructions.is_empty() { "Help the visitor with what they ask for.".into() } else { instructions },
                    documents: String::new(),
                    style: "text".into(),
                    history: if say { memory.max(12) } else { memory } as u32,
                    rounds: p["options"]["maxIterations"].as_u64().unwrap_or(10) as u32,
                    temperature: set(&["temperature"]).unwrap_or(0.3),
                    max_tokens,
                    uses,
                    results,
                    ..Default::default()
                };
                d.bot.agents.insert(key.clone(), agent);
                let input = words(d, &p["text"]);
                Kind::Agent(Employ {
                    agent: key,
                    input: if input.is_empty() { "{{query}}".into() } else { input },
                    start: "answer".into(),
                    keep_going: false,
                    say,
                    var: name.clone(),
                    ..Default::default()
                })
            }
            k if [
                "ai.chainLlm",
                "ai.openAi",
                "openAi",
                "ai.informationExtractor",
                "ai.textClassifier",
                "ai.sentimentAnalysis",
                "ai.chainSummarization",
                "ai.chainRetrievalQa",
            ]
            .contains(&k) =>
            {
                let mut said = Vec::new();
                for m in each(&p["messages"]["messageValues"]).chain(each(&p["messages"]["values"])) {
                    let own = nodes.text(d, &title, if m["message"].is_string() { &m["message"] } else { &m["content"] });
                    said.push((text(&m["role"]), own));
                }
                let user = said.iter().rposition(|m| k.ends_with("openAi") && (m.0.is_empty() || m.0 == "user")).map(|i| said.remove(i).1);
                let input = Some(nodes.text(d, &title, if p["text"].is_string() { &p["text"] } else { &p["inputText"] }))
                    .filter(|t| !t.is_empty())
                    .or(user)
                    .unwrap_or_else(|| if flow == MAIN { "{{query}}".into() } else { format!("{{{{{}}}}}", nodes.json(&title).name) });
                let mut results = if p["inputSchema"].is_string() { wanted(&serde_json::from_str(&text(&p["inputSchema"])).unwrap_or(Value::Null)) } else { vec![] };
                results.extend(each(&p["attributes"]["attributes"]).map(|a| Param {
                    name: var(&text(&a["name"])),
                    about: text(&a["description"]),
                    needed: a["required"] == true,
                    ..Default::default()
                }));
                for o in near("ai_outputParser") {
                    results.extend(n8n_results(&nodes, &parts, &o));
                }
                let topics: Vec<(String, String)> = each(&p["categories"]["categories"]).map(|c| (text(&c["category"]), text(&c["description"]))).collect();
                let documents = k == "ai.chainRetrievalQa";
                if documents {
                    d.note("The documents aren't in this file. Add them again under Documents.");
                }
                let topics = if k == "ai.sentimentAnalysis" { ["Positive", "Neutral", "Negative"].map(|t| (t.to_string(), String::new())).to_vec() } else { topics };
                if !topics.is_empty() {
                    results = vec![Param {
                        name: "topic".into(),
                        about: "What it is about".into(),
                        kind: "choice".into(),
                        needed: true,
                        options: topics.iter().map(|t| t.0.clone()).collect(),
                        ..Default::default()
                    }];
                    said.push((
                        String::new(),
                        format!(
                            "Say which of these fits the text best. {}",
                            topics.iter().filter(|t| !t.1.is_empty()).map(|t| format!("{}: {}.", t.0, t.1)).collect::<Vec<_>>().join(" ")
                        ),
                    ));
                }
                let instructions = said.into_iter().map(|m| m.1).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n");
                let ai = Kind::Ai(Ai {
                    instructions,
                    input,
                    start: "answer".into(),
                    use_knowledge: documents,
                    say: say && results.is_empty(),
                    history: if flow == MAIN { 8 } else { 0 },
                    max_tokens,
                    results,
                    var: name.clone(),
                    ..Default::default()
                });
                if topics.is_empty() {
                    ai
                } else {
                    let first = d.add(&flow, &title, ai);
                    let branches = topics
                        .iter()
                        .enumerate()
                        .map(|(i, t)| Branch { id: format!("o{i}"), label: t.0.clone(), expr: format!("{name}.topic == {}", quoted(&t.0)) })
                        .collect();
                    let then = d.add(&flow, "By topic", Kind::Condition(Condition { branches }));
                    d.place(&first, &n["position"][0], &n["position"][1], shift);
                    d.place(&then, &json!(n["position"][0].as_f64().unwrap_or(0.0) + 10.0), &json!(n["position"][1].as_f64().unwrap_or(0.0) + 200.0), shift);
                    ours.push((first.clone(), "next".into(), then.clone()));
                    placed.insert(title.clone(), (first, then));
                    continue;
                }
            }
            other => {
                let step = d.missing(&flow, &title, &name, &format!("n8n's node for {}", other.trim_start_matches("ai.")));
                d.place(&step, &n["position"][0], &n["position"][1], shift);
                placed.insert(title.clone(), (step.clone(), step));
                continue;
            }
        };
        let id = d.add(&flow, &title, step);
        d.place(&id, &n["position"][0], &n["position"][1], shift);
        if let Some(node) = d.bot.nodes.get_mut(&id) {
            node.off = n["disabled"] == true;
            node.note = text(&n["notes"]);
            if n["retryOnFail"] == true {
                node.retry =
                    Retry { times: n["maxTries"].as_u64().unwrap_or(3).saturating_sub(1) as u32, wait: n["waitBetweenTries"].as_f64().unwrap_or(1000.0) / 1000.0 };
            }
        }
        placed.insert(title, (id.clone(), id));
    }
    for (from, i, to) in &lines {
        let (Some(a), Some(b)) = (placed.get(from), placed.get(to)) else { continue };
        let n = nodes.all[from];
        let port = match (short(n).as_str(), i) {
            ("if" | "filter", 0) => "yes".to_string(),
            ("if" | "filter", _) => "else".into(),
            ("switch" | "ai.textClassifier" | "ai.sentimentAnalysis", i) => match d.bot.nodes.get(&a.1).map(|x| &x.kind) {
                Some(Kind::Condition(c)) if *i >= c.branches.len() => "else".into(),
                _ => format!("o{i}"),
            },
            // Its two exits have changed places in version 3.
            ("splitInBatches", i) => if (*i == 1) == (n["typeVersion"].as_f64().unwrap_or(1.0) >= 3.0) { "each" } else { "next" }.into(),
            (_, 0) => "next".into(),
            _ => "else".into(),
        };
        ours.push((a.1.clone(), port, b.0.clone()));
    }
    // Steps in which nothing happens are left out.
    let idle: Vec<String> = d.bot.nodes.values().filter(|n| matches!(&n.kind, Kind::Set(s) if s.items.is_empty())).map(|n| n.id.clone()).collect();
    for id in idle {
        let after: Vec<String> = ours.iter().filter(|w| w.0 == id).map(|w| w.2.clone()).collect();
        let before: Vec<Wire> = ours.iter().filter(|w| w.2 == id).cloned().collect();
        ours.retain(|w| w.0 != id && w.2 != id);
        ours.extend(before.iter().flat_map(|b| after.iter().map(|a| (b.0.clone(), b.1.clone(), a.clone()))));
        d.bot.nodes.remove(&id);
    }
    if talks {
        let words = nodes.all.values().find(|n| short(n) == "ai.chatTrigger").map(|n| text(&n["parameters"]["initialMessages"])).unwrap_or_default();
        // A chat that only led to an agent is a conversation with it.
        let first: Vec<&Wire> = ours.iter().filter(|w| w.0 == "start").collect();
        let alone = match &first[..] {
            [w] if !ours.iter().any(|x| x.0 == w.2) => Some(w.2.clone()),
            _ => None,
        };
        match alone.and_then(|id| d.bot.nodes.get_mut(&id)).map(|n| &mut n.kind) {
            Some(Kind::Agent(a)) => {
                (a.keep_going, a.start, a.input) = (true, "auto".into(), "{{last}}".into());
                let (id, lang) = (a.agent.clone(), d.lang());
                if let Some(agent) = d.bot.agents.get_mut(&id) {
                    agent.greeting = l10n(&lang, if words.trim().is_empty() { HELLO } else { words.trim() });
                }
            }
            _ => {
                let (hello, again) = d.talk(&words);
                around(d, &mut ours, None, &hello, &again);
            }
        }
    }
    // Older sub-workflows don't say what they need to be told; it shows in what their steps use.
    for (flow, _) in flow_of.iter().filter(|(k, _)| short(nodes.all[*k]) == "executeWorkflowTrigger").map(|x| x.1) {
        let asked = nodes.asked.borrow();
        let wants = asked.iter().filter(|(n, _)| flow_of.get(n).is_some_and(|f| f.0 == *flow)).map(|x| &x.1);
        if let Some(f) = d.bot.flows.get_mut(flow) {
            for name in wants {
                if !f.inputs.iter().any(|i| i.name == *name) {
                    f.inputs.push(Param { name: name.clone(), needed: true, ..Default::default() });
                }
            }
        }
    }
    // One that is only started by hand can still be run from its automation, or by other programs.
    if d.bot.routines.is_empty() && !talks {
        for (i, (_, begins)) in groups.iter().enumerate() {
            let flow = flow_of[&begins[0]].0.clone();
            d.bot.routines.insert(format!("r{}", i + 1), Routine { name: d.bot.flow_name(&flow).to_string(), when: "call".into(), flow, ..Default::default() });
        }
    }
    // What a flow found last is its result.
    let flows: Vec<String> = d.bot.flows.keys().cloned().collect();
    for flow in flows {
        let ends: BTreeSet<String> = lines
            .iter()
            .map(|l| l.2.clone())
            .chain(lines.iter().map(|l| l.0.clone()))
            .filter(|n| flow_of.get(n).is_some_and(|f| f.0 == flow) && !lines.iter().any(|l| l.0 == *n))
            .collect();
        let found: Vec<String> = ends.iter().filter_map(|n| nodes.sources.get(n)).filter(|s| !s.loose && s.name != "event").map(|s| s.name.clone()).collect();
        if let (Some(f), [one]) = (d.bot.flows.get_mut(&flow), &found[..]) {
            f.output.clone_from(one);
        }
    }
    if all.len() > 1 {
        d.note("n8n runs a step once for every item it is given. Here a list stays together: “For each” and “Several at once” go through it, and “Work on a list” changes it.");
    }
    if !models.is_empty() {
        d.note(format!("It used {}. The bot now uses the model chosen in Settings, AI model.", models.into_iter().collect::<Vec<_>>().join(", ")));
    }
    d.connect(ours);
}

/// What an agent's answer had to look like.
fn n8n_results(nodes: &Nodes, parts: &HashMap<String, Vec<(String, String)>>, parser: &str) -> Vec<Param> {
    let p = &nodes.all[parser]["parameters"];
    let schema = [&p["inputSchema"], &p["jsonSchema"], &p["jsonSchemaExample"]].into_iter().find_map(|s| serde_json::from_str::<Value>(s.as_str()?).ok());
    match schema {
        Some(s) => wanted(&s),
        // One parser may stand behind another.
        None => parts.get(parser).into_iter().flatten().filter(|x| x.0 == "ai_outputParser").flat_map(|x| n8n_results(nodes, parts, &x.1)).collect(),
    }
}

/// Which cells of which spreadsheet a Google Sheets node works with.
fn n8n_sheet(d: &mut Draft, nodes: &Nodes, title: &str, p: &Value) -> Vec<Assign> {
    let part = |v: &Value| if v.is_object() { (text(&v["mode"]), v["value"].clone()) } else { (String::new(), v.clone()) };
    let (_, file) = part(&p["documentId"]);
    let mut sheet = nodes.value(d, title, &file);
    // n8n takes the whole address as well.
    let id = r"/d/([A-Za-z0-9_-]+)";
    if let Some(f) = sheet.strip_prefix('=') {
        sheet = format!("=extract({f}, {}) || {f}", quoted(id));
    } else if let Some(found) = expr::regex(id).ok().and_then(|r| r.captures(&sheet).map(|c| c[1].to_string())) {
        sheet = found;
    }
    let (mode, page) = part(&p["sheetName"]);
    let named = p["sheetName"]["cachedResultName"].as_str().map(String::from).or_else(|| {
        let v = nodes.value(d, title, &page);
        (mode == "name" || (mode != "url" && !v.is_empty() && !v.starts_with("gid=") && v.parse::<f64>().is_err())).then_some(v)
    });
    let range = named.unwrap_or_else(|| {
        d.note(format!("Check which page of the spreadsheet \"{title}\" works with: it is written as a name, such as Sheet1."));
        "Sheet1".into()
    });
    vec![Assign { var: "sheet".into(), value: sheet }, Assign { var: "range".into(), value: range }]
}

fn n8n_tool(d: &mut Draft, nodes: &Nodes, node: &str, flow_of: &HashMap<String, (String, String)>) -> Vec<Use> {
    let n = nodes.all[node];
    let p = &n["parameters"];
    // An "=" in front only says that it may hold expressions.
    let about = text(if p["toolDescription"].is_string() { &p["toolDescription"] } else { &p["description"] }).trim_start_matches('=').to_string();
    let own = |id: String| Use { id, ..Default::default() };
    let key = var(&node.to_lowercase());
    match short(n).as_str() {
        "ai.toolWikipedia" => ["search", "read"].iter().filter_map(|t| d.ready("wikipedia", t)).map(|id| own(format!("tool:{id}"))).collect(),
        "ai.toolCode" => {
            let code = format!("const query = input.query;\n{}", to_text(&p["jsCode"]));
            let schema = json!({ "type": "object", "properties": { "query": { "type": "string", "description": "What to work on" } }, "required": ["query"] });
            d.bot.tools.insert(key.clone(), Tool { name: node.into(), about, kind: "code".into(), schema, code, ..Default::default() });
            vec![own(format!("tool:{key}"))]
        }
        "ai.toolHttpRequest" | "httpRequestTool" => {
            // `{name}` in the address, and `$fromAI('name', 'what it is')`, are for the model to fill in.
            let mut props = Map::new();
            let mut fill = |raw: &Value| -> String {
                let mut t = to_text(raw).trim_start_matches('=').to_string();
                while let Some(from) = t.to_lowercase().find("$fromai(") {
                    let Some(len) = t[from..].find(')') else { break };
                    let args: Vec<String> = t[from + 8..from + len].split(',').map(|a| a.trim().trim_matches(['\'', '"', '`']).to_string()).collect();
                    let name = var(args.first().map_or("value", String::as_str));
                    props.insert(name.clone(), json!({ "type": args.get(2).filter(|k| ["number", "boolean"].contains(&k.as_str())).map_or("string", String::as_str), "description": args.get(1).cloned().unwrap_or_default() }));
                    // The braces around it stay.
                    t.replace_range(from..from + len + 1, &format!("input.{name}"));
                }
                let mut out = String::new();
                let mut rest = t.as_str();
                while let Some(from) = rest.find('{') {
                    out.push_str(&rest[..from]);
                    let name = rest[from + 1..].split('}').next().unwrap_or("");
                    if rest[from..].starts_with("{{") {
                        let len = rest[from..].find("}}").map_or(rest.len() - from, |x| x + 2);
                        out.push_str(&rest[from..from + len]);
                        rest = &rest[from + len..];
                    } else if !name.is_empty() && name.chars().all(expr::is_name_char) && rest[from + 1..].contains('}') {
                        props.entry(var(name)).or_insert_with(|| json!({ "type": "string" }));
                        out.push_str(&format!("{{{{input.{}}}}}", var(name)));
                        rest = &rest[from + 2 + name.len()..];
                    } else {
                        out.push('{');
                        rest = &rest[from + 1..];
                    }
                }
                out + rest
            };
            let url = fill(&p["url"]);
            let query = each(&p["parametersQuery"]["values"]).chain(each(&p["queryParameters"]["parameters"])).map(|q| {
                let name = text(&q["name"]);
                (name.clone(), if q["value"].is_string() { fill(&q["value"]) } else { fill(&json!(format!("{{{}}}", var(&name)))) })
            });
            let query: Vec<Header> = query.map(|(name, value)| Header { name, value }).collect();
            for x in each(&p["placeholderDefinitions"]["values"]) {
                let kind = if ["number", "boolean"].contains(&text(&x["type"]).as_str()) { text(&x["type"]) } else { "string".into() };
                props.insert(var(&text(&x["name"])), json!({ "type": kind, "description": text(&x["description"]) }));
            }
            let needed: Vec<String> = props.keys().cloned().collect();
            let schema = json!({ "type": "object", "properties": props, "required": needed });
            let method = p["method"].as_str().unwrap_or("GET").to_string();
            d.bot.tools.insert(key.clone(), Tool { name: node.into(), about, method, url, query, schema, ..Default::default() });
            vec![own(format!("tool:{key}"))]
        }
        "ai.toolWorkflow" => {
            // Often it is a flow in the same file.
            let same = to_text(&p["workflowId"]).contains("$workflow.id");
            let inside = flow_of.iter().find(|(k, _)| short(nodes.all[*k]) == "executeWorkflowTrigger").map(|x| x.1 .0.clone()).filter(|_| same);
            match inside {
                Some(flow) => {
                    if let Some(f) = d.bot.flows.get_mut(&flow) {
                        let told = each(&p["fields"]["values"]).map(|x| (text(&x["name"]), text(&x["stringValue"])));
                        let told = told.chain(p["workflowInputs"]["value"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), to_text(v))));
                        let told = told.map(|(k, v)| (field_name(&k), v)).filter(|(_, v)| !v.trim().is_empty());
                        // What was worked out from the chat is for the agent to fill in now.
                        let (worked_out, fixed): (Vec<_>, Vec<_>) = told.partition(|(_, v)| v.starts_with('=') || v.contains("{{"));
                        for (name, value) in worked_out {
                            let words = |t: &str| t.split(',').nth(1).map(|a| a.trim_matches([' ', '\'', '"', '`']).to_string());
                            let about = match value.split_once("$fromAI(") {
                                Some((_, args)) => args.split(')').next().and_then(words).unwrap_or_default(),
                                None if value.contains("chatInput") => "What the visitor said, word for word".into(),
                                None => String::new(),
                            };
                            match f.inputs.iter_mut().find(|i| i.name == name) {
                                Some(i) if !i.about.is_empty() => {}
                                Some(i) => i.about = about,
                                None => f.inputs.push(Param { name, about, needed: true, ..Default::default() }),
                            }
                        }
                        // Several tools may run it, each with values of its own; the agent chooses among those.
                        let what = if fixed.is_empty() {
                            about
                        } else {
                            format!("With {}: {about}", fixed.iter().map(|(k, v)| format!("{k} \"{v}\"")).collect::<Vec<_>>().join(" and "))
                        };
                        f.about = [f.about.trim(), what.trim()].iter().filter(|t| !t.is_empty()).copied().collect::<Vec<_>>().join("\n");
                        for (name, value) in fixed {
                            match f.inputs.iter_mut().find(|i| i.name == name) {
                                Some(i) if i.options.contains(&value) => {}
                                Some(i) => i.options.push(value),
                                None => f.inputs.push(Param { name, kind: "choice".into(), needed: true, options: vec![value], ..Default::default() }),
                            }
                        }
                    }
                    vec![own(format!("flow:{flow}"))]
                }
                None => {
                    d.note(format!("The agent's tool \"{node}\" ran another workflow. Import that one too, and allow its flow on the agent's page."));
                    vec![]
                }
            }
        }
        "ai.toolCalculator" => vec![],
        kind @ ("googleSheetsTool" | "gmailTool" | "googleCalendarTool" | "microsoftOutlookTool" | "slackTool" | "telegramTool" | "discordTool") => {
            let op = p["operation"].as_str().unwrap_or("");
            let (service, tools): (&str, &[&str]) = match (kind, op) {
                ("googleSheetsTool", "append" | "appendOrUpdate") => ("google", &["sheet-add"]),
                ("googleSheetsTool", _) => ("google", &["sheet-read"]),
                ("gmailTool", "getAll" | "get") => ("google", &["mail-find", "mail-read"]),
                ("gmailTool", _) => ("google", &["mail-send"]),
                ("googleCalendarTool", "getAll" | "get") => ("google", &["events"]),
                ("googleCalendarTool", _) => ("google", &["event-add"]),
                ("microsoftOutlookTool", _) => ("microsoft", &["mail-send"]),
                _ => (kind.trim_end_matches("Tool"), &["send"]),
            };
            let place = if kind == "googleSheetsTool" { n8n_sheet(d, nodes, node, p) } else { vec![] };
            let mut out = Vec::new();
            for t in tools {
                let Some(id) = d.ready(service, t) else { continue };
                // Which spreadsheet it is belongs to this tool alone.
                let id = if place.is_empty() {
                    id
                } else {
                    let tool = Tool {
                        name: node.into(),
                        about: if about.is_empty() { d.bot.tools[&id].about.clone() } else { about.clone() },
                        fixed: place.clone(),
                        ..d.bot.tools[&id].clone()
                    };
                    if !d.used(&id) {
                        d.bot.tools.remove(&id);
                    }
                    d.bot.tools.insert(key.clone(), tool);
                    key.clone()
                };
                out.push(own(format!("tool:{id}")));
            }
            d.key(node, service);
            out
        }
        "ai.mcpClientTool" => {
            d.note(format!("The agent's tool \"{node}\" is an MCP server. Connect it in Settings, Tools and data, and add its tools under Tools."));
            vec![]
        }
        other => {
            d.note(format!(
                "The agent's tool \"{node}\" used n8n's {}. Add a tool for it under Tools, and allow it on the agent's page.",
                other.trim_start_matches("ai.")
            ));
            vec![]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn side_by_side_becomes_one_after_the_other() {
        let mut d = Draft::new("x");
        let ids: Vec<String> = (0..5).map(|i| d.say(MAIN, &format!("n{i}"), vec![l10n("en", "x")])).collect();
        let w = |a: usize, b: usize| (ids[a].clone(), "next".to_string(), ids[b].clone());
        // 0 leads to 1 and 2 at once; 1 leads to 3, and 4 follows both.
        d.connect(vec![w(0, 1), w(0, 2), w(1, 3), w(3, 4), w(2, 4)]);
        let order = std::iter::successors(Some(ids[0].as_str()), |at| d.bot.next(at, "next")).map(|id| d.bot.nodes[id].title.clone()).collect::<Vec<_>>();
        assert_eq!(order, ["n0", "n1", "n3", "n2", "n4"]);
    }

    #[test]
    fn google_nodes_of_n8n() {
        let link = "https://docs.google.com/spreadsheets/d/1AbC_d-9/edit#gid=0";
        let page = json!({ "__rl": true, "mode": "list", "value": 7, "cachedResultName": "Visits" });
        let node = |name: &str, kind: &str, parameters: Value| json!({ "id": name, "name": name, "type": kind, "typeVersion": 4.5, "position": [0, 0], "parameters": parameters });
        let v = json!({ "name": "Sheets", "nodes": [
            node("Start", "n8n-nodes-base.manualTrigger", json!({})),
            node("Read", "n8n-nodes-base.googleSheets", json!({ "documentId": { "__rl": true, "mode": "url", "value": link }, "sheetName": page })),
            node("Add", "n8n-nodes-base.googleSheets", json!({ "operation": "append", "documentId": { "__rl": true, "mode": "id", "value": "={{ $json.file }}" }, "sheetName": { "__rl": true, "mode": "list", "value": "gid=0" },
                "columns": { "mappingMode": "defineBelow", "value": { "Name": "={{ $json.name }}", "Kind": "school" } } })),
            node("Helper", "@n8n/n8n-nodes-langchain.agent", json!({ "text": "={{ $json.q }}" })),
            node("Look up", "n8n-nodes-base.googleSheetsTool", json!({ "documentId": { "__rl": true, "mode": "id", "value": "1AbC" }, "sheetName": page })),
            node("Mail", "n8n-nodes-base.gmailTool", json!({ "sendTo": "={{ $fromAI('to') }}" })),
        ], "connections": {
            "Start": { "main": [[{ "node": "Read", "type": "main", "index": 0 }]] }, "Read": { "main": [[{ "node": "Add", "type": "main", "index": 0 }]] }, "Add": { "main": [[{ "node": "Helper", "type": "main", "index": 0 }]] },
            "Look up": { "ai_tool": [[{ "node": "Helper", "type": "ai_tool", "index": 0 }]] }, "Mail": { "ai_tool": [[{ "node": "Helper", "type": "ai_tool", "index": 0 }]] },
        } });
        let mut d = Draft::new("x");
        n8n(&mut d, &v);
        let step = |title: &str| {
            let n = d.bot.nodes.values().find(|n| n.title == title).unwrap();
            let Kind::Tool(t) = &n.kind else { panic!("{title}") };
            (t.tool.clone(), t.values.iter().map(|a| format!("{} {}", a.var, a.value)).collect::<Vec<_>>())
        };
        assert_eq!(step("Read"), ("google_sheet-read".into(), vec!["sheet 1AbC_d-9".into(), "range Visits".into()]));
        let (tool, values) = step("Add");
        assert_eq!((tool.as_str(), values[1].as_str(), values[2].as_str()), ("google_sheet-add", "range Sheet1", "row =[read.name, \"school\"]"));
        assert!(values[0].starts_with("sheet =extract(read.file, "), "{values:?}");
        let uses: Vec<&str> = d.bot.agents.values().next().unwrap().uses.iter().map(|u| u.id.as_str()).collect();
        assert_eq!(uses, ["tool:look_up", "tool:google_mail-send"]);
        assert_eq!(d.bot.tools["look_up"].fixed.iter().map(|f| f.value.as_str()).collect::<Vec<_>>(), ["1AbC", "Visits"]);
        assert_eq!(d.notes.iter().filter(|n| n.contains("sign-in to Google")).count(), 4, "{:#?}", d.notes);
        assert!(d.notes.iter().any(|n| n.contains("Name, Kind")) && d.notes.iter().any(|n| n.contains("which page")));
    }

    #[test]
    fn a_chat_of_n8n_with_a_workflow_as_tool() {
        let node =
            |name: &str, kind: &str, parameters: Value| json!({ "id": name, "name": name, "type": kind, "typeVersion": 1, "position": [0, 0], "parameters": parameters });
        let v = json!({ "name": "Desk", "nodes": [
            node("Chat", "@n8n/n8n-nodes-langchain.chatTrigger", json!({ "initialMessages": "Namaste!\n" })),
            node("Helper", "@n8n/n8n-nodes-langchain.agent", json!({})),
            node("Ask", "@n8n/n8n-nodes-langchain.toolWorkflow", json!({ "description": "=Asks a person", "workflowId": "={{ $workflow.id }}", "fields": { "values": [
                { "name": "question", "stringValue": "={{ $('Chat').item.json.chatInput }}" }, { "name": "day", "stringValue": "={{ $fromAI('day', 'Which day it is about') }}" }, { "name": "team", "stringValue": "tickets" },
            ] } })),
            node("Called", "n8n-nodes-base.executeWorkflowTrigger", json!({})),
            node("Send", "n8n-nodes-base.httpRequest", json!({ "url": "=https://example.org/{{ $json.question }}" })),
        ], "connections": {
            "Chat": { "main": [[{ "node": "Helper", "type": "main", "index": 0 }]] }, "Ask": { "ai_tool": [[{ "node": "Helper", "type": "ai_tool", "index": 0 }]] }, "Called": { "main": [[{ "node": "Send", "type": "main", "index": 0 }]] },
        } });
        let mut d = Draft::new("x");
        n8n(&mut d, &v);
        assert_eq!(d.bot.agents.values().next().unwrap().greeting["en"], "Namaste!");
        let flow = d.bot.flows.values().next().unwrap();
        let inputs: Vec<String> = flow.inputs.iter().map(|i| format!("{}: {} {:?}", i.name, i.about, i.options)).collect();
        assert_eq!(inputs, ["question: What the visitor said, word for word []", "day: Which day it is about []", "team:  [\"tickets\"]"]);
        assert_eq!(flow.about, "With team \"tickets\": Asks a person");
    }

    #[test]
    fn templates_of_dify() {
        let known = || HashMap::from([("rows".to_string(), "llm.items".to_string()), ("name".into(), "email".into())]);
        let ours = |t: &str| jinja(t, known());
        assert_eq!(ours("Dear {{ name }}, {{ rows | join(\", \") | upper }}!").as_deref(), Some("Dear {{email}}, {{upper(join(llm.items, \", \"))}}!"));
        let list = ours("{% for r in rows %}{{ loop.index }}. {{ r.title }}\n{% endfor %}{% if name %}yes{% else %}no{% endif %}").unwrap();
        let vars = json!({ "llm": { "items": [{ "title": "Dome" }, { "title": "3D" }] }, "email": "a@b" });
        let scope = expr::Scope { vars: vars.as_object().unwrap(), extra: vec![], clock: Default::default() };
        assert_eq!(openbot_core::template::render(&list, &scope), "1. Dome\n2. 3D\nyes");
        assert_eq!((ours("{{ rows | groupby('x') }}"), ours("{% macro x() %}"), ours("plain { text }").as_deref()), (None, None, Some("plain { text }")));
    }

    #[test]
    fn formulas_of_n8n() {
        let set = json!({ "name": "Edit Fields", "type": "n8n-nodes-base.set" });
        let form = json!({ "name": "On form submission", "type": "n8n-nodes-base.formTrigger" });
        let nodes = Nodes {
            all: HashMap::from([("Edit Fields".to_string(), &set), ("On form submission".to_string(), &form)]),
            sources: HashMap::from([
                ("Edit Fields".into(), Source { name: "edit_fields".into(), loose: false }),
                ("On form submission".into(), Source { name: "event".into(), loose: true }),
            ]),
            before: HashMap::from([("Edit Fields".into(), "On form submission".into()), ("If".into(), "Edit Fields".into()), ("Then".into(), "If".into())]),
            asked: RefCell::default(),
        };
        let ours = |node: &str, t: &str| nodes.formula(node, t);
        assert_eq!(ours("Then", " $json.name ").as_deref(), Some("edit_fields.name"));
        assert_eq!(ours("Edit Fields", "$json['Your name']").as_deref(), Some("your_name"));
        assert_eq!(ours("Then", "$('On form submission').item.json['Your name'].toUpperCase()").as_deref(), Some("upper(your_name)"));
        assert_eq!(ours("Then", "$node[\"Edit Fields\"].json.tags.join(', ')").as_deref(), Some("join(edit_fields.tags, ', ')"));
        assert_eq!(ours("Then", "$json.a === 1 ? 'x' : 'y'").as_deref(), Some("edit_fields.a == 1 ? 'x' : 'y'"));
        assert_eq!(ours("Then", "JSON.stringify($json)").as_deref(), Some("json(edit_fields)"));
        assert_eq!(ours("Then", "$json.list.map(x => x.id)"), None);
    }
}
