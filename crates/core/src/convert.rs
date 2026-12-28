//! Files and pages as data: CSV, XML, HTML and Markdown.

use crate::expr::{is_empty, list, num, to_text};
use serde_json::{json, Map, Value};

// ---- CSV -------------------------------------------------------------------------------------------

/// Reads comma, semicolon or tab separated text, with quotes.
pub fn read_csv(text: &str) -> Vec<Vec<String>> {
    let text = text.trim_start_matches('\u{FEFF}');
    let first = text.lines().next().unwrap_or("");
    let comma = [',', ';', '\t'].into_iter().rev().max_by_key(|c| first.matches(*c).count()).unwrap_or(',');
    let (mut out, mut line, mut cell, mut quoted) = (vec![], vec![], String::new(), false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' if quoted => quoted = false,
            '"' if cell.trim().is_empty() => {
                cell.clear();
                quoted = true;
            }
            c if quoted => cell.push(c),
            c if c == comma => line.push(std::mem::take(&mut cell)),
            '\r' => {}
            '\n' => {
                line.push(std::mem::take(&mut cell));
                out.push(std::mem::take(&mut line));
            }
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !line.is_empty() {
        line.push(cell);
        out.push(line);
    }
    out
}

/// Writes a file that spreadsheet programs open correctly, whatever the language. Cells that such a
/// program would take for a formula are defused, because visitors can put text into tables.
pub fn write_csv(lines: &[Vec<String>]) -> String {
    let cell = |c: &String| {
        let risky = c.starts_with(['=', '+', '-', '@', '\t', '\r']) && c.parse::<f64>().is_err();
        let c = if risky { format!("'{c}") } else { c.clone() };
        if c.contains([',', '"', '\n', '\r', ';']) {
            format!("\"{}\"", c.replace('"', "\"\""))
        } else {
            c
        }
    };
    let body: String = lines.iter().map(|l| l.iter().map(cell).collect::<Vec<_>>().join(",") + "\r\n").collect();
    format!("\u{FEFF}{body}")
}

/// Lines with a heading on top, as rows. Numbers become numbers, unless they begin with a zero like phone
/// numbers do.
pub fn rows(mut lines: Vec<Vec<String>>) -> Value {
    lines.retain(|l| l.iter().any(|c| !c.trim().is_empty()));
    if lines.is_empty() {
        return Value::Array(vec![]);
    }
    let mut names: Vec<String> = Vec::new();
    for (i, name) in lines.remove(0).into_iter().enumerate() {
        let name = if name.trim().is_empty() { format!("column_{}", i + 1) } else { name.trim().to_string() };
        let free = (1..).map(|n| if n == 1 { name.clone() } else { format!("{name}_{n}") }).find(|n| !names.contains(n)).unwrap_or(name);
        names.push(free);
    }
    let cell = |c: String| {
        let t = c.trim();
        let digits = t.trim_start_matches('-');
        let whole = digits.starts_with('0') && digits.len() > 1 && !digits.starts_with("0.");
        let plain = !digits.is_empty() && digits.len() < 16 && digits.chars().all(|c| c.is_ascii_digit() || c == '.') && digits.starts_with(|c: char| c.is_ascii_digit());
        match t.parse::<f64>() {
            Ok(n) if plain && !whole => num(n),
            _ => c.into(),
        }
    };
    let row = |line: Vec<String>| {
        let mut cells = line.into_iter();
        Value::Object(names.iter().map(|n| (n.clone(), cells.next().map_or(Value::Null, cell))).collect())
    };
    lines.into_iter().map(row).collect()
}

/// Rows as lines of text, with the names of their columns on top.
pub fn lines(rows: &Value) -> Vec<Vec<String>> {
    let rows = list(rows);
    let mut names: Vec<String> = Vec::new();
    for row in &rows {
        for k in row.as_object().into_iter().flat_map(Map::keys) {
            if !names.contains(k) {
                names.push(k.clone());
            }
        }
    }
    if names.is_empty() {
        // Lists of lists, or plain values.
        return rows.iter().map(|r| list(r).iter().map(to_text).collect()).collect();
    }
    let body = rows.iter().map(|r| names.iter().map(|n| to_text(&r[n])).collect());
    std::iter::once(names.clone()).chain(body).collect()
}

// ---- XML and HTML ----------------------------------------------------------------------------------

/// A part of a page: a tag with what is in it, or text (when `tag` is empty).
#[derive(Debug, Default)]
struct Element {
    tag: String,
    attrs: Vec<(String, String)>,
    text: String,
    inside: Vec<Element>,
}

const MAX_DEEP: usize = 200;
/// HTML tags that hold nothing.
const LONE: [&str; 14] = ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];

/// Reads tags as well as it can: pages are rarely quite right.
fn tree(src: &str, html: bool) -> Element {
    let mut open: Vec<Element> = vec![Element::default()];
    let mut rest = src;
    let close = |open: &mut Vec<Element>| {
        if open.len() > 1 {
            if let (Some(done), Some(parent)) = (open.pop(), open.last_mut()) {
                parent.inside.push(done);
            }
        }
    };
    let add_text = |open: &mut Vec<Element>, text: String| {
        if let (false, Some(top)) = (text.is_empty(), open.last_mut()) {
            top.inside.push(Element { text, ..Default::default() });
        }
    };
    while !rest.is_empty() {
        let Some(at) = rest.find('<') else {
            add_text(&mut open, entities(rest));
            break;
        };
        add_text(&mut open, entities(&rest[..at]));
        rest = &rest[at..];
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.find("-->").map_or("", |e| &after[e + 3..]);
            continue;
        }
        if let Some(after) = rest.strip_prefix("<![CDATA[") {
            let end = after.find("]]>").unwrap_or(after.len());
            add_text(&mut open, after[..end].into());
            rest = after.get(end + 3..).unwrap_or("");
            continue;
        }
        let named = rest[1..].starts_with(|c: char| c.is_alphabetic() || c == '_');
        if !named && !rest.starts_with("</") {
            if rest[1..].starts_with(['!', '?']) {
                rest = rest.find('>').map_or("", |e| &rest[e + 1..]);
            } else {
                add_text(&mut open, "<".into());
                rest = &rest[1..];
            }
            continue;
        }
        let end = tag_end(rest);
        let inner = rest[1..end].trim_end_matches('>');
        rest = &rest[end..];
        if let Some(name) = inner.strip_prefix('/') {
            let name = tag_name(name, html);
            if let Some(i) = open.iter().skip(1).rposition(|e| e.tag == name).map(|i| i + 1) {
                while open.len() > i {
                    close(&mut open);
                }
            }
            continue;
        }
        let empty = inner.ends_with('/');
        let inner = inner.trim_end_matches('/');
        let name_end = inner.find(|c: char| c.is_whitespace()).unwrap_or(inner.len());
        let el = Element { tag: tag_name(&inner[..name_end], html), attrs: attributes(&inner[name_end..], html), ..Default::default() };
        if html {
            // A new paragraph, entry or cell ends the one before.
            let ends: &[&str] = match el.tag.as_str() {
                "li" => &["li"],
                "p" | "div" | "ul" | "ol" | "table" | "h1" | "h2" | "h3" | "h4" | "section" => &["p"],
                "tr" => &["tr", "td", "th"],
                "td" | "th" => &["td", "th"],
                "option" => &["option"],
                "dt" | "dd" => &["dt", "dd"],
                _ => &[],
            };
            while open.len() > 1 && open.last().is_some_and(|e| ends.contains(&e.tag.as_str())) {
                close(&mut open);
            }
            if ["script", "style", "noscript", "template", "svg"].contains(&el.tag.as_str()) && !empty {
                let stop = format!("</{}", el.tag);
                let at = rest.char_indices().find(|(i, c)| *c == '<' && rest[*i..].get(..stop.len()).is_some_and(|t| t.eq_ignore_ascii_case(&stop))).map(|x| x.0);
                rest = at.map_or("", |i| rest[i..].find('>').map_or("", |e| &rest[i + e + 1..]));
                continue;
            }
        }
        if empty || (html && LONE.contains(&el.tag.as_str())) || open.len() > MAX_DEEP {
            if let Some(top) = open.last_mut() {
                top.inside.push(el);
            }
        } else {
            open.push(el);
        }
    }
    while open.len() > 1 {
        close(&mut open);
    }
    open.pop().unwrap_or_default()
}

/// Where a tag ends: `>` inside quotes doesn't count.
fn tag_end(s: &str) -> usize {
    let mut quote = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if q == c => quote = None,
            (None, '>') => return i + 1,
            _ => {}
        }
    }
    s.len()
}

fn tag_name(s: &str, html: bool) -> String {
    let s = s.trim();
    if html {
        s.to_ascii_lowercase()
    } else {
        s.into()
    }
}

fn attributes(mut s: &str, html: bool) -> Vec<(String, String)> {
    let mut out = Vec::new();
    loop {
        s = s.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        if s.is_empty() {
            return out;
        }
        let end = s.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(s.len());
        let name = tag_name(&s[..end.max(1).min(s.len())], html);
        s = s[end..].trim_start();
        let mut value = String::new();
        if let Some(after) = s.strip_prefix('=') {
            let after = after.trim_start();
            let (v, rest) = match after.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let close = after[1..].find(q).map_or(after.len(), |i| i + 1);
                    (&after[1..close], after.get(close + 1..).unwrap_or(""))
                }
                _ => after.split_at(after.find(char::is_whitespace).unwrap_or(after.len())),
            };
            value = entities(v);
            s = rest;
        } else if end == 0 {
            s = &s[s.chars().next().map_or(0, char::len_utf8)..];
        }
        if !name.is_empty() {
            out.push((name, value));
        }
    }
}

/// `&amp;` and its kind as the letters they stand for.
pub fn entities(s: &str) -> String {
    if !s.contains('&') {
        return s.into();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest[1..].find(|c: char| !c.is_ascii_alphanumeric() && c != '#').map_or(rest.len(), |i| i + 1);
        let name = &rest[1..end];
        let found = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            "ndash" => Some('–'),
            "mdash" => Some('—'),
            "hellip" => Some('…'),
            "rsquo" => Some('’'),
            "lsquo" => Some('‘'),
            "rdquo" => Some('”'),
            "ldquo" => Some('“'),
            "copy" => Some('©'),
            "reg" => Some('®'),
            "deg" => Some('°'),
            "times" => Some('×'),
            "euro" => Some('€'),
            "pound" => Some('£'),
            "middot" => Some('·'),
            "bull" => Some('•'),
            _ => name.strip_prefix('#').and_then(|n| {
                match n.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => n.parse().ok(),
                }
                .and_then(char::from_u32)
            }),
        };
        match found {
            Some(c) => {
                out.push(c);
                rest = rest[end..].strip_prefix(';').unwrap_or(&rest[end..]);
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

/// XML as data: `<a id="1"><b>x</b><b>y</b></a>` becomes `{"a": {"@id": "1", "b": ["x", "y"]}}`.
pub fn read_xml(text: &str) -> Value {
    fn value(e: &Element) -> Value {
        let mut out = Map::new();
        for (k, v) in &e.attrs {
            out.insert(format!("@{k}"), v.clone().into());
        }
        let mut text = String::new();
        for child in &e.inside {
            if child.tag.is_empty() {
                text.push_str(&child.text);
                continue;
            }
            let v = value(child);
            match out.get_mut(&child.tag) {
                None => {
                    out.insert(child.tag.clone(), v);
                }
                Some(Value::Array(all)) => all.push(v),
                Some(one) => *one = json!([one.take(), v]),
            }
        }
        let text = text.trim();
        if out.is_empty() {
            return text.into();
        }
        if !text.is_empty() {
            out.insert("#text".into(), text.into());
        }
        out.into()
    }
    value(&tree(text, false))
}

/// What a page says, as people read it: no tags, no scripts, one line for each paragraph.
pub fn plain(html: &str) -> String {
    let mut out = String::new();
    write_plain(&tree(html, true), &mut out);
    tidy_lines(&out)
}

fn write_plain(e: &Element, out: &mut String) {
    if e.tag.is_empty() {
        let mut space = out.ends_with(char::is_whitespace) || out.is_empty();
        for c in e.text.chars() {
            if c.is_whitespace() {
                if !space {
                    out.push(' ');
                }
                space = true;
            } else {
                out.push(c);
                space = false;
            }
        }
    }
    let block = matches!(
        e.tag.as_str(),
        "p" | "div"
            | "br"
            | "hr"
            | "li"
            | "ul"
            | "ol"
            | "tr"
            | "table"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "section"
            | "article"
            | "header"
            | "footer"
            | "nav"
            | "main"
            | "aside"
            | "blockquote"
            | "pre"
            | "dt"
            | "dd"
            | "form"
            | "option"
            | "title"
            | "figcaption"
    );
    if block && !out.ends_with('\n') {
        out.push('\n');
    }
    if e.tag == "li" {
        out.push_str("- ");
    }
    e.inside.iter().for_each(|c| write_plain(c, out));
    if matches!(e.tag.as_str(), "td" | "th") {
        out.push_str(" | ");
    }
    if block && !out.ends_with('\n') {
        out.push('\n');
    }
}

fn tidy_lines(s: &str) -> String {
    let lines = s.lines().map(|l| l.trim().trim_end_matches(" |").trim()).filter(|l| !l.is_empty() && *l != "-");
    lines.collect::<Vec<_>>().join("\n")
}

/// Parts of a page by their CSS address, such as `article h2 > a.title`. With `of` an attribute's name, its
/// value; with `html`, the part itself; otherwise its text.
pub fn pick(html: &str, css: &str, of: &str) -> Vec<String> {
    let root = tree(html, true);
    let mut out = Vec::new();
    for rule in css.split(',').map(str::trim).filter(|r| !r.is_empty()) {
        let steps: Vec<(bool, &str)> = {
            let mut direct = false;
            let mut steps = Vec::new();
            for part in rule.split_whitespace() {
                if part == ">" {
                    direct = true;
                } else {
                    steps.push((std::mem::take(&mut direct), part));
                }
            }
            steps
        };
        let mut path = Vec::new();
        find(&root, &steps, &mut path, &mut |e| {
            let text = match of.trim().trim_start_matches('@') {
                "" | "text" => {
                    let mut t = String::new();
                    // What is inside, so that an entry of a list comes without its dash.
                    e.inside.iter().for_each(|c| write_plain(c, &mut t));
                    tidy_lines(&t)
                }
                "html" => source(e),
                name => match e.attrs.iter().find(|(k, _)| k == name) {
                    Some((_, v)) => v.clone(),
                    None => return,
                },
            };
            out.push(text);
        });
    }
    out
}

fn find<'a>(e: &'a Element, steps: &[(bool, &str)], path: &mut Vec<&'a Element>, found: &mut impl FnMut(&Element)) {
    for (i, child) in e.inside.iter().enumerate().filter(|(_, c)| !c.tag.is_empty()) {
        path.push(child);
        let nth = e.inside[..=i].iter().filter(|c| !c.tag.is_empty()).count();
        if matches_path(path, steps, nth) {
            found(child);
        }
        find(child, steps, path, found);
        path.pop();
    }
}

fn matches_path(path: &[&Element], steps: &[(bool, &str)], nth: usize) -> bool {
    let (Some((last, before)), Some(((direct, rule), rules))) = (path.split_last(), steps.split_last()) else { return steps.is_empty() };
    if !fits(last, rule, nth) {
        return false;
    }
    if rules.is_empty() {
        return true;
    }
    // Which place among its neighbours only counts for the part that is looked for.
    if *direct {
        matches_path(before, rules, 0)
    } else {
        (1..=before.len()).rev().any(|n| matches_path(&before[..n], rules, 0))
    }
}

/// One part of a CSS address: `tag#id.class[name=value]:nth-child(2)`.
fn fits(e: &Element, rule: &str, nth: usize) -> bool {
    let attr = |name: &str| e.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
    let end = rule.find(['#', '.', '[', ':']).unwrap_or(rule.len());
    let (tag, mut rest) = rule.split_at(end);
    if !tag.is_empty() && tag != "*" && !tag.eq_ignore_ascii_case(&e.tag) {
        return false;
    }
    while let Some(sign) = rest.chars().next() {
        rest = &rest[1..];
        if sign == '[' {
            let end = rest.find(']').unwrap_or(rest.len());
            let inner = &rest[..end];
            rest = rest.get(end + 1..).unwrap_or("");
            let ok = match inner.split_once('=') {
                None => attr(inner.trim()).is_some(),
                Some((name, want)) => {
                    let want = want.trim().trim_matches(['"', '\'']);
                    let (name, how) = match name.as_bytes().last() {
                        Some(c @ (b'^' | b'$' | b'*' | b'~')) => (&name[..name.len() - 1], *c),
                        _ => (name, b'='),
                    };
                    attr(name.trim()).is_some_and(|v| match how {
                        b'^' => v.starts_with(want),
                        b'$' => v.ends_with(want),
                        b'*' => v.contains(want),
                        b'~' => v.split_whitespace().any(|w| w == want),
                        _ => v == want,
                    })
                }
            };
            if !ok {
                return false;
            }
            continue;
        }
        let end = rest.find(['#', '.', '[', ':']).unwrap_or(rest.len());
        let name = &rest[..end];
        rest = &rest[end..];
        let ok = match sign {
            '#' => attr("id") == Some(name),
            '.' => attr("class").is_some_and(|c| c.split_whitespace().any(|w| w == name)),
            _ => match name {
                "first-child" => nth <= 1,
                n => n.strip_prefix("nth-child(").and_then(|n| n.trim_end_matches(')').trim().parse::<usize>().ok()).is_none_or(|n| nth == 0 || n == nth),
            },
        };
        if !ok {
            return false;
        }
    }
    true
}

fn source(e: &Element) -> String {
    if e.tag.is_empty() {
        return escape(&e.text);
    }
    let attrs: String = e.attrs.iter().map(|(k, v)| format!(" {k}=\"{}\"", escape(v))).collect();
    if LONE.contains(&e.tag.as_str()) {
        return format!("<{}{attrs}>", e.tag);
    }
    format!("<{}{attrs}>{}</{}>", e.tag, e.inside.iter().map(source).collect::<String>(), e.tag)
}

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

// ---- Markdown --------------------------------------------------------------------------------------

/// Markdown as HTML, for emails and pages: headings, lists, tables, quotes, code, links and emphasis.
pub fn html(markdown: &str) -> String {
    let mut out = String::new();
    let lines: Vec<&str> = markdown.lines().collect();
    let mut i = 0;
    let bullet = |l: &str| l.trim_start().strip_prefix(['-', '*', '+']).filter(|r| r.starts_with(' ')).map(|r| r.trim().to_string());
    let numbered = |l: &str| {
        let t = l.trim_start();
        let n = t.chars().take_while(char::is_ascii_digit).count();
        t[n..].strip_prefix(['.', ')']).filter(|r| n > 0 && r.starts_with(' ')).map(|r| r.trim().to_string())
    };
    let cells = |l: &str| l.trim().trim_matches('|').split('|').map(|c| c.trim().to_string()).collect::<Vec<_>>();
    while i < lines.len() {
        let line = lines[i];
        let t = line.trim();
        if t.is_empty() {
            i += 1;
        } else if let Some(fence) = ["```", "~~~"].into_iter().find(|f| t.starts_with(f)) {
            let end = lines[i + 1..].iter().position(|l| l.trim().starts_with(fence)).map_or(lines.len(), |n| i + 1 + n);
            out.push_str(&format!("<pre><code>{}</code></pre>\n", escape(&lines[i + 1..end].join("\n"))));
            i = end + 1;
        } else if let Some(level) = Some(t.chars().take_while(|c| *c == '#').count()).filter(|n| (1..=6).contains(n) && t[*n..].starts_with(' ')) {
            out.push_str(&format!("<h{level}>{}</h{level}>\n", spans(t[level..].trim())));
            i += 1;
        } else if t.len() >= 3 && ["-", "*", "_"].iter().any(|c| t.replace(' ', "").replace(c, "").is_empty()) {
            out.push_str("<hr>\n");
            i += 1;
        } else if t.starts_with('|') && lines.get(i + 1).is_some_and(|l| l.contains('-') && l.trim().chars().all(|c| "|-: ".contains(c))) {
            let row = |tag: &str, l: &str| format!("<tr>{}</tr>\n", cells(l).iter().map(|c| format!("<{tag}>{}</{tag}>", spans(c))).collect::<String>());
            out.push_str(&format!("<table>\n{}", row("th", line)));
            i += 2;
            while lines.get(i).is_some_and(|l| l.trim().starts_with('|')) {
                out.push_str(&row("td", lines[i]));
                i += 1;
            }
            out.push_str("</table>\n");
        } else if t.starts_with('>') {
            let mut inner = String::new();
            while let Some(l) = lines.get(i).and_then(|l| l.trim().strip_prefix('>')) {
                inner.push_str(l.strip_prefix(' ').unwrap_or(l));
                inner.push('\n');
                i += 1;
            }
            out.push_str(&format!("<blockquote>{}</blockquote>\n", html(&inner).trim()));
        } else if bullet(line).is_some() || numbered(line).is_some() {
            let tag = if bullet(line).is_some() { "ul" } else { "ol" };
            out.push_str(&format!("<{tag}>\n"));
            while let Some(item) = lines.get(i).and_then(|l| if tag == "ul" { bullet(l) } else { numbered(l) }) {
                out.push_str(&format!("<li>{}</li>\n", spans(&item)));
                i += 1;
            }
            out.push_str(&format!("</{tag}>\n"));
        } else {
            let from = i;
            i += 1;
            while lines.get(i).is_some_and(|l| {
                let l = l.trim();
                !l.is_empty() && !l.starts_with(['#', '>', '|']) && !l.starts_with("```") && bullet(l).is_none() && numbered(l).is_none()
            }) {
                i += 1;
            }
            let text: Vec<String> = lines[from..i].iter().map(|l| spans(l.trim())).collect();
            out.push_str(&format!("<p>{}</p>\n", text.join("<br>\n")));
        }
    }
    out
}

fn spans(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    'next: while !rest.is_empty() {
        for (mark, tag) in [("**", "strong"), ("__", "strong"), ("~~", "del"), ("`", "code"), ("*", "em")] {
            let Some(after) = rest.strip_prefix(mark) else { continue };
            // "2 * 3" and a lone star are not marks.
            if let Some(end) = after.find(mark).filter(|e| *e > 0 && !after.starts_with(' ') && !after[..*e].ends_with(' ')) {
                let inner = if tag == "code" { escape(&after[..end]) } else { spans(&after[..end]) };
                out.push_str(&format!("<{tag}>{inner}</{tag}>"));
                rest = &after[end + mark.len()..];
                continue 'next;
            }
        }
        let picture = rest.starts_with("![");
        if let Some(after) = rest.strip_prefix(if picture { "![" } else { "[" }) {
            if let Some((mid, end)) = after.find("](").and_then(|m| Some((m, m + 2 + after[m + 2..].find(')')?))) {
                let (label, url) = (&after[..mid], after[mid + 2..end].trim());
                let safe = ["https://", "http://", "mailto:", "tel:", "/"].iter().any(|p| url.starts_with(p));
                if safe && !label.contains('[') {
                    out.push_str(&if picture {
                        format!("<img src=\"{}\" alt=\"{}\">", escape(url), escape(label))
                    } else {
                        format!("<a href=\"{}\">{}</a>", escape(url), spans(label))
                    });
                    rest = &after[end + 1..];
                    continue;
                }
            }
        }
        if let Some(end) = rest.starts_with("http").then(|| rest.find(|c: char| c.is_whitespace() || "<>\"".contains(c)).unwrap_or(rest.len())) {
            let url = rest[..end].trim_end_matches(['.', ',', ')', ';', ':', '!', '?']);
            if url.starts_with("https://") || url.starts_with("http://") {
                out.push_str(&format!("<a href=\"{0}\">{0}</a>", escape(url)));
                rest = &rest[url.len()..];
                continue;
            }
        }
        let c = rest.chars().next().unwrap_or(' ');
        out.push_str(&escape(&rest[..c.len_utf8()]));
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// A feed (RSS or Atom) as a list of `{title, link, text, date, id}`.
pub fn feed(xml: &str) -> Vec<Value> {
    let doc = read_xml(xml);
    let channel = ["rss", "rdf:RDF", "feed"].iter().map(|k| &doc[*k]).find(|v| !v.is_null()).unwrap_or(&Value::Null);
    let items = [&channel["channel"]["item"], &channel["item"], &channel["entry"]].into_iter().find(|v| !v.is_null()).map(list).unwrap_or_default();
    let text = |v: &Value| match v {
        Value::Object(o) => o.get("#text").map(to_text).unwrap_or_default(),
        Value::Array(_) => String::new(),
        v => to_text(v),
    };
    items
        .iter()
        .map(|i| {
            let first = |names: &[&str]| names.iter().map(|n| text(&i[*n])).find(|t| !t.trim().is_empty()).unwrap_or_default();
            let mut link = first(&["link"]);
            if link.is_empty() {
                let links = list(&i["link"]);
                let own = links.iter().find(|l| matches!(l["@rel"].as_str(), None | Some("alternate"))).or(links.first());
                link = own.map(|l| to_text(&l["@href"])).unwrap_or_default();
            }
            let id = first(&["guid", "id"]);
            json!({
                "title": plain(&first(&["title"])),
                "link": link.trim(),
                "text": plain(&first(&["content:encoded", "content", "description", "summary"])),
                "date": first(&["pubDate", "published", "updated", "dc:date"]),
                "id": if id.is_empty() { link.trim().to_string() } else { id },
            })
        })
        .filter(|i| !is_empty(&i["title"]) || !is_empty(&i["text"]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_and_back() {
        let v = rows(read_csv("Name;Seats;Phone\nDome;60;0801234567\n\"A; B\";12.5;\n;;\n"));
        assert_eq!(v, json!([{ "Name": "Dome", "Seats": 60, "Phone": "0801234567" }, { "Name": "A; B", "Seats": 12.5, "Phone": "" }]));
        assert_eq!(write_csv(&lines(&v)), "\u{FEFF}Name,Seats,Phone\r\nDome,60,0801234567\r\n\"A; B\",12.5,\r\n");
        assert_eq!(rows(read_csv("a,a,\n1,2,3")), json!([{ "a": 1, "a_2": 2, "column_3": 3 }]));
        assert_eq!(rows(vec![]), json!([]));
        assert_eq!(lines(&json!([[1, "x"], [2, "y"]])), [["1", "x"], ["2", "y"]]);
        assert_eq!(rows(read_csv("n\n12345678901234567890\n1e5\n-3\n+4"))[0]["n"], "12345678901234567890", "long numbers keep all their digits");
    }

    #[test]
    fn xml_as_data() {
        let v = read_xml("<?xml version=\"1.0\"?><!-- x --><shop open='yes'><item id=\"1\">Tea &amp; milk</item><item id=\"2\"><![CDATA[<b>]]></item><empty/><name>Café &#8364;</name></shop>");
        assert_eq!(v["shop"]["item"], json!([{ "@id": "1", "#text": "Tea & milk" }, { "@id": "2", "#text": "<b>" }]));
        assert_eq!((&v["shop"]["@open"], &v["shop"]["empty"], &v["shop"]["name"]), (&json!("yes"), &json!(""), &json!("Café €")));
        assert_eq!(read_xml("no xml"), json!("no xml"));
        read_xml("<a <b> </c> <d e=\"");
    }

    #[test]
    fn pages_as_text() {
        let page = "<!doctype html><html><head><title>Hours</title><style>p{color:red}</style><script>if (a < b) alert('</p>')</script></head>
            <body><h1>Opening  hours</h1><p>We open at <b>9:30</b>.<p>Closed on:<ul><li>Monday<li>26&nbsp;January</ul><table><tr><th>Hall<th>Price<tr><td>Dome<td>75</table>a &lt; b</body></html>";
        assert_eq!(plain(page), "Hours\nOpening hours\nWe open at 9:30.\nClosed on:\n- Monday\n- 26 January\nHall | Price\nDome | 75\na < b");
        assert_eq!(plain("just text"), "just text");
    }

    #[test]
    fn parts_of_a_page() {
        let page = "<div id=list><article class='card big'><h2><a href='/1'>One</a></h2><span data-x='p'>10</span></article><article class=card><h2><a href='/2'>Two</a></h2><span>20</span></article></div><h2><a href='/3'>Three</a></h2>";
        assert_eq!(pick(page, "article h2 a", ""), ["One", "Two"]);
        assert_eq!(pick(page, "#list .card.big a", "@href"), ["/1"]);
        assert_eq!(pick(page, "h2 > a", "href"), ["/1", "/2", "/3"]);
        assert_eq!(pick(page, "div > a", ""), Vec::<String>::new());
        assert_eq!(pick(page, "span[data-x], h2 a[href$=\"3\"]", ""), ["10", "Three"]);
        assert_eq!(pick(page, "article:nth-child(2) span", ""), ["10", "20"], "only the last part may ask for a place");
        assert_eq!(pick(page, "article:nth-child(2)", "html"), ["<article class=\"card\"><h2><a href=\"/2\">Two</a></h2><span>20</span></article>"]);
    }

    #[test]
    fn markdown_as_html() {
        let text = "# Report\nAll *fine* & **good**.\nSee [us](https://x.org/a?b=1).\n\n- one\n- two `x<y`\n\n1. first\n\n| a | b |\n|---|--:|\n| 1 | 2 |\n\n> quoted\n\n```\n<b>\n```\n---\n[bad](javascript:x) https://y.org.";
        assert_eq!(
            html(text),
            "<h1>Report</h1>\n<p>All <em>fine</em> &amp; <strong>good</strong>.<br>\nSee <a href=\"https://x.org/a?b=1\">us</a>.</p>\n<ul>\n<li>one</li>\n<li>two <code>x&lt;y</code></li>\n</ul>\n<ol>\n<li>first</li>\n</ol>\n<table>\n<tr><th>a</th><th>b</th></tr>\n<tr><td>1</td><td>2</td></tr>\n</table>\n<blockquote><p>quoted</p></blockquote>\n<pre><code>&lt;b&gt;</code></pre>\n<hr>\n<p>[bad](javascript:x) <a href=\"https://y.org\">https://y.org</a>.</p>\n"
        );
    }

    #[test]
    fn feeds_of_both_kinds() {
        let rss = feed("<rss><channel><title>News</title><item><title>A &amp;amp; B</title><link>https://x.org/1</link><description><![CDATA[<p>Hello <b>you</b></p>]]></description><pubDate>Tue, 22 Dec 2026 10:00:00 GMT</pubDate><guid isPermaLink=\"false\">g1</guid></item></channel></rss>");
        assert_eq!(rss, [json!({ "title": "A & B", "link": "https://x.org/1", "text": "Hello you", "date": "Tue, 22 Dec 2026 10:00:00 GMT", "id": "g1" })]);
        let atom = feed("<feed xmlns='http://www.w3.org/2005/Atom'><entry><title>One</title><link rel='self' href='/s'/><link href='https://x.org/2'/><id>e1</id><updated>2026-12-22T10:00:00Z</updated><summary>Text</summary></entry></feed>");
        assert_eq!((&atom[0]["link"], &atom[0]["id"], &atom[0]["text"]), (&json!("https://x.org/2"), &json!("e1"), &json!("Text")));
        assert!(feed("nothing").is_empty());
    }
}
