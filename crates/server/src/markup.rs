//! Bold, italics, code and links, the way each messaging service writes them. Bots are written in
//! Markdown, like model replies.

/// Writes Markdown in a service's own style: markdown, html, whatsapp, slack, or plain text.
pub fn write(text: &str, style: &str) -> String {
    if style == "markdown" {
        return text.to_string();
    }
    let mut out = String::new();
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let trimmed = line.trim_start();
        let level = trimmed.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&level) && trimmed[level..].starts_with(' ') {
            // A heading becomes a bold line.
            out.push_str(&wrap("**", &spans(trimmed[level..].trim(), style), style));
            continue;
        }
        let item = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* "));
        match item {
            Some(rest) => out.push_str(&format!("• {}", spans(rest, style))),
            None => out.push_str(&spans(line, style)),
        }
    }
    out
}

fn escape(s: &str, style: &str) -> String {
    match style {
        "html" => s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"),
        "slack" => s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"),
        _ => s.to_string(),
    }
}

fn wrap(mark: &str, inner: &str, style: &str) -> String {
    let (a, b) = match (style, mark) {
        ("html", "**") => ("<b>", "</b>"),
        ("html", "*") => ("<i>", "</i>"),
        ("html", "~~") => ("<s>", "</s>"),
        ("html", "`") => ("<code>", "</code>"),
        ("whatsapp" | "slack", "**") => ("*", "*"),
        ("whatsapp" | "slack", "*") => ("_", "_"),
        ("whatsapp" | "slack", "~~") => ("~", "~"),
        ("whatsapp", "`") | ("slack", "`") => ("`", "`"),
        _ => ("", ""),
    };
    format!("{a}{inner}{b}")
}

pub fn link(label: &str, url: &str, style: &str) -> String {
    let label = label.trim();
    let bare = label.is_empty() || label == url;
    match style {
        "html" => format!("<a href=\"{}\">{}</a>", escape(url, style).replace('"', "&quot;"), escape(if bare { url } else { label }, style)),
        "slack" => {
            if bare {
                format!("<{url}>")
            } else {
                format!("<{url}|{}>", escape(label, style).replace('|', " "))
            }
        }
        "markdown" if !bare => format!("[{label}]({url})"),
        _ if bare => url.to_string(),
        _ => format!("{label}: {url}"),
    }
}

fn spans(s: &str, style: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    'next: while !rest.is_empty() {
        for mark in ["**", "__", "~~", "`", "*"] {
            let Some(after) = rest.strip_prefix(mark) else { continue };
            // "2 * 3" and a lone star are not marks.
            let end = after.find(mark).filter(|e| *e > 0 && !after.starts_with(' ') && !after[..*e].ends_with(' '));
            if let Some(end) = end {
                let inner = if mark == "`" { escape(&after[..end], style) } else { spans(&after[..end], style) };
                out.push_str(&wrap(if mark == "__" { "**" } else { mark }, &inner, style));
                rest = &after[end + mark.len()..];
                continue 'next;
            }
        }
        if let Some(after) = rest.strip_prefix('[') {
            let found = after.find("](").and_then(|m| Some((m, m + 2 + after[m + 2..].find(')')?)));
            if let Some((mid, end)) = found.filter(|(m, _)| !after[..*m].contains('[')) {
                let url = &after[mid + 2..end];
                if url.starts_with("http") || url.starts_with("mailto:") || url.starts_with("tel:") {
                    out.push_str(&link(&after[..mid], url, style));
                    rest = &after[end + 1..];
                    continue;
                }
            }
        }
        let c = rest.chars().next().unwrap_or(' ');
        out.push_str(&escape(&rest[..c.len_utf8()], style));
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// Divides a long message where a paragraph, sentence or word ends. 0 means no limit.
pub fn pieces(text: &str, limit: usize) -> Vec<String> {
    if limit == 0 || text.chars().count() <= limit {
        return vec![text.to_string()];
    }
    let mut out = Vec::new();
    let mut rest = text;
    while rest.chars().count() > limit {
        let end = rest.char_indices().nth(limit).map_or(rest.len(), |x| x.0);
        let window = &rest[..end];
        let half = window.len() / 2;
        let ends = |marks: &[&str]| marks.iter().filter_map(|m| window.rfind(m).map(|i| i + m.len())).max().filter(|i| *i > half);
        let cut = ends(&["\n\n"]).or_else(|| ends(&["\n"])).or_else(|| ends(&[". ", "? ", "! ", "। ", "॥ ", "。", "؟ ", "۔ "])).or_else(|| ends(&[" "])).unwrap_or(end);
        out.push(rest[..cut].trim().to_string());
        rest = rest[cut..].trim_start();
    }
    if !rest.is_empty() {
        out.push(rest.to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_service_gets_its_own_marks() {
        let text = "# Hours\n- **Open** 9 *to* 6 & more\nSee [the page](https://x.org/a?b=1&c=2), 2 * 3 * 4";
        assert_eq!(write(text, "html"), "<b>Hours</b>\n• <b>Open</b> 9 <i>to</i> 6 &amp; more\nSee <a href=\"https://x.org/a?b=1&amp;c=2\">the page</a>, 2 * 3 * 4");
        assert_eq!(write(text, "whatsapp"), "*Hours*\n• *Open* 9 _to_ 6 & more\nSee the page: https://x.org/a?b=1&c=2, 2 * 3 * 4");
        assert_eq!(write(text, "slack"), "*Hours*\n• *Open* 9 _to_ 6 &amp; more\nSee <https://x.org/a?b=1&c=2|the page>, 2 * 3 * 4");
        assert_eq!(write(text, ""), "Hours\n• Open 9 to 6 & more\nSee the page: https://x.org/a?b=1&c=2, 2 * 3 * 4");
        assert_eq!(write("**a", "html"), "**a");
        assert_eq!(write("<script>", "html"), "&lt;script&gt;");
    }

    #[test]
    fn long_messages_are_divided_at_good_places() {
        let text = "One two three. Four five six. Seven eight nine.";
        assert_eq!(pieces(text, 30), ["One two three. Four five six.", "Seven eight nine."]);
        assert_eq!(pieces("ಅಆಇಈಉ", 2), ["ಅಆ", "ಇಈ", "ಉ"]);
        assert_eq!(pieces(text, 0).len(), 1);
    }
}
