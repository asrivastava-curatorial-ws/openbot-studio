//! Work that goes on without a visitor, and the steps made for it: lists, files, databases, several flows at
//! once, colleagues who decide, and answers to other programs.

use super::*;
use crate::data;
use crate::schema;
use crate::template::url_escape;

/// In [`Session::field`]: a colleague has to decide.
pub(super) const DECIDE: &str = "#decide";

/// What a colleague has decided: the way out, who it was, a remark, and what they filled in.
pub(super) struct Ruling<'r> {
    pub way: &'r str,
    pub by: &'r str,
    pub note: &'r str,
    pub values: &'r Value,
}

/// One flow to run by itself, with the variables it begins with.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Job {
    pub flow: String,
    pub vars: Map<String, Value>,
}

impl<'a> Engine<'a> {
    /// Nobody is there to answer: this was started by the clock or by another program.
    pub(super) fn unattended(&self, s: &Session) -> bool {
        s.run.is_some()
    }

    /// What a model has to work on. When a step says nothing about it, that is what the visitor wrote last,
    /// or whatever started the run.
    pub(super) fn told(&self, s: &Session, src: &str) -> String {
        let text = render(src, &self.scope(s));
        match text.trim().is_empty() {
            true if self.unattended(s) => s.vars.get("event").map(to_text).unwrap_or_default(),
            true => s.last.clone(),
            false => text,
        }
    }

    /// Runs one flow by itself, from its first step to its last.
    pub(super) fn launch(&self, s: &mut Session, flow: &str, data: Value, values: Map<String, Value>, out: &mut Vec<Event>) -> Flow {
        self.begin(s, out);
        s.run = Some(flow.into());
        s.history.clear();
        s.last.clear();
        (s.error, s.failed) = (String::new(), String::new());
        if !data.is_null() {
            s.vars.insert("event".into(), data);
        }
        for (k, v) in values {
            self.assign(s, &k, v, out);
        }
        let Some((start, _)) = self.bot.start_of(flow) else {
            return self.fail(s, "", &format!("there is no flow \"{flow}\""), out);
        };
        s.at = Some(start.into());
        out.push(Event::Step { node: start.into(), from: String::new(), port: String::new() });
        Flow::Exit("next")
    }

    /// Checks what a flow is told against what it asks for.
    pub fn inputs(&self, flow: &str, given: &Value) -> Result<Map<String, Value>, String> {
        let Some(info) = self.bot.flows.get(flow) else { return Ok(given.as_object().cloned().unwrap_or_default()) };
        // Programs may send anything where the author didn't say what it has to be.
        let asked: Vec<Param> = info
            .inputs
            .iter()
            .filter(|i| !i.name.trim().is_empty())
            .map(|i| match i.kind.as_str() {
                "" => Param { kind: "any".into(), ..i.clone() },
                "list" => Param { options: vec![], ..i.clone() },
                _ => i.clone(),
            })
            .collect();
        let rule = schema::plain(&asked);
        let known: Map<String, Value> = given
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| info.inputs.iter().any(|i| i.name.trim() == k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let mut found = schema::settle(&rule, &known.into())?.as_object().cloned().unwrap_or_default();
        // What it was not told is empty, instead of an old value.
        info.inputs.iter().filter(|i| !i.name.trim().is_empty()).for_each(|i| {
            found.entry(i.name.trim()).or_insert(Value::Null);
        });
        Ok(found)
    }

    /// What a run has to show for itself: the flow's result, or what it said.
    pub fn output(&self, s: &Session) -> Value {
        let named = s.run.as_ref().and_then(|f| self.bot.flows.get(f)).map(|f| f.output.trim()).filter(|o| !o.is_empty());
        if let Some(v) = named.and_then(|o| get_var(s, o)) {
            return v.clone();
        }
        if let Some(v) = get_var(s, "result").filter(|_| named.is_none()) {
            return v.clone();
        }
        let said: Vec<&str> = s.history.iter().filter(|t| t.role == "assistant").map(|t| t.text.as_str()).collect();
        if said.is_empty() || named.is_some() {
            Value::Null
        } else {
            said.join("\n").into()
        }
    }

    /// Ends a run that can't go on.
    pub(super) fn fail(&self, s: &mut Session, node: &str, why: &str, out: &mut Vec<Event>) -> Flow {
        s.failed = if why.trim().is_empty() { "it failed".into() } else { why.trim().into() };
        s.error.clone_from(&s.failed);
        out.push(Event::Failed { node: node.into(), why: s.failed.clone() });
        self.end(s, out);
        Flow::Pause
    }

    // ---- Steps ---------------------------------------------------------------------------------

    pub(super) fn work_on(&self, s: &mut Session, node: &'a Node, d: &Data, out: &mut Vec<Event>) -> Flow {
        let scope = self.trusted(s);
        let done = eval_str(d.list.trim().trim_start_matches('='), &scope).and_then(|v| data::work(list(&v), &d.ops, &scope));
        match done {
            Ok(rows) => {
                out.push(trace(&node.id, &format!("{} left in the list", rows.len())));
                self.assign(s, &d.var, rows.into(), out);
                Flow::Exit("next")
            }
            Err(e) => Flow::Broke(e),
        }
    }

    pub(super) fn send_off(&self, s: &mut Session, node: &'a Node, b: &Batch, out: &mut Vec<Event>) -> Flow {
        if s.stack.len() >= MAX_DEPTH || s.vars.get("#deep").and_then(to_num).unwrap_or(0.0) >= 5.0 {
            return Flow::Broke("too many flows inside each other".into());
        }
        let mut base = s.vars.clone();
        base.insert("#deep".into(), num(s.vars.get("#deep").and_then(to_num).unwrap_or(0.0) + 1.0));
        let mut jobs = Vec::new();
        if b.what == "all" {
            for flow in b.flows.iter().filter(|f| self.bot.start_of(f).is_some()) {
                jobs.push(Job { flow: flow.clone(), vars: base.clone() });
            }
        } else {
            if self.bot.start_of(&b.flow).is_none() {
                return Flow::Broke(gone(&b.flow, "flow"));
            }
            let items = match eval_str(b.list.trim().trim_start_matches('='), &self.scope(s)) {
                Ok(v) => list(&v),
                Err(e) => return Flow::Broke(e),
            };
            if items.len() > 10_000 {
                return Flow::Broke(format!("{} entries are too many for one step; 10,000 is the most", items.len()));
            }
            for (i, it) in items.into_iter().enumerate() {
                let mut vars = base.clone();
                if !b.item.trim().is_empty() {
                    vars.insert(b.item.trim().into(), it.clone());
                }
                vars.insert("i".into(), (i + 1).into());
                jobs.push(Job { flow: b.flow.clone(), vars });
            }
        }
        for job in &mut jobs {
            let vars = std::mem::take(&mut job.vars);
            let scope = Scope { vars: &vars, extra: self.scope(s).extra, clock: self.clock };
            let given: Result<Vec<(String, Value)>, String> =
                b.values.iter().filter(|v| !v.var.trim().is_empty()).map(|v| Ok((v.var.trim().to_string(), value(&v.value, &scope)?))).collect();
            match given {
                Ok(more) => {
                    job.vars = vars;
                    job.vars.extend(more);
                }
                Err(e) => return Flow::Broke(e),
            }
        }
        if jobs.is_empty() {
            out.push(trace(&node.id, "there was nothing to do"));
            self.assign(s, &b.var, json!([]), out);
            return Flow::Exit("next");
        }
        out.push(trace(&node.id, &format!("runs {} {}", jobs.len(), if jobs.len() == 1 { "flow" } else { "flows" })));
        Flow::Run(Effect::Flows { jobs, at_once: b.at_once.clamp(1, 32) }, Stage::Flows)
    }

    /// Several flows have come to their end: each has a value, or an error.
    pub(super) fn came_back(&self, s: &mut Session, node: &'a Node, b: &Batch, results: &Value, out: &mut Vec<Event>) -> Flow {
        let results = list(results);
        let wrong: Vec<String> = results.iter().filter(|r| !truthy(&r["ok"])).map(|r| to_text(&r["error"])).collect();
        let mut values = results.iter().map(|r| r["value"].clone());
        let all: Value = if b.what == "all" {
            let flows = b.flows.iter().filter(|f| self.bot.start_of(f).is_some());
            let name = |id: &String| {
                let info = self.bot.flows.get(id);
                let output = info.map(|f| f.output.trim()).unwrap_or("");
                if output.is_empty() {
                    self.bot.flow_name(id).to_string()
                } else {
                    output.into()
                }
            };
            Value::Object(flows.map(name).zip(values.by_ref()).collect())
        } else {
            values.collect()
        };
        self.assign(s, &b.var, all, out);
        if wrong.is_empty() {
            out.push(trace(&node.id, "all done"));
            return Flow::Exit("next");
        }
        Flow::Broke(format!("{} of {} failed: {}", wrong.len(), results.len(), clip(&wrong[0], 300)))
    }

    pub(super) fn ask_colleague(&self, s: &mut Session, node: &'a Node, a: &Approve, out: &mut Vec<Event>) -> Flow {
        if !self.unattended(s) {
            let text = self.local(s, &a.say);
            self.say(s, text, out);
        }
        out.push(trace(&node.id, "waiting for a colleague to decide"));
        s.field = DECIDE.into();
        s.mode = Mode::Human;
        out.push(Event::Mode { mode: Mode::Human });
        Flow::Pause
    }

    /// A colleague has decided. What they filled in goes through the same checks as a visitor's answers.
    pub(super) fn decided(&self, s: &mut Session, node: &'a Node, a: &Approve, ruling: Ruling, out: &mut Vec<Event>) -> Result<Flow, String> {
        let Ruling { way, by, note, values } = ruling;
        let Some(exit) = a.ways.iter().find(|w| w.id == way) else { return Err("that is not one of the ways to decide".into()) };
        let mut found = Vec::new();
        for q in a.fields.iter().filter(|q| !q.var.trim().is_empty()) {
            let given = &values[q.var.trim()];
            if is_empty(given) {
                if !q.optional && a.ways.first().is_some_and(|w| w.id == way) {
                    return Err(format!("\"{}\" is missing", self.field_name(s, q)));
                }
                continue;
            }
            let text = to_text(given);
            let v = match q.expect.as_str() {
                "yesno" => Some(truthy(given).into()),
                "choices" => Some(list(given).into()),
                _ => self.answer(s, q, &text, &text.clone().into(), None).map(|x| x.1),
            };
            found.push((q.var.clone(), v.ok_or_else(|| format!("\"{}\" doesn't fit: {text}", self.field_name(s, q)))?));
        }
        s.field.clear();
        s.fresh = false;
        s.mode = Mode::Bot;
        out.push(Event::Mode { mode: Mode::Bot });
        let label = if exit.name.trim().is_empty() { &exit.id } else { &exit.name };
        out.push(trace(&node.id, &format!("{} chose: {label}", if by.is_empty() { "a colleague" } else { by })));
        for (var, v) in found {
            self.assign(s, &var, v, out);
        }
        self.assign(s, &a.var, json!({ "way": exit.id, "name": label, "note": note, "by": by }), out);
        Ok(Flow::ExitTo(exit.id.clone()))
    }

    pub(super) fn answer_caller(&self, s: &mut Session, node: &'a Node, a: &Answer, out: &mut Vec<Event>) -> Flow {
        let scope = self.trusted(s);
        let src = a.body.trim();
        let body = if src.starts_with('=') {
            match value(src, &scope) {
                Ok(v) => v,
                Err(e) => return Flow::Broke(e),
            }
        } else if src.starts_with(['{', '[']) && !src.starts_with("{{") {
            let text = render_with(src, &scope, json_escape);
            match serde_json::from_str(&text) {
                Ok(v) => v,
                Err(e) => return Flow::Broke(format!("the answer isn't valid JSON: {e}")),
            }
        } else {
            render(src, &scope).into()
        };
        let headers = a
            .headers
            .iter()
            .filter(|h| !h.name.trim().is_empty())
            .map(|h| Header { name: h.name.trim().into(), value: render(&h.value, &scope).replace(['\r', '\n'], " ") })
            .collect();
        out.push(trace(&node.id, &format!("answered the caller with {}", a.status)));
        out.push(Event::Answer { status: a.status.clamp(100, 599) as u16, headers, body });
        Flow::Exit("next")
    }

    pub(super) fn handle_file(&self, s: &mut Session, f: &FileWork) -> Flow {
        let scope = self.trusted(s);
        let filled = |src: &str| if src.trim().starts_with('=') { value(src, &scope) } else { Ok(render(src, &scope).trim().into()) };
        let whole = |src: &str| -> Result<Value, String> {
            // `{{file}}` alone is the file itself, not its text.
            match &parts(src.trim())[..] {
                [Ok(expr)] => eval_str(expr, &scope),
                _ => filled(src),
            }
        };
        let work = || -> Result<Effect, String> {
            Ok(Effect::File {
                op: f.op.clone(),
                file: place(&whole(&f.file)?),
                form: f.form.clone(),
                name: to_text(&filled(&f.name)?),
                kind: f.kind.clone(),
                data: if f.op == "make" { whole(&f.data)? } else { Value::Null },
                folder: to_text(&filled(&f.folder)?),
            })
        };
        match work() {
            Ok(effect) => Flow::Run(effect, Stage::Task),
            Err(e) => Flow::Broke(e),
        }
    }

    pub(super) fn ask_database(&self, s: &mut Session, q: &Sql) -> Flow {
        let scope = self.trusted(s);
        let values: Result<Map<String, Value>, String> =
            q.values.iter().filter(|v| !v.var.trim().is_empty()).map(|v| Ok((v.var.trim().trim_start_matches(':').to_string(), value(&v.value, &scope)?))).collect();
        match values {
            Ok(values) => Flow::Run(Effect::Sql { server: q.server.clone(), query: q.query.clone(), values, top: q.top.clamp(1, 100_000) }, Stage::Task),
            Err(e) => Flow::Broke(e),
        }
    }

    /// What a step gives a tool.
    fn tool_input(&self, s: &Session, u: &UseTool) -> Result<Value, String> {
        let scope = self.trusted(s);
        let mut input = Map::new();
        for v in u.values.iter().filter(|v| !v.var.trim().is_empty()) {
            let given = value(&v.value, &scope).map_err(|e| format!("{}: {e}", v.var))?;
            if !is_empty(&given) {
                input.insert(v.var.trim().into(), given);
            }
        }
        Ok(input.into())
    }

    pub(super) fn use_tool(&self, s: &mut Session, u: &UseTool) -> Flow {
        let Some(tool) = self.bot.tools.get(&u.tool) else { return Flow::Broke(gone(&u.tool, "tool")) };
        match self.tool_input(s, u).and_then(|input| self.request(s, tool, &input)) {
            Ok(effect) => Flow::Run(effect, Stage::Task),
            Err(e) => Flow::Broke(e),
        }
    }

    pub(super) fn tool_done(&self, s: &mut Session, node: &'a Node, u: &UseTool, outcome: Outcome, out: &mut Vec<Event>) -> Flow {
        let Some(tool) = self.bot.tools.get(&u.tool) else { return Flow::Broke(gone(&u.tool, "tool")) };
        let status = if let Outcome::Http { status, .. } = &outcome { *status } else { 0 };
        let response = if let Outcome::Http { body, .. } = &outcome { body.clone() } else { Value::Null };
        let input = self.tool_input(s, u).unwrap_or_default();
        match self.tool_value(s, tool, &input, outcome) {
            Ok(v) => {
                out.push(trace(&node.id, &if status > 0 { format!("HTTP {status}") } else { "done".into() }));
                self.assign(s, &u.var, v.clone(), out);
                self.assign_all(s, &node.id, &u.save, &[("result", v), ("response", response), ("status", status.into())], out);
                Flow::Exit("next")
            }
            Err(e) => Flow::Broke(e),
        }
    }

    pub(super) fn wait_for(&self, s: &mut Session, node: &'a Node, p: &Pause, out: &mut Vec<Event>) -> Flow {
        let seconds = p.seconds.max(0.0)
            * match p.unit.trim_end_matches('s') {
                "minute" => 60.0,
                "hour" => 3600.0,
                "day" => 86_400.0,
                _ => 1.0,
            };
        if p.at.trim().is_empty() && !p.call && seconds <= 60.0 {
            return Flow::Run(Effect::Pause { seconds, typing: p.typing }, Stage::Task);
        }
        let until = if p.at.trim().is_empty() {
            self.clock.unix + seconds.min(3660.0 * 86_400.0) as i64
        } else {
            let text = match value(&p.at, &self.scope(s)) {
                Ok(v) => to_text(&v),
                Err(e) => return Flow::Broke(e),
            };
            match crate::funcs::moment(&text, self.clock.offset_min) {
                Some(at) => at,
                None => return Flow::Broke(format!("\"{text}\" is not a date and time")),
            }
        };
        if until <= self.clock.unix && !p.call {
            out.push(trace(&node.id, "that moment has passed already"));
            return Flow::Exit("next");
        }
        out.push(trace(&node.id, &format!("waits until {}", crate::funcs::stamp(until, self.clock.offset_min))));
        Flow::Run(Effect::Wait { until, call: p.call }, Stage::Task)
    }

    /// For staff: what a colleague is asked to decide.
    pub(super) fn to_decide(&self, s: &Session, a: &Approve) -> Value {
        // Colleagues read it in the bot's own language, whatever the visitor speaks.
        let s = &Session { lang: self.bot.default_language.clone(), speaks: String::new(), history: vec![], ..s.clone() };
        let scope = self.scope(s);
        let fields: Vec<Value> = a
            .fields
            .iter()
            .map(|q| {
                let choices: Vec<Value> = self.offers(s, q).into_iter().map(|o| json!({ "id": o.pick.id, "label": o.pick.label, "value": o.value })).collect();
                json!({ "var": q.var, "label": self.field_name(s, q), "about": self.local(s, &q.text).1, "expect": q.expect, "optional": q.optional, "choices": choices, "min": q.min, "max": q.max, "value": get_var(s, q.var.trim()) })
            })
            .collect();
        json!({ "title": render(&a.title, &scope), "text": render(&a.text, &scope), "fields": fields, "ways": a.ways, "team": a.team, "mail": render(&a.mail, &scope) })
    }

    /// How long colleagues have to decide, in seconds.
    pub fn deadline(&self, s: &Session) -> Option<u64> {
        let node = s.at.as_ref().and_then(|id| self.bot.nodes.get(id)).filter(|_| s.mode == Mode::Human)?;
        match &node.kind {
            Kind::Approve(a) if s.field == DECIDE => {
                let unit = match a.unit.trim_end_matches('s') {
                    "minute" => 60.0,
                    "hour" => 3600.0,
                    _ => 86_400.0,
                };
                Some((a.wait.max(0.0) * unit) as u64)
            }
            _ if s.field == agent::ALLOW => Some(86_400),
            Kind::Handoff(h) => Some(h.timeout.into()),
            _ => None,
        }
    }

    /// The value a tool gave, for steps that go on working with it.
    pub fn tool_value(&self, s: &Session, tool: &Tool, input: &Value, outcome: Outcome) -> Result<Value, String> {
        let short = |v: &Value| clip(&if let Value::String(t) = v { t.trim().to_string() } else { v.to_string() }, 1000);
        let (response, status) = match outcome {
            Outcome::Http { status, body } if (200..300).contains(&status) => (body, status),
            Outcome::Http { status, body } => return Err(format!("The service answered with error {status}: {}", short(&body))),
            Outcome::Value(mut v) if tool.kind == "code" => (v.get_mut("result").map(Value::take).unwrap_or_default(), 200),
            Outcome::Value(v) => (v, 200),
            Outcome::Text(_) if tool.kind == "email" => return Ok("Sent.".into()),
            Outcome::Text(t) => (t.into(), 200),
            Outcome::Failed(e) => return Err(e),
            Outcome::Stopped(_) => return Err("The visitor stopped this.".into()),
            _ => return Err("It gave no result.".into()),
        };
        let extra = [("response", response.clone()), ("status", status.into()), ("input", input.clone())];
        if !tool.error.trim().is_empty() {
            let wrong = self.work_out(s, &tool.error, &extra).map_err(|e| format!("This tool isn't set up right: {e}"))?;
            if truthy(&wrong) {
                return Err(short(&wrong));
            }
        }
        if tool.read.trim().is_empty() {
            return Ok(response);
        }
        let found = self.work_out(s, &tool.read, &extra).map_err(|e| format!("This tool isn't set up right: {e}"))?;
        if is_page(&response) && (hollow(&found) || !tool.read.contains("response")) {
            return Err("A web page came back instead of data. Check the address of this service.".into());
        }
        Ok(found)
    }

    /// An expression, or JavaScript after `js:`, with some values at hand.
    fn work_out(&self, s: &Session, src: &str, extra: &[(&'static str, Value)]) -> Result<Value, String> {
        let src = src.trim().trim_start_matches('=').trim();
        if let Some(js) = src.strip_prefix("js:") {
            let run = self.js.ok_or("JavaScript can't be used here")?;
            return run(js, &extra.iter().map(|(k, v)| (*k, v)).collect::<Vec<_>>());
        }
        let mut scope = self.scope(s);
        scope.extra.extend(extra.iter().cloned());
        eval_str(src, &scope)
    }

    /// Without the stored passwords and keys.
    pub fn masked(&self, text: &str) -> String {
        let secrets = self.secrets.and_then(Value::as_object).into_iter().flatten().filter_map(|(_, v)| v.as_str()).filter(|v| v.len() > 3);
        secrets.fold(text.to_string(), |t, secret| t.replace(secret, "•••").replace(&url_escape(secret.into()), "•••"))
    }
}

/// Where an address is wrong, many websites show their front page or a sign-in, without calling it an error.
fn is_page(v: &Value) -> bool {
    let begins = |t: &str, with: &str| t.trim_start().get(..with.len()).is_some_and(|t| t.eq_ignore_ascii_case(with));
    v.as_str().is_some_and(|t| begins(t, "<!doctype html") || begins(t, "<html"))
}

/// Nothing at all, or lists and objects without anything in them.
fn hollow(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.iter().all(hollow),
        Value::Object(m) => m.values().all(hollow),
        v => is_empty(v),
    }
}
