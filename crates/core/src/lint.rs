//! Finds mistakes in a flow before visitors do. Shown in the editor and checked before publishing.

use crate::expr::{names, parse, regex};
use crate::model::*;
use crate::template::parts;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Issue {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// Or what else it is about: `agent:<id>`, `tool:<id>` or `routine:<id>`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// Errors stop publishing; warnings do not.
    pub error: bool,
    pub text: String,
}

/// Names that always exist.
const KNOWN: [&str; 11] = ["last", "lang", "bot", "open", "visitor", "contact", "channel", "file", "place", "event", "error"];

pub fn check(bot: &Bot) -> Vec<Issue> {
    let mut out = Vec::new();
    if let Err(text) = bot.check() {
        out.push(Issue { node: None, about: None, error: true, text });
        return out;
    }
    let vars = assigned(bot);
    let reachable = reachable(bot);
    let alone = alone(bot);
    for node in bot.nodes.values() {
        let mut add = |error: bool, text: String| {
            let issue = Issue { node: Some(node.id.clone()), about: None, error, text };
            if !out.contains(&issue) {
                out.push(issue);
            }
        };
        if !reachable.contains(node.id.as_str()) {
            add(false, "Nothing leads here.".into());
        }
        if node.off {
            // It isn't used, so nothing about it matters.
            continue;
        }
        if let Some(name) = alone.get(node.flow.as_str()).filter(|_| listens(bot, node)) {
            add(false, format!("“{name}” runs this flow by itself, and nobody is there to answer. “Ask for approval” can ask a colleague."));
        }
        let bare = |src: &str, extra: &[&str], add: &mut dyn FnMut(bool, String)| expression(src.trim().trim_start_matches('='), &vars, extra, add);
        // Nobody but the author reads what an automation writes.
        let solo = bot.routines.values().any(|r| r.flow == node.flow) && !bot.nodes.values().any(|n| matches!(&n.kind, Kind::Flow(c) if c.flow == node.flow));
        let template = |tpl: &str, extra: &[&str], add: &mut dyn FnMut(bool, String)| {
            for src in parts(tpl).into_iter().flatten() {
                expression(src, &vars, extra, add);
            }
        };
        let assign = |items: &[Assign], extra: &[&str], add: &mut dyn FnMut(bool, String)| {
            for item in items {
                if item.var.trim().is_empty() {
                    add(true, "A value has no variable name.".into());
                } else if !is_name(item.var.trim()) {
                    add(true, format!("\"{}\" can't be a variable name. Use letters, digits and _.", item.var));
                }
                match item.value.trim().strip_prefix('=') {
                    Some(src) => expression(src, &vars, extra, add),
                    None => template(&item.value, extra, add),
                }
            }
        };
        for (what, text, needed) in texts(node) {
            let written: Vec<&String> = bot.languages.iter().filter(|l| text.get(*l).is_some_and(|t| !t.trim().is_empty())).collect();
            if written.is_empty() {
                if needed {
                    add(true, format!("{what} is empty."));
                }
            } else if written.len() < bot.languages.len() && !solo {
                let missing: Vec<&str> = bot.languages.iter().filter(|l| !written.contains(l)).map(String::as_str).collect();
                add(false, format!("{what} is not translated into: {}.", missing.join(", ")));
            }
            text.values().for_each(|t| template(t, &[], &mut add));
            let home = &bot.default_language;
            let found = [home].into_iter().chain(bot.languages.iter()).find_map(|l| Some((l, gap(text.get(l)?)?)));
            if let Some((lang, gap)) = found {
                let which = if lang == home { String::new() } else { format!(" ({lang})") };
                add(false, format!("{what} still has something to fill in{which}: {gap}"));
            }
        }
        let loose: Vec<String> = bot.ports(node).into_iter().filter(|p| bot.next(&node.id, p).is_none()).filter(|p| p != "else").collect();
        let question = |q: &Question, add: &mut dyn FnMut(bool, String)| {
            if q.picks() && q.choices.is_empty() && q.list.trim().is_empty() {
                add(true, "Add at least one choice.".into());
            }
            if !q.var.trim().is_empty() && !is_name(q.var.trim()) {
                add(true, format!("\"{}\" can't be a variable name. Use letters, digits and _.", q.var));
            }
            if !q.pattern.trim().is_empty() {
                if let Err(e) = regex(&q.pattern) {
                    add(true, e);
                }
            }
            if let Some(id) = q.expect.strip_prefix("entity:") {
                match bot.entities.get(id) {
                    None => add(true, "The list this question picks from no longer exists.".into()),
                    Some(e) if e.values.is_empty() => add(true, format!("The list \"{}\" is empty.", e.name)),
                    _ => {}
                }
            }
            for src in [&q.list, &q.when].into_iter().chain(q.choices.iter().map(|c| &c.when)).filter(|s| !s.trim().is_empty()) {
                expression(src.trim().trim_start_matches('='), &vars, &[], add);
            }
            for src in [&q.min, &q.max].into_iter().filter(|s| !s.trim().is_empty()) {
                match src.trim().strip_prefix('=') {
                    Some(e) => expression(e, &vars, &[], add),
                    None => template(src, &[], add),
                }
            }
        };
        match &node.kind {
            Kind::Start(t) => {
                // Some bots only work for automations and other programs, which run flows by what they need and give back.
                let called = bot.flows.iter().any(|(id, f)| id != MAIN && !(f.inputs.is_empty() && f.output.trim().is_empty()));
                let works = called || !bot.routines.is_empty() || !bot.access.tools.is_empty() || !bot.agents.is_empty();
                if !loose.is_empty() && node.flow == MAIN && works {
                    add(false, "Nobody can talk with this bot, because Start isn't connected. Everything else in it works all the same.".into());
                } else if !loose.is_empty() {
                    add(true, "Connect Start to the first step.".into());
                }
                if t.on == "phrases" && t.phrases.is_empty() {
                    add(true, "This flow listens for phrases, but has none yet.".into());
                }
                if t.on == "event" && t.event.trim().is_empty() {
                    add(true, "Name the event that starts this flow.".into());
                }
            }
            Kind::Question(q) => {
                question(q, &mut add);
                let own = loose.iter().filter(|p| *p != "next").count();
                if q.expect == "choice" && own > 0 && own < q.choices.len() {
                    add(false, "Some choices lead nowhere and will end the conversation.".into());
                }
            }
            Kind::Form(f) => {
                if f.fields.is_empty() {
                    add(true, "Add at least one question to the form.".into());
                }
                let mut names = BTreeSet::new();
                for q in &f.fields {
                    if q.var.trim().is_empty() {
                        add(true, "Every question in a form needs a name to remember the answer as.".into());
                    } else if !names.insert(q.var.trim()) {
                        add(true, format!("Two questions remember their answer as \"{}\".", q.var.trim()));
                    }
                    question(q, &mut add);
                }
            }
            Kind::Flow(c) => {
                if bot.start_of(&c.flow).is_none() || c.flow == MAIN && node.flow == MAIN {
                    add(true, "Choose the flow to go to.".into());
                }
                if c.flow == node.flow {
                    add(false, "This flow starts itself again.".into());
                }
                assign(&c.values, &[], &mut add);
            }
            Kind::Loop(l) => {
                if l.list.trim().is_empty() {
                    add(true, "Say which list to go through.".into());
                } else {
                    expression(l.list.trim().trim_start_matches('='), &vars, &[], &mut add);
                }
                if !is_name(l.item.trim()) {
                    add(true, format!("\"{}\" can't be a variable name. Use letters, digits and _.", l.item));
                }
            }
            Kind::Split(s) => {
                if s.ways.len() < 2 {
                    add(true, "A split needs at least two ways.".into());
                }
                if s.ways.iter().all(|w| w.share <= 0.0) {
                    add(true, "Give at least one way a share.".into());
                }
            }
            Kind::Table(t) => {
                if t.table.trim().is_empty() {
                    add(true, "Choose a table.".into());
                }
                if t.op == "find" && t.var.trim().is_empty() {
                    add(false, "What this step finds is not stored in a variable.".into());
                }
                if matches!(t.op.as_str(), "change" | "remove") && t.filters.iter().all(|f| f.column.is_empty()) {
                    add(true, format!("Say which rows to {}. Without a condition it would be all of them.", t.op));
                }
                if matches!(t.op.as_str(), "add" | "change") && t.values.iter().all(|v| v.var.trim().is_empty()) {
                    add(true, "Fill in at least one column.".into());
                }
                for src in t.filters.iter().map(|f| &f.value).chain(t.values.iter().map(|v| &v.value)) {
                    match src.trim().strip_prefix('=') {
                        Some(e) => expression(e, &vars, &[], &mut add),
                        None => template(src, &[], &mut add),
                    }
                }
            }
            Kind::Code(c) => {
                if c.code.trim().is_empty() {
                    add(true, "Write some code.".into());
                }
                assign(&c.save, &["result"], &mut add);
            }
            Kind::Email(e) => {
                if e.to.trim().is_empty() {
                    add(true, "Enter who gets the email.".into());
                } else if let Some(gap) = gap(&e.to) {
                    add(false, format!("The address still has something to fill in: {gap}"));
                }
                template(&e.to, &["secret"], &mut add);
                template(&e.reply_to, &["secret"], &mut add);
            }
            Kind::Later(l) => {
                if bot.start_of(&l.flow).is_none() || l.flow == MAIN {
                    add(true, "Choose the flow to start later.".into());
                }
                if let Some(e) = l.at.trim().strip_prefix('=') {
                    expression(e, &vars, &[], &mut add);
                }
            }
            Kind::Track(t) => {
                if t.name.trim().is_empty() {
                    add(true, "Name what to count.".into());
                }
                assign(&t.values, &[], &mut add);
            }
            Kind::Route(r) => {
                if r.intents.is_empty() {
                    add(true, "Add at least one topic.".into());
                }
                for i in &r.intents {
                    if i.phrases.iter().all(|p| p.trim().is_empty()) && !r.use_ai {
                        add(true, format!("Topic \"{}\" has no example phrases.", i.label));
                    }
                }
            }
            Kind::Condition(c) => {
                if c.branches.is_empty() {
                    add(true, "Add at least one condition.".into());
                }
                c.branches.iter().for_each(|b| expression(&b.expr, &vars, &[], &mut add));
            }
            Kind::Set(set) => {
                if set.items.is_empty() {
                    add(false, "This step sets nothing.".into());
                }
                assign(&set.items, &[], &mut add);
            }
            Kind::Ai(a) => {
                for id in a.flows.iter().filter(|id| bot.start_of(id).is_none()) {
                    add(true, format!("It may run a flow that no longer exists ({id})."));
                }
                for f in a.flows.iter().filter_map(|id| bot.flows.get(id)).filter(|f| f.about.trim().is_empty()) {
                    add(false, format!("Describe what \"{}\" does, so the model knows when to run it.", f.name));
                }
                if !a.say && a.var.trim().is_empty() {
                    add(false, "The answer is neither said nor stored.".into());
                }
                template(&a.instructions, &[], &mut add);
                template(&a.input, &[], &mut add);
                fields(&a.results, &mut add);
                if !a.results.is_empty() && a.var.trim().is_empty() {
                    add(true, "Name the variable that keeps what the model finds out.".into());
                }
            }
            Kind::Agent(e) => {
                if !bot.agents.contains_key(&e.agent) {
                    add(true, "Choose an agent.".into());
                }
                template(&e.input, &[], &mut add);
                if !e.say && e.keep_going {
                    add(false, "It goes on talking, but nothing it says is shown.".into());
                }
            }
            Kind::Data(d) => {
                if d.list.trim().is_empty() {
                    add(true, "Say which list to work on.".into());
                } else {
                    bare(&d.list, &["secret"], &mut add);
                }
                if d.var.trim().is_empty() {
                    add(true, "Name the variable that keeps the result.".into());
                }
                for op in &d.ops {
                    // Entries bring their own names, so only mistakes in writing are found here.
                    for src in [&op.expr, &op.list].into_iter().filter(|s| !s.trim().is_empty()) {
                        if let Err(e) = parse(src.trim().trim_start_matches('=')) {
                            add(true, format!("\"{}\": {e}", src.trim()));
                        }
                    }
                    let values = op.values.iter().map(|v| &v.value).chain(op.filters.iter().map(|f| &f.value));
                    for src in values {
                        match src.trim().strip_prefix('=').filter(|s| !s.trim_start().starts_with("{{")) {
                            Some(e) => expression(e, &vars, &["it", "i"], &mut add),
                            None => template(src, &["it", "i"], &mut add),
                        }
                    }
                    if op.what == "join" && op.list.trim().is_empty() {
                        add(true, "Say which list to join.".into());
                    }
                }
            }
            Kind::Batch(b) => {
                let gone = |id: &String| bot.start_of(id).is_none();
                if b.what == "all" {
                    if b.flows.len() < 2 {
                        add(true, "Choose at least two flows to run at the same time.".into());
                    }
                    if b.flows.iter().any(gone) {
                        add(true, "One of these flows no longer exists.".into());
                    }
                } else {
                    if gone(&b.flow) {
                        add(true, "Choose the flow to run for every entry.".into());
                    }
                    if b.list.trim().is_empty() {
                        add(true, "Say which list to go through.".into());
                    } else {
                        bare(&b.list, &[], &mut add);
                    }
                }
                if b.flow == node.flow || b.flows.contains(&node.flow) {
                    add(true, "A flow can't run itself here: it would never end.".into());
                }
                assign(&b.values, &[b.item.trim(), "i"], &mut add);
            }
            Kind::Approve(a) => {
                if a.ways.is_empty() || a.ways.iter().any(|w| w.name.trim().is_empty()) {
                    add(true, "Every way to decide needs a name.".into());
                }
                template(&a.title, &[], &mut add);
                template(&a.text, &[], &mut add);
                a.fields.iter().for_each(|q| question(q, &mut add));
            }
            Kind::Answer(a) => {
                let src = a.body.trim();
                match src.strip_prefix('=').filter(|s| !s.trim_start().starts_with("{{")) {
                    Some(e) => expression(e, &vars, &["secret"], &mut add),
                    None => template(src, &["secret"], &mut add),
                }
            }
            Kind::File(f) => {
                if f.op == "make" {
                    if f.name.trim().is_empty() {
                        add(true, "Name the file to make.".into());
                    }
                } else if f.op != "list" && f.file.trim().is_empty() {
                    add(true, "Say which file.".into());
                }
                if f.op != "make" && f.var.trim().is_empty() {
                    add(false, "What this step gets is not stored in a variable.".into());
                }
                for src in [&f.file, &f.name, &f.data, &f.folder] {
                    match src.trim().strip_prefix('=').filter(|s| !s.trim_start().starts_with("{{")) {
                        Some(e) => expression(e, &vars, &["secret"], &mut add),
                        None => template(src, &["secret"], &mut add),
                    }
                }
            }
            Kind::Sql(q) => {
                if q.server.trim().is_empty() {
                    add(true, "Choose a database.".into());
                }
                if q.query.trim().is_empty() {
                    add(true, "Write what to ask the database.".into());
                } else if q.query.contains("{{") {
                    add(true, "Values don't belong into the query itself. Write :name there, and give the value below.".into());
                }
                q.values.iter().for_each(|v| match v.value.trim().strip_prefix('=').filter(|s| !s.trim_start().starts_with("{{")) {
                    Some(e) => expression(e, &vars, &["secret"], &mut add),
                    None => template(&v.value, &["secret"], &mut add),
                });
            }
            Kind::Tool(u) => {
                match bot.tools.get(&u.tool) {
                    None => add(true, "Choose a tool.".into()),
                    Some(t) => {
                        for name in t.schema["required"].as_array().into_iter().flatten().filter_map(|n| n.as_str()) {
                            let given = u.values.iter().any(|v| v.var.trim() == name && !v.value.trim().is_empty()) || t.fixed.iter().any(|f| f.var.trim() == name);
                            if !given {
                                add(true, format!("\"{}\" needs a value for \"{name}\".", t.name));
                            }
                        }
                    }
                }
                u.values.iter().for_each(|v| match v.value.trim().strip_prefix('=').filter(|s| !s.trim_start().starts_with("{{")) {
                    Some(e) => expression(e, &vars, &["secret"], &mut add),
                    None => template(&v.value, &["secret"], &mut add),
                });
                assign(&u.save, &["result", "response", "status"], &mut add);
            }
            Kind::Pause(p) => {
                if !p.at.trim().is_empty() {
                    match p.at.trim().strip_prefix('=').filter(|s| !s.trim_start().starts_with("{{")) {
                        Some(e) => expression(e, &vars, &[], &mut add),
                        None => template(&p.at, &[], &mut add),
                    }
                }
                let long = !p.at.trim().is_empty() || p.call || !p.unit.starts_with("second") || p.seconds > 60.0;
                if long && !solo && node.flow == MAIN {
                    add(false, "Visitors get no answer while the bot waits this long. \"Later\" can write to them instead.".into());
                }
            }
            Kind::Knowledge(k) => template(&k.query, &[], &mut add),
            Kind::Api(a) => {
                let url = a.url.trim();
                if url.is_empty() {
                    add(true, "Enter the address to call.".into());
                } else if !url.starts_with("http://") && !url.starts_with("https://") && !url.starts_with("{{") {
                    add(true, "The address must start with http:// or https://.".into());
                }
                template(&a.url, &["secret"], &mut add);
                template(&a.body, &["secret"], &mut add);
                a.headers.iter().for_each(|h| template(&h.value, &["secret"], &mut add));
                assign(&a.save, &["response", "status"], &mut add);
            }
            _ => {}
        }
    }
    others(bot, &vars, &mut out);
    out.sort_by_key(|i| (!i.error, i.node.clone()));
    out
}

fn fields(all: &[Param], add: &mut dyn FnMut(bool, String)) {
    let mut names = BTreeSet::new();
    for r in all {
        let name = r.name.trim();
        if !is_name(name) || name.contains('.') {
            add(true, format!("\"{name}\" can't be a name. Use letters, digits and _."));
        } else if !names.insert(name) {
            add(true, format!("\"{name}\" is there twice."));
        }
    }
}

/// Agents, tools and what starts by itself.
fn others(bot: &Bot, vars: &BTreeSet<String>, out: &mut Vec<Issue>) {
    let mut issue = |about: String, error: bool, text: String| {
        let issue = Issue { node: None, about: Some(about), error, text };
        if !out.contains(&issue) {
            out.push(issue);
        }
    };
    let used: BTreeSet<&str> = bot
        .nodes
        .values()
        .filter_map(|n| if let Kind::Agent(e) = &n.kind { Some(e.agent.as_str()) } else { None })
        .chain(bot.routines.values().map(|r| r.agent.as_str()))
        .chain(bot.access.tools.iter().filter_map(|t| t.strip_prefix("agent:")))
        .collect();
    for (id, a) in &bot.agents {
        let mut add = |error: bool, text: String| issue(format!("agent:{id}"), error, text);
        let name = if a.name.trim().is_empty() { "This agent" } else { a.name.trim() };
        if a.name.trim().is_empty() {
            add(true, "Give the agent a name.".into());
        }
        if a.instructions.trim().is_empty() {
            add(false, format!("{name} hasn't been told what its job is."));
        }
        if let Some(gap) = gap(&a.instructions) {
            add(false, format!("{name}'s job still has something to fill in: {gap}"));
        }
        let asked = bot.agents.values().any(|o| o.uses.iter().any(|u| u.id.split_once(':').is_some_and(|(what, to)| matches!(what, "ask" | "over") && to == id)));
        if !used.contains(id.as_str()) && !asked {
            add(false, format!("{name} isn't at work anywhere yet. \"Put to work\" on its page changes that."));
        }
        for u in &a.uses {
            let (what, to) = u.id.split_once(':').unwrap_or((&u.id, ""));
            let there = match what {
                "tool" => bot.tools.contains_key(to),
                "flow" => bot.start_of(to).is_some(),
                "ask" | "over" => bot.agents.contains_key(to),
                "table" | "person" | "memory" => true,
                _ => false,
            };
            if !there {
                add(true, format!("{name} may use something that no longer exists ({}).", u.id));
            }
            if what == "flow" && bot.flows.get(to).is_some_and(|f| f.about.trim().is_empty()) {
                add(false, format!("Describe what \"{}\" does, so that {name} knows when to run it.", bot.flow_name(to)));
            }
            if matches!(what, "ask" | "over") && bot.agents.get(to).is_some_and(|o| o.about.trim().is_empty()) {
                add(false, format!("Describe what \"{}\" is good at, so that {name} knows when to ask.", bot.agent_name(to)));
            }
            if matches!(what, "ask" | "over") && to == id {
                add(true, format!("{name} can't ask itself."));
            }
            if what == "table" && u.may.is_empty() {
                add(false, format!("{name} may do nothing with one of its tables."));
            }
        }
        fields(&a.results, &mut add);
        if a.exits.iter().any(|x| x.name.trim().is_empty()) {
            add(true, format!("Every way {name}'s work can end needs a name."));
        }
        for src in [&a.instructions].into_iter().chain(&a.rules) {
            for e in parts(src).into_iter().flatten() {
                expression(e, vars, &[], &mut add);
            }
        }
    }
    for (id, t) in &bot.tools {
        let mut add = |error: bool, text: String| issue(format!("tool:{id}"), error, text);
        if t.name.trim().is_empty() {
            add(true, "Give the tool a name.".into());
        }
        if t.about.trim().is_empty() {
            add(false, format!("Describe what \"{}\" does and when to use it. Agents decide by that.", t.name.trim()));
        }
        if !t.schema.is_object() {
            add(true, "What the tool is told must be a JSON Schema.".into());
        }
        let mut code = |src: &str, extra: &[&str]| {
            let src = src.trim().trim_start_matches('=').trim();
            if !src.is_empty() && !src.starts_with("js:") {
                expression(src, vars, extra, &mut add);
            }
        };
        code(&t.read, &["response", "status", "input"]);
        code(&t.error, &["response", "status", "input"]);
        match t.kind.as_str() {
            "code" if t.code.trim().is_empty() => add(true, "Write some code.".into()),
            "mcp" if t.server.trim().is_empty() || t.tool.trim().is_empty() => add(true, "Choose the MCP server and its tool.".into()),
            "http" => {
                let url = t.url.trim();
                if url.is_empty() {
                    add(true, "Enter the address to call.".into());
                } else if !url.starts_with("http://") && !url.starts_with("https://") && !url.starts_with("{{") {
                    add(true, "The address must start with http:// or https://.".into());
                }
                if let Some(gap) = gap(url) {
                    add(true, format!("The address still has something to fill in: {gap}"));
                }
                let all = [&t.url].into_iter().chain(t.query.iter().chain(&t.headers).map(|h| &h.value));
                for e in all.flat_map(|src| parts(src)).flatten() {
                    expression(e, vars, &["input", "secret"], &mut add);
                }
            }
            _ => {}
        }
    }
    for (id, r) in &bot.routines {
        let mut add = |error: bool, text: String| issue(format!("routine:{id}"), error, text);
        let agent = !r.agent.trim().is_empty();
        if agent && !bot.agents.contains_key(&r.agent) {
            add(true, "The agent it puts to work no longer exists.".into());
        }
        if agent && r.task.trim().is_empty() {
            add(true, "Say what the agent has to do.".into());
        }
        if !agent && bot.start_of(&r.flow).is_none() {
            add(true, "Choose the flow or the agent to start.".into());
        }
        if let Err(e) = r.next(0) {
            add(true, format!("{}.", e.trim_end_matches('.')));
        }
        match r.when.as_str() {
            "mail" if r.source.trim().is_empty() => add(true, "Choose the mailbox.".into()),
            "feed" if !r.source.trim().starts_with("http") => add(true, "Enter the feed's address.".into()),
            "folder" if r.source.trim().is_empty() => add(true, "Enter the folder to watch.".into()),
            "row" if r.table.trim().is_empty() => add(true, "Choose the table to watch.".into()),
            "form" if !agent && bot.flows.get(&r.flow).is_some_and(|f| f.inputs.is_empty()) => add(true, "The form has no questions. Give its flow some inputs.".into()),
            _ => {}
        }
        for v in &r.values {
            match v.value.trim().strip_prefix('=').filter(|s| !s.trim_start().starts_with("{{")) {
                Some(e) => expression(e, vars, &[], &mut add),
                None => parts(&v.value).into_iter().flatten().for_each(|e| expression(e, vars, &[], &mut add)),
            }
        }
    }
}

/// Flows that automations run, also through other flows, and the automation's name.
fn alone(bot: &Bot) -> BTreeMap<&str, &str> {
    let mut out: BTreeMap<&str, &str> = bot.routines.values().filter(|r| r.agent.trim().is_empty()).map(|r| (r.flow.as_str(), r.name.trim())).collect();
    loop {
        let mut more = Vec::new();
        for n in bot.nodes.values().filter(|n| !n.off) {
            let Some(name) = out.get(n.flow.as_str()) else { continue };
            match &n.kind {
                Kind::Flow(c) => more.push((c.flow.as_str(), *name)),
                Kind::Batch(b) if b.what == "all" => more.extend(b.flows.iter().map(|f| (f.as_str(), *name))),
                Kind::Batch(b) => more.push((b.flow.as_str(), *name)),
                _ => {}
            }
        }
        more.retain(|(f, _)| !out.contains_key(f));
        if more.is_empty() {
            return out;
        }
        out.extend(more);
    }
}

/// Whether a step can't go on without an answer.
fn listens(bot: &Bot, node: &Node) -> bool {
    match &node.kind {
        Kind::Question(_) | Kind::Route(_) => true,
        // A form passes what the flow was told.
        Kind::Form(f) => {
            let told = |q: &Question| bot.flows.get(&node.flow).is_some_and(|f| f.inputs.iter().any(|i| i.name.trim() == q.var.trim()));
            f.confirm || !f.fields.iter().all(told)
        }
        _ => false,
    }
}

fn expression(src: &str, vars: &BTreeSet<String>, extra: &[&str], add: &mut dyn FnMut(bool, String)) {
    match parse(src) {
        Err(e) => add(true, format!("\"{}\": {e}", src.trim())),
        Ok(e) => {
            let mut used = Vec::new();
            names(&e, &mut used);
            for name in used {
                if !vars.contains(&name) && !KNOWN.contains(&name.as_str()) && !extra.contains(&name.as_str()) {
                    add(false, format!("Nothing sets \"{name}\"."));
                }
            }
        }
    }
}

/// `city`, or `contact.city` for a part of a larger value.
fn is_name(s: &str) -> bool {
    !s.ends_with('.') && s.split('.').all(is_word)
}

fn is_word(s: &str) -> bool {
    s.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && s.chars().all(crate::expr::is_name_char)
        && !["and", "or", "not", "in", "true", "false", "null", "contains", "matches"].contains(&s)
}

/// Every variable some node can set.
fn assigned(bot: &Bot) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = bot.variables.keys().cloned().collect();
    for n in bot.nodes.values() {
        match &n.kind {
            Kind::Question(q) => out.extend([q.var.clone()]),
            Kind::Set(s) => out.extend(s.items.iter().map(|i| i.var.clone())),
            Kind::Ai(a) => out.extend([a.var.clone()]),
            Kind::Knowledge(k) => out.extend([k.var.clone()]),
            Kind::Agent(e) => out.extend([e.var.clone()]),
            Kind::Data(Data { var, .. }) | Kind::File(FileWork { var, .. }) | Kind::Sql(Sql { var, .. }) => out.extend([var.clone()]),
            Kind::Batch(b) => out.extend([b.var.clone(), b.item.clone(), "i".into()].into_iter().chain(b.values.iter().map(|v| v.var.clone()))),
            Kind::Approve(a) => out.extend(a.fields.iter().map(|q| q.var.clone()).chain([a.var.clone()])),
            Kind::Tool(u) => out.extend(u.save.iter().map(|v| v.var.clone()).chain([u.var.clone()])),
            Kind::Api(a) => out.extend(a.save.iter().map(|i| i.var.clone())),
            Kind::Form(f) => out.extend(f.fields.iter().map(|q| q.var.clone()).chain([f.var.clone()])),
            Kind::Table(t) => out.extend([t.var.clone()]),
            Kind::Loop(l) => out.extend([l.item.clone(), l.index.clone()]),
            Kind::Flow(c) => out.extend(c.values.iter().map(|i| i.var.clone())),
            Kind::Code(c) => {
                out.extend(c.save.iter().map(|i| i.var.clone()));
                // `vars.total = …` sets a variable too.
                out.extend(c.code.split("vars.").skip(1).map(|rest| rest.chars().take_while(|c| crate::expr::is_name_char(*c)).collect()));
            }
            _ => {}
        }
    }
    out.extend(bot.flows.values().flat_map(|f| f.inputs.iter().map(|i| i.name.clone()).chain([f.output.clone()])));
    out.extend(bot.entities.values().map(|e| e.name.clone()));
    out.extend(bot.agents.values().flat_map(|a| a.results.iter().map(|r| r.name.clone())));
    out.extend(bot.routines.values().flat_map(|r| r.values.iter().map(|v| v.var.clone())));
    out.into_iter().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).collect()
}

/// Steps some conversation can get to. Every flow counts from its own start.
fn reachable(bot: &Bot) -> BTreeSet<&str> {
    let mut seen = BTreeSet::new();
    let mut todo: Vec<&str> = bot.nodes.values().filter(|n| matches!(n.kind, Kind::Start(_))).map(|n| n.id.as_str()).collect();
    while let Some(id) = todo.pop() {
        if seen.insert(id) {
            todo.extend(bot.edges.values().filter(|e| e.from == id && bot.nodes.contains_key(&e.to)).map(|e| e.to.as_str()));
        }
    }
    seen
}

/// A place left for the author, as in "open from [opening time]". Links like `[map](https://…)` are not.
fn gap(text: &str) -> Option<&str> {
    let mut from = 0;
    while let Some(open) = text[from..].find('[').map(|i| i + from) {
        let close = open + text[open..].find(']')?;
        let inside = &text[open + 1..close];
        if inside.chars().count() <= 40 && inside.chars().any(char::is_alphabetic) && !text[close + 1..].starts_with('(') {
            return Some(&text[open..=close]);
        }
        from = close + 1;
    }
    None
}

/// Visitor-facing texts of a node: what each is called, the text, and whether it must be filled in.
fn texts(node: &Node) -> Vec<(String, &L10n, bool)> {
    fn question(q: &Question, what: String) -> Vec<(String, &L10n, bool)> {
        let mut v = vec![(what, &q.text, true)];
        if q.retry.values().any(|t| !t.trim().is_empty()) {
            v.push(("The retry text".into(), &q.retry, false));
        }
        if q.picks() {
            for c in &q.choices {
                let name = c.label.values().find(|t| !t.is_empty()).cloned().unwrap_or_default();
                v.push((format!("Choice \"{name}\""), &c.label, true));
                v.push((format!("The note of \"{name}\""), &c.note, false));
            }
        }
        v
    }
    let list = |what: &str, l: &'_ Vec<L10n>| l.iter().map(|_| what.to_string()).collect::<Vec<_>>();
    match &node.kind {
        Kind::Message(m) => {
            let bare = m.image.is_empty() && m.links.is_empty();
            let texts = m.texts.iter().map(|t| ("The message".into(), t, bare));
            texts.chain(m.links.iter().map(|l| ("A link's text".into(), &l.label, false))).collect()
        }
        Kind::Question(q) => question(q, "The question".into()),
        Kind::Form(f) => {
            let mut v = vec![("The introduction".into(), &f.text, false)];
            v.extend(f.fields.iter().flat_map(|q| question(q, format!("The question for \"{}\"", q.var))));
            v.extend(f.fields.iter().map(|q| (format!("The name of \"{}\"", q.var), &q.label, false)));
            v
        }
        Kind::Route(r) => {
            let names = list("A suggestion", &r.suggest);
            [("The prompt".into(), &r.text, false)].into_iter().chain(names.into_iter().zip(&r.suggest).map(|(n, t)| (n, t, false))).collect()
        }
        Kind::Ai(a) => {
            let names = list("A suggestion", &a.suggest);
            [("The fallback reply".into(), &a.fallback, false)].into_iter().chain(names.into_iter().zip(&a.suggest).map(|(n, t)| (n, t, false))).collect()
        }
        Kind::Email(e) => vec![("The subject".into(), &e.subject, true), ("The email".into(), &e.text, true)],
        Kind::Handoff(h) => vec![("The message".into(), &h.text, false)],
        Kind::End(e) => vec![("The message".into(), &e.text, false)],
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaps_left_for_the_author() {
        assert_eq!(gap("We are open from [opening time] to [closing time]."), Some("[opening time]"));
        assert_eq!(gap("ಟಿಕೆಟ್ ಬೆಲೆ [ಬೆಲೆ]"), Some("[ಬೆಲೆ]"));
        for fine in ["See [the map](https://example.org)", "Hall [3]", "array[", "nothing here"] {
            assert_eq!(gap(fine), None, "{fine}");
        }
    }
}
