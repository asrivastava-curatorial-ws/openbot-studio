//! Reading new emails from a mailbox, so that they can start a flow (IMAP).

use crate::api::{self, ApiDef, Blob, Vars};
use crate::app::App;
use crate::error::{Error, Result};
use crate::settings::Connection;
use crate::visitor::kind_of;
use axum::http::StatusCode;
use mail_parser::{MessageParser, MimeHeaders};
use openbot_core::engine::clip;
use openbot_core::expr::to_text;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

/// Emails taken in one go. The others come the next time.
const AT_ONCE: usize = 20;
const MAX_MAIL: usize = 30 << 20;

fn wrong(text: impl std::fmt::Display) -> Error {
    Error::new(StatusCode::BAD_GATEWAY, format!("The mailbox said: {text}"))
}

trait Line: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Line for T {}

struct Imap {
    line: BufReader<Box<dyn Line>>,
    tag: u32,
    /// Numbers of emails only mean something together with this.
    era: String,
}

/// One answer: lines, with the longer pieces that came along with them.
struct Part {
    text: String,
    bytes: Vec<Vec<u8>>,
}

fn quoted(s: &str) -> Result<String> {
    if s.contains(['\r', '\n', '\0']) {
        return Err(Error::bad("User names, passwords and folders can't have line breaks."));
    }
    Ok(format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")))
}

async fn encrypt(line: Box<dyn Line>, host: &str) -> Result<Box<dyn Line>> {
    let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|_| Error::bad("The mailbox's address isn't valid."))?;
    Ok(Box::new(tokio_rustls::TlsConnector::from(Arc::new(crate::tls::checked()?)).connect(name, line).await.map_err(wrong)?))
}

impl Imap {
    async fn open(v: &Vars) -> Result<Self> {
        let get = |k: &str| to_text(v.get(k).unwrap_or(&Value::Null));
        let (host, port, tls) = (get("host"), get("port"), get("tls"));
        if host.is_empty() {
            return Err(Error::bad("Enter the mailbox's address."));
        }
        let port: u16 = port.parse().map_err(|_| Error::bad("The port must be a number."))?;
        let line = tokio::time::timeout(Duration::from_secs(15), TcpStream::connect((host.as_str(), port)))
            .await
            .map_err(|_| wrong("no answer"))?
            .map_err(|_| wrong(format!("{host} isn't reachable")))?;
        let line: Box<dyn Line> = if tls == "tls" { encrypt(Box::new(line), &host).await? } else { Box::new(line) };
        let mut me = Self { line: BufReader::new(line), tag: 0, era: String::new() };
        let hello = me.read_part().await?.text;
        if !hello.starts_with("* OK") && !hello.starts_with("* PREAUTH") {
            return Err(wrong(clip(&hello, 200)));
        }
        if tls == "starttls" {
            me.ask("STARTTLS").await?;
            // The plain line goes on as an encrypted one; nothing may be left over from before.
            let line = me.line.into_inner();
            me = Self { line: BufReader::new(encrypt(line, &host).await?), ..me };
        }
        if get("login") == "token" {
            // RFC 9051 calls it an initial response. "\x01" stands between the parts.
            let who = format!("user={}\x01auth=Bearer {}\x01\x01", get("user"), get("password"));
            me.ask(&format!("AUTHENTICATE XOAUTH2 {}", openbot_core::expr::base64(who.as_bytes()))).await?;
        } else {
            me.ask(&format!("LOGIN {} {}", quoted(&get("user"))?, quoted(&get("password"))?)).await?;
        }
        let folder = get("folder");
        let about = me.ask(&format!("SELECT {}", quoted(if folder.is_empty() { "INBOX" } else { &folder })?)).await?;
        me.era = about.iter().find_map(|p| Some(p.text.split_once("UIDVALIDITY ")?.1.chars().take_while(char::is_ascii_digit).collect())).unwrap_or_default();
        Ok(me)
    }

    /// The numbers of the emails that nobody has read, oldest first, each with a mark to know it by.
    async fn waiting(&mut self) -> Result<Vec<(u32, String)>> {
        let found = self.ask("UID SEARCH UNSEEN").await?;
        let mut uids: Vec<u32> = found
            .iter()
            .filter_map(|p| p.text.strip_prefix("* SEARCH"))
            .flat_map(|t| t.split_whitespace().filter_map(|n| n.parse().ok()).collect::<Vec<u32>>())
            .collect();
        uids.sort_unstable();
        Ok(uids.into_iter().map(|u| (u, format!("{}/{u}", self.era))).collect())
    }

    /// Reads a line, and the pieces of a given length that belong to it.
    async fn read_part(&mut self) -> Result<Part> {
        let mut out = Part { text: String::new(), bytes: vec![] };
        loop {
            let mut raw = Vec::new();
            let n = (&mut self.line).take(1 << 20).read_until(b'\n', &mut raw).await.map_err(wrong)?;
            if n == 0 {
                return Err(wrong("it closed the connection"));
            }
            let line = String::from_utf8_lossy(&raw).trim_end().to_string();
            // `… {1234}` announces that many bytes.
            let size = line.strip_suffix('}').and_then(|l| l.rsplit_once('{')).and_then(|(_, n)| n.trim_end_matches('+').parse::<usize>().ok());
            out.text.push_str(&line);
            let Some(size) = size else { return Ok(out) };
            if size > MAX_MAIL {
                return Err(wrong("an email is too large"));
            }
            let mut piece = vec![0; size];
            self.line.read_exact(&mut piece).await.map_err(wrong)?;
            out.bytes.push(piece);
        }
    }

    async fn ask(&mut self, command: &str) -> Result<Vec<Part>> {
        self.tag += 1;
        let tag = format!("a{}", self.tag);
        self.line.get_mut().write_all(format!("{tag} {command}\r\n").as_bytes()).await.map_err(wrong)?;
        self.line.get_mut().flush().await.map_err(wrong)?;
        let mut out = Vec::new();
        loop {
            let part = self.read_part().await?;
            if part.text.starts_with("+ ") {
                // It explains why a token isn't good, and says no once we have taken note.
                self.line.get_mut().write_all(b"\r\n").await.map_err(wrong)?;
                self.line.get_mut().flush().await.map_err(wrong)?;
                continue;
            }
            if let Some(end) = part.text.strip_prefix(&format!("{tag} ")) {
                if end.to_uppercase().starts_with("OK") {
                    return Ok(out);
                }
                return Err(wrong(clip(end, 300)));
            }
            out.push(part);
        }
    }
}

/// An email as flows see it. Files are kept by `keep`.
pub struct Letter {
    pub uid: u32,
    pub mark: String,
    pub about: Value,
    pub files: Vec<Blob>,
}

/// Emails that nobody has read, without those that are known already. Gives the marks of all that it left
/// unread as well when `only_marks` is set, and then fetches none.
pub async fn unread(app: &App, conn: &Connection, only_marks: bool, known: impl Fn(&str) -> bool) -> Result<(Vec<String>, Vec<Letter>)> {
    let def = app.api(&conn.api)?;
    let v = api::values(app, &def, conn).await;
    let work = async {
        let mut line = Imap::open(&v).await?;
        let new: Vec<(u32, String)> = line.waiting().await?.into_iter().filter(|(_, mark)| !known(mark)).collect();
        let (mut marks, mut out) = (Vec::new(), Vec::new());
        if only_marks {
            marks = new.into_iter().map(|n| n.1).collect();
        } else {
            for (uid, mark) in new.into_iter().take(AT_ONCE) {
                let about = line.ask(&format!("UID FETCH {uid} (RFC822.SIZE)")).await?;
                let size = about
                    .iter()
                    .find_map(|p| p.text.split_once("RFC822.SIZE ")?.1.chars().take_while(char::is_ascii_digit).collect::<String>().parse::<usize>().ok())
                    .unwrap_or(0);
                if size > MAX_MAIL {
                    tracing::warn!("an email of {size} bytes was left alone");
                    marks.push(mark);
                    continue;
                }
                let got = line.ask(&format!("UID FETCH {uid} (UID BODY.PEEK[])")).await?;
                if let Some(raw) = got.into_iter().find_map(|p| p.bytes.into_iter().next()) {
                    out.push(Letter { mark, ..read(uid, &raw) });
                }
            }
        }
        let _ = line.ask("LOGOUT").await;
        Ok((marks, out))
    };
    let done = tokio::time::timeout(Duration::from_secs(120), work).await.map_err(|_| wrong("it took too long"))?;
    done.map_err(|e: Error| Error { text: api::mask(&e.text, &def, &v), ..e })
}

/// Marks emails as read.
pub async fn seen(app: &App, conn: &Connection, uids: &[u32]) -> Result<()> {
    let def = app.api(&conn.api)?;
    let v = api::values(app, &def, conn).await;
    if uids.is_empty() || v.get("after").is_some_and(|a| a == "nothing") {
        return Ok(());
    }
    let mut line = Imap::open(&v).await?;
    let list = uids.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
    line.ask(&format!("UID STORE {list} +FLAGS.SILENT (\\Seen)")).await?;
    let _ = line.ask("LOGOUT").await;
    Ok(())
}

/// For the test button.
pub async fn about(app: &App, def: &ApiDef, conn: &Connection) -> Result<String> {
    let v = api::values(app, def, conn).await;
    let mut line = tokio::time::timeout(Duration::from_secs(30), Imap::open(&v)).await.map_err(|_| wrong("no answer"))??;
    let n = line.waiting().await?.len();
    let _ = line.ask("LOGOUT").await;
    Ok(format!("Connected. {n} unread."))
}

fn read(uid: u32, raw: &[u8]) -> Letter {
    let Some(m) = MessageParser::default().parse(raw) else {
        return Letter { uid, mark: String::new(), about: json!({ "id": uid.to_string(), "subject": "", "text": String::from_utf8_lossy(raw) }), files: vec![] };
    };
    let people = |a: Option<&mail_parser::Address>| -> Vec<Value> {
        a.into_iter().flat_map(|a| a.iter()).filter_map(|p| Some(json!({ "name": p.name().unwrap_or(""), "email": p.address()? }))).collect()
    };
    let (from, to) = (people(m.from()), people(m.to()));
    let html = m.body_html(0).map(|h| h.into_owned()).unwrap_or_default();
    let text = m.body_text(0).map(|t| t.replace("\r\n", "\n")).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| openbot_core::convert::plain(&html));
    let files = m
        .attachments()
        .map(|a| {
            let name = a.attachment_name().unwrap_or("file").to_string();
            let bytes = a.contents().to_vec();
            Blob { mime: kind_of(&bytes, &name), name, bytes: bytes.into() }
        })
        .collect();
    let about = json!({
        "id": m.message_id().map_or_else(|| uid.to_string(), String::from),
        "from": from.first().map(|p| p["email"].clone()).unwrap_or_default(),
        "name": from.first().map(|p| p["name"].clone()).unwrap_or_default(),
        "to": to,
        "subject": m.subject().unwrap_or(""),
        "date": m.date().map(|d| d.to_rfc3339()).unwrap_or_default(),
        "text": text.trim(),
        "html": clip(&html, 200_000),
    });
    Letter { uid, mark: String::new(), about, files }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emails_as_data() {
        let raw = concat!(
            "From: =?UTF-8?B?4LKG4LK24LK+?= <asha@example.org>\r\nTo: Museum <info@example.org>, b@example.org\r\nSubject: =?UTF-8?Q?Group_visit_=E2=80=93_40?=\r\n",
            "Date: Tue, 22 Dec 2026 10:00:00 +0530\r\nMessage-ID: <m1@example.org>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"x\"\r\n\r\n",
            "--x\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nWe are 40.\r\n--x\r\nContent-Type: text/csv; name=\"names.csv\"\r\nContent-Disposition: attachment; filename=\"names.csv\"\r\nContent-Transfer-Encoding: base64\r\n\r\nbmFtZQpSYXZpCg==\r\n--x--\r\n"
        );
        let l = read(7, raw.as_bytes());
        assert_eq!(
            (&l.about["from"], &l.about["name"], &l.about["subject"], &l.about["text"]),
            (&json!("asha@example.org"), &json!("ಆಶಾ"), &json!("Group visit – 40"), &json!("We are 40."))
        );
        assert_eq!(
            (l.about["to"][1]["email"].as_str(), l.about["id"].as_str(), l.files[0].name.as_str(), &l.files[0].bytes[..]),
            (Some("b@example.org"), Some("m1@example.org"), "names.csv", &b"name\nRavi\n"[..])
        );
        assert_eq!(read(1, b"Subject: x\r\n\r\n<p>").about["subject"], "x");
        assert_eq!(quoted("a\"b\\").unwrap(), "\"a\\\"b\\\\\"");
        assert!(quoted("a\r\nb").is_err());
    }
}
