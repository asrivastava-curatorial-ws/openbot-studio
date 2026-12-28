//! Sending email: through an SMTP server, or a service described by an API definition.

use crate::api::{self, Files};
use crate::app::App;
use crate::error::{Error, Result};
use crate::settings::Connection;
use lettre::message::header::ContentType;
use lettre::message::{Attachment, Mailbox, MultiPart};
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use serde_json::Value;
use std::time::Duration;

pub struct Mail<'a> {
    pub to: &'a str,
    pub reply_to: &'a str,
    pub subject: &'a str,
    pub text: &'a str,
    /// The text is Markdown.
    pub rich: bool,
    pub files: Vec<api::Blob>,
}

/// The connection that sends mail: the chosen one, or the first.
pub fn connection(app: &App) -> Option<Connection> {
    let s = app.settings();
    let sends = |c: &&Connection| c.enabled && app.api(&c.api).is_ok_and(|d| d.kind == "email");
    s.connection(&s.mailer).filter(sends).or_else(|| s.connections.iter().find(sends)).cloned()
}

fn mailbox(s: &str) -> Result<Mailbox> {
    s.trim().parse().map_err(|_| Error::bad(format!("\"{}\" isn't an email address.", s.trim())))
}

pub fn addresses(list: &str) -> Vec<&str> {
    list.split([',', ';']).map(str::trim).filter(|a| !a.is_empty()).collect()
}

pub async fn send(app: &App, mail: Mail<'_>) -> Result<()> {
    let conn = connection(app).ok_or_else(|| Error::bad("Sending email isn't set up. An owner can add a mail server in Settings, Email."))?;
    send_with(app, &conn, mail).await
}

pub async fn send_with(app: &App, conn: &Connection, mail: Mail<'_>) -> Result<()> {
    let def = app.api(&conn.api)?;
    let vars = api::values(app, &def, conn).await;
    let to = addresses(mail.to);
    if to.is_empty() || to.len() > 20 {
        return Err(Error::bad("Give between 1 and 20 email addresses."));
    }
    let boxes = to.iter().map(|a| mailbox(a)).collect::<Result<Vec<_>>>()?;
    if def.calls.contains_key("send") {
        let mut vars = vars;
        vars.insert("to".into(), boxes.iter().map(|b| Value::from(b.email.to_string())).collect());
        vars.insert("replyTo".into(), mail.reply_to.trim().into());
        vars.insert("subject".into(), mail.subject.into());
        vars.insert("text".into(), mail.text.into());
        vars.insert("html".into(), page(&mail).into());
        let files = mail.files.iter().map(|f| serde_json::json!({ "name": f.name, "mime": f.mime, "data": openbot_core::expr::base64(&f.bytes) }));
        vars.insert("files".into(), files.collect());
        return api::call(app, def.call("send")?, &vars, Files::new()).await.map(|_| ()).map_err(|e| Error { text: api::mask(&e.text, &def, &vars), ..e });
    }
    let get = |k: &str| vars.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let mut message = Message::builder().from(mailbox(&get("from"))?).subject(mail.subject.trim());
    for b in boxes {
        message = message.to(b);
    }
    if !mail.reply_to.trim().is_empty() {
        message = message.reply_to(mailbox(mail.reply_to)?);
    }
    let mut body = MultiPart::alternative_plain_html(if mail.rich { unmarked(mail.text) } else { mail.text.to_string() }, page(&mail));
    if !mail.files.is_empty() {
        body = MultiPart::mixed().multipart(body);
        for f in mail.files {
            let kind = ContentType::parse(&f.mime).unwrap_or(ContentType::TEXT_PLAIN);
            body = body.singlepart(Attachment::new(f.name).body(f.bytes.to_vec(), kind));
        }
    }
    let message = message.multipart(body).map_err(|e| Error::bad(e.to_string()))?;
    transport(&vars)?.send(message).await.map_err(problem)?;
    Ok(())
}

type Transport = AsyncSmtpTransport<Tokio1Executor>;

fn transport(vars: &api::Vars) -> Result<Transport> {
    let get = |k: &str| vars.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let (host, port) = (get("host"), get("port"));
    if host.is_empty() {
        return Err(Error::bad("Enter the mail server's address."));
    }
    let tls = || TlsParameters::new(host.clone()).map_err(|e| Error::bad(e.to_string()));
    let (tls, usual) = match get("security").as_str() {
        "none" => (Tls::None, 25),
        "tls" => (Tls::Wrapper(tls()?), 465),
        _ => (Tls::Required(tls()?), 587),
    };
    let port = if port.is_empty() { usual } else { port.parse().map_err(|_| Error::bad("The port must be a number."))? };
    let mut t = Transport::builder_dangerous(&host).port(port).tls(tls).timeout(Some(Duration::from_secs(20)));
    if !get("user").is_empty() {
        t = t.credentials(Credentials::new(get("user"), get("password")));
    }
    if get("login") == "token" {
        t = t.authentication(vec![Mechanism::Xoauth2]);
    }
    Ok(t.build())
}

fn problem(e: lettre::transport::smtp::Error) -> Error {
    let text = std::error::Error::source(&e).map_or_else(|| e.to_string(), |s| format!("{e}: {s}"));
    Error::new(axum::http::StatusCode::BAD_GATEWAY, format!("The mail server didn't take the message: {}", openbot_core::engine::clip(&text, 300)))
}

/// Signs in to the mail server without sending anything.
pub async fn test(vars: &api::Vars) -> Result<String> {
    let get = |k: &str| vars.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    mailbox(&get("from"))?;
    let ok = transport(vars)?.test_connection().await.map_err(problem)?;
    if !ok {
        return Err(Error::bad("The mail server closed the connection."));
    }
    Ok("Connected".into())
}

/// Markdown for programs that show plain text: links with their address, and no stars around words.
fn unmarked(text: &str) -> String {
    let rules = [(r"\[(https?://[^\]\s]+)\]\([^)\s]+\)", "$1"), (r"\[([^\]\n]+)\]\(([^)\s]+)\)", "$1: $2"), (r"\*\*([^*\n]+)\*\*", "$1"), (r"(?m)^#{1,6}\s+", "")];
    rules.iter().fold(text.to_string(), |t, (pattern, to)| openbot_core::expr::regex(pattern).map(|r| r.replace_all(&t, *to).into_owned()).unwrap_or(t))
}

/// The email as a web page.
fn page(mail: &Mail) -> String {
    if !mail.rich {
        return html(mail.text);
    }
    let body = openbot_core::convert::html(mail.text);
    // Mail programs only know styles that stand right where they apply.
    let body = body
        .replace("<table>", "<table style=\"border-collapse:collapse\">")
        .replace("<th>", "<th style=\"border:1px solid #ccc;padding:4px 8px;text-align:start;background:#f3f4f6\">")
        .replace("<td>", "<td style=\"border:1px solid #ccc;padding:4px 8px\">")
        .replace("<pre>", "<pre style=\"background:#f3f4f6;padding:10px;white-space:pre-wrap\">");
    format!("<div dir=\"auto\" style=\"font-family:sans-serif;font-size:15px;line-height:1.5\">{body}</div>")
}

/// The text as a simple web page, with working links and in the right direction.
fn html(text: &str) -> String {
    let safe = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let mut out = String::new();
    for (i, line) in safe.split('\n').enumerate() {
        if i > 0 {
            out.push_str("<br>\n");
        }
        for (n, word) in line.split(' ').enumerate() {
            if n > 0 {
                out.push(' ');
            }
            let link = word.trim_end_matches(['.', ',', ')', ';', '!', '?']);
            if link.starts_with("https://") || link.starts_with("http://") {
                out.push_str(&format!("<a href=\"{link}\">{link}</a>{}", &word[link.len()..]));
            } else {
                out.push_str(word);
            }
        }
    }
    format!("<div dir=\"auto\" style=\"font-family:sans-serif;font-size:15px;line-height:1.5\">{out}</div>")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mail_as_a_page() {
        let page = html("Hi <b>\nSee https://example.org/a?b=1&c=2.");
        assert!(page.contains("Hi &lt;b&gt;<br>\nSee <a href=\"https://example.org/a?b=1&amp;c=2\">https://example.org/a?b=1&amp;c=2</a>."), "{page}");
        assert_eq!(addresses("a@x.org; b@x.org,"), ["a@x.org", "b@x.org"]);
        assert_eq!(unmarked("# Hi\n**Bold**, [here](https://x.org/a) and [https://y.org](https://y.org)."), "Hi\nBold, here: https://x.org/a and https://y.org.");
        assert!(mailbox("VITM <info@example.org>").is_ok() && mailbox("nobody").is_err());
    }
}
