//! Asking databases: PostgreSQL, MySQL and SQLite files. Values never become part of the query itself.

use crate::api::{self, ApiDef, Vars};
use crate::app::App;
use crate::error::{Error, Result};
use crate::settings::Connection;
use axum::http::StatusCode;
use openbot_core::expr::to_text;
use serde_json::{json, Map, Value};
use std::error::Error as _;
use std::time::Duration;

fn wrong(text: impl std::fmt::Display) -> Error {
    Error::new(StatusCode::BAD_GATEWAY, format!("The database said: {text}"))
}

/// Runs one query, and gives its rows, or how many rows it changed.
pub async fn ask(app: &App, conn: &Connection, query: &str, values: &Map<String, Value>, top: usize) -> Result<Value> {
    ask_as(app, &app.api(&conn.api)?, conn, query, values, top).await
}

async fn ask_as(app: &App, def: &ApiDef, conn: &Connection, query: &str, values: &Map<String, Value>, top: usize) -> Result<Value> {
    let v = api::values(app, def, conn).await;
    let query = query.trim().trim_end_matches(';').trim();
    if query.is_empty() {
        return Err(Error::bad("Write what to ask the database."));
    }
    let work = async {
        match def.speaks.as_str() {
            "sqlite" => sqlite(app, &v, query, values, top).await,
            "mysql" => mysql(&v, query, values, top).await,
            _ => postgres(&v, query, values, top).await,
        }
    };
    let done = tokio::time::timeout(Duration::from_secs(120), work).await.map_err(|_| wrong("it took longer than two minutes"))?;
    done.map_err(|e| Error { text: api::mask(&e.text, def, &v), ..e })
}

/// For the test button.
pub async fn about(app: &App, def: &ApiDef, conn: &Connection) -> Result<String> {
    let got = ask_as(app, def, conn, "SELECT 1 AS ok", &Map::new(), 1).await?;
    if got[0]["ok"] != 1 {
        return Err(wrong("it answered something odd"));
    }
    Ok("Connected.".into())
}

/// Puts the database's own marks where the query says `:name`, and tells which values belong there. What is
/// between quotes or in a comment stays as it is, and so does `::`.
fn bind(query: &str, values: &Map<String, Value>, mark: impl Fn(usize) -> String) -> Result<(String, Vec<Value>)> {
    let (mut out, mut order): (String, Vec<Value>) = (String::new(), Vec::new());
    let chars: Vec<char> = query.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        let until = |from: usize, end: &str| {
            let end: Vec<char> = end.chars().collect();
            (from..chars.len()).find(|n| chars[*n..].starts_with(&end)).map_or(chars.len(), |n| n + end.len())
        };
        let skip = match (c, next) {
            ('\'' | '"' | '`', _) => Some(until(i + 1, &c.to_string())),
            ('-', Some('-')) => Some(until(i, "\n")),
            ('/', Some('*')) => Some(until(i, "*/")),
            (':', Some(':')) => Some(i + 2),
            _ => None,
        };
        if let Some(end) = skip {
            out.extend(&chars[i..end]);
            i = end;
            continue;
        }
        if c == ':' && next.is_some_and(|n| n.is_alphabetic() || n == '_') {
            let name: String = chars[i + 1..].iter().take_while(|c| c.is_alphanumeric() || **c == '_').collect();
            i += 1 + name.chars().count();
            let v = values.get(&name).ok_or_else(|| Error::bad(format!("The query needs a value for :{name}.")))?;
            order.push(v.clone());
            out.push_str(&mark(order.len()));
            continue;
        }
        out.push(c);
        i += 1;
    }
    Ok((out, order))
}

fn get(v: &Vars, key: &str) -> String {
    to_text(v.get(key).unwrap_or(&Value::Null))
}

fn read_only(v: &Vars) -> bool {
    get(v, "readOnly") != "no"
}

// ---- SQLite ----------------------------------------------------------------------------------------

async fn sqlite(app: &App, v: &Vars, query: &str, values: &Map<String, Value>, top: usize) -> Result<Value> {
    use rusqlite::types::{Value as Cell, ValueRef};
    use rusqlite::{Connection as Db, OpenFlags};
    let path = std::path::PathBuf::from(get(v, "file"));
    // Our own database holds passwords and conversations.
    if path.canonicalize().is_ok_and(|p| p.starts_with(app.folders().projects.canonicalize().unwrap_or_default())) {
        return Err(Error::bad("OpenBot's own database can't be used here."));
    }
    let flags = if read_only(v) { OpenFlags::SQLITE_OPEN_READ_ONLY } else { OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE };
    let (query, order) = bind(query, values, |_| "?".into())?;
    tokio::task::spawn_blocking(move || {
        let db = Db::open_with_flags(&path, flags).map_err(wrong)?;
        db.busy_timeout(Duration::from_secs(10)).map_err(wrong)?;
        let cells: Vec<Cell> = order
            .into_iter()
            .map(|v| match v {
                Value::Null => Cell::Null,
                Value::Bool(b) => Cell::Integer(b.into()),
                Value::Number(n) => n.as_i64().map_or_else(|| Cell::Real(n.as_f64().unwrap_or(0.0)), Cell::Integer),
                v => Cell::Text(to_text(&v)),
            })
            .collect();
        let mut all = rusqlite::Batch::new(&db, &query);
        let mut q = all.next().map_err(wrong)?.ok_or_else(|| Error::bad("Write what to ask the database."))?;
        // SQLite would leave out whatever comes after the first one, without a word.
        if !matches!(all.next(), Ok(None)) {
            return Err(Error::bad("Write one command for each step."));
        }
        if q.column_count() == 0 {
            return q.execute(rusqlite::params_from_iter(cells)).map(Value::from).map_err(wrong);
        }
        let names: Vec<String> = q.column_names().into_iter().map(String::from).collect();
        let mut rows = q.query(rusqlite::params_from_iter(cells)).map_err(wrong)?;
        let mut out = Vec::new();
        while let Some(r) = rows.next().map_err(wrong)? {
            if out.len() >= top {
                break;
            }
            let mut row = Map::new();
            for (i, name) in names.iter().enumerate() {
                let cell = match r.get_ref(i).map_err(wrong)? {
                    ValueRef::Null => Value::Null,
                    ValueRef::Integer(n) => n.into(),
                    ValueRef::Real(f) => json!(f),
                    ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned().into(),
                    ValueRef::Blob(b) => openbot_core::expr::base64(b).into(),
                };
                row.insert(name.clone(), cell);
            }
            out.push(row.into());
        }
        Ok(Value::Array(out))
    })
    .await?
}

// ---- PostgreSQL ------------------------------------------------------------------------------------

/// A value as text, which the server turns into whatever the place needs.
#[derive(Debug)]
struct AsText(Option<String>);

impl tokio_postgres::types::ToSql for AsText {
    fn to_sql(
        &self,
        _: &tokio_postgres::types::Type,
        out: &mut bytes::BytesMut,
    ) -> std::result::Result<tokio_postgres::types::IsNull, Box<dyn std::error::Error + Sync + Send>> {
        match &self.0 {
            None => Ok(tokio_postgres::types::IsNull::Yes),
            Some(t) => {
                out.extend_from_slice(t.as_bytes());
                Ok(tokio_postgres::types::IsNull::No)
            }
        }
    }
    fn accepts(_: &tokio_postgres::types::Type) -> bool {
        true
    }
    fn encode_format(&self, _: &tokio_postgres::types::Type) -> tokio_postgres::types::Format {
        tokio_postgres::types::Format::Text
    }
    tokio_postgres::types::to_sql_checked!();
}

/// What the server said, rather than only that it said something.
fn told(e: tokio_postgres::Error) -> Error {
    match e.as_db_error() {
        Some(d) => wrong(format!("{}{}", d.message(), d.hint().map(|h| format!(" ({h})")).unwrap_or_default())),
        None => wrong(e.source().map_or_else(|| e.to_string(), |s| format!("{e}: {s}"))),
    }
}

async fn postgres(v: &Vars, query: &str, values: &Map<String, Value>, top: usize) -> Result<Value> {
    use tokio_postgres::config::SslMode;
    use tokio_postgres::types::ToSql;
    let mut config = tokio_postgres::Config::new();
    config
        .host(get(v, "host"))
        .dbname(get(v, "database"))
        .user(get(v, "user"))
        .password(get(v, "password"))
        .application_name("OpenBot Studio")
        .connect_timeout(Duration::from_secs(10));
    config.port(get(v, "port").parse().map_err(|_| Error::bad("The port must be a number."))?);
    let mode = get(v, "tls");
    config.ssl_mode(match mode.as_str() {
        "off" => SslMode::Disable,
        "require" => SslMode::Require,
        _ => SslMode::Prefer,
    });
    let (mut db, link) = config
        .connect(tokio_postgres_rustls::MakeRustlsConnect::new(if mode == "require" { crate::tls::checked()? } else { crate::tls::unchecked()? }))
        .await
        .map_err(told)?;
    let link = tokio::spawn(link);
    let work = async {
        let (query, order) = bind(query, values, |n| format!("${n}"))?;
        let order: Vec<AsText> = order.into_iter().map(|v| AsText(if v.is_null() { None } else { Some(to_text(&v)) })).collect();
        let given: Vec<&(dyn ToSql + Sync)> = order.iter().map(|v| v as _).collect();
        let t = db.build_transaction().read_only(read_only(v)).start().await.map_err(told)?;
        let q = t.prepare(&query).await.map_err(told)?;
        let out = if q.columns().is_empty() {
            Value::from(t.execute(&q, &given).await.map_err(told)?)
        } else {
            // The server itself writes every kind of value as JSON. Only a few commands can't be asked this way.
            let wrapped = format!("WITH openbot_rows AS ({query}) SELECT row_to_json(openbot_rows)::text FROM openbot_rows LIMIT {top}");
            let point = t.prepare(&wrapped).await;
            match point {
                Ok(q) => {
                    let rows = t.query(&q, &given).await.map_err(told)?;
                    rows.iter().map(|r| serde_json::from_str::<Value>(r.get(0)).unwrap_or_default()).collect()
                }
                Err(_) if given.is_empty() => {
                    t.rollback().await.map_err(told)?;
                    let rows = db.simple_query(&query).await.map_err(told)?;
                    let row = |r: &tokio_postgres::SimpleQueryRow| {
                        Value::Object(r.columns().iter().enumerate().map(|(i, c)| (c.name().to_string(), r.get(i).map_or(Value::Null, Value::from))).collect())
                    };
                    return Ok(rows.iter().filter_map(|m| if let tokio_postgres::SimpleQueryMessage::Row(r) = m { Some(row(r)) } else { None }).take(top).collect());
                }
                Err(e) => return Err(told(e)),
            }
        };
        t.commit().await.map_err(told)?;
        Ok(out)
    };
    let done = work.await;
    drop(db);
    link.abort();
    done
}

// ---- MySQL and MariaDB -----------------------------------------------------------------------------

async fn mysql(v: &Vars, query: &str, values: &Map<String, Value>, top: usize) -> Result<Value> {
    use mysql_async::consts::{ColumnFlags, ColumnType};
    use mysql_async::prelude::Queryable;
    use mysql_async::{OptsBuilder, Params, Row, SslOpts, Value as Cell};
    let told = |e: mysql_async::Error| match e {
        mysql_async::Error::Server(s) => wrong(s.message),
        e => wrong(e),
    };
    let mut opts = OptsBuilder::default()
        .ip_or_hostname(get(v, "host"))
        .tcp_port(get(v, "port").parse().map_err(|_| Error::bad("The port must be a number."))?)
        .db_name(Some(get(v, "database")))
        .user(Some(get(v, "user")))
        .pass(Some(get(v, "password")));
    if get(v, "tls") == "require" {
        opts = opts.ssl_opts(SslOpts::default());
    }
    let mut db = tokio::time::timeout(Duration::from_secs(15), mysql_async::Conn::new(opts)).await.map_err(|_| wrong("no answer"))?.map_err(told)?;
    if read_only(v) {
        db.query_drop("SET SESSION TRANSACTION READ ONLY").await.map_err(told)?;
    }
    let (query, order) = bind(query, values, |_| "?".into())?;
    let order: Vec<Cell> = order
        .into_iter()
        .map(|v| match v {
            Value::Null => Cell::NULL,
            Value::Bool(b) => Cell::Int(b.into()),
            Value::Number(n) => n.as_i64().map_or_else(|| Cell::Double(n.as_f64().unwrap_or(0.0)), Cell::Int),
            v => Cell::Bytes(to_text(&v).into_bytes()),
        })
        .collect();
    let mut got = db.exec_iter(query, if order.is_empty() { Params::Empty } else { Params::Positional(order) }).await.map_err(told)?;
    if got.columns_ref().is_empty() {
        let n = got.affected_rows();
        drop(got);
        let _ = db.disconnect().await;
        return Ok(n.into());
    }
    let mut out = Vec::new();
    while let Some(row) = got.next().await.map_err(told)? {
        if out.len() >= top {
            break;
        }
        let row: Row = row;
        let columns = row.columns();
        let mut doc = Map::new();
        for (c, cell) in columns.iter().zip(row.unwrap()) {
            let kind = c.column_type();
            let binary = c.flags().contains(ColumnFlags::BINARY_FLAG) && c.character_set() == 63;
            let value = match cell {
                Cell::NULL => Value::Null,
                Cell::Int(n) => n.into(),
                Cell::UInt(n) => n.into(),
                Cell::Float(f) => json!((f64::from(f) * 1e6).round() / 1e6),
                Cell::Double(f) => json!(f),
                Cell::Date(y, m, d, 0, 0, 0, 0) if kind == ColumnType::MYSQL_TYPE_DATE => format!("{y:04}-{m:02}-{d:02}").into(),
                Cell::Date(y, m, d, h, min, s, _) => format!("{y:04}-{m:02}-{d:02} {h:02}:{min:02}:{s:02}").into(),
                Cell::Time(minus, days, h, m, s, _) => format!("{}{:02}:{m:02}:{s:02}", if minus { "-" } else { "" }, u32::from(h) + days * 24).into(),
                Cell::Bytes(b) => match kind {
                    ColumnType::MYSQL_TYPE_NEWDECIMAL | ColumnType::MYSQL_TYPE_DECIMAL => {
                        let t = String::from_utf8_lossy(&b).into_owned();
                        t.parse::<f64>().map_or(t.into(), openbot_core::expr::num)
                    }
                    ColumnType::MYSQL_TYPE_JSON => serde_json::from_slice(&b).unwrap_or_default(),
                    ColumnType::MYSQL_TYPE_BLOB | ColumnType::MYSQL_TYPE_STRING | ColumnType::MYSQL_TYPE_VAR_STRING if binary && std::str::from_utf8(&b).is_err() => {
                        openbot_core::expr::base64(&b).into()
                    }
                    _ => String::from_utf8_lossy(&b).into_owned().into(),
                },
            };
            doc.insert(c.name_str().into_owned(), value);
        }
        out.push(doc.into());
    }
    drop(got);
    let _ = db.disconnect().await;
    Ok(Value::Array(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_stay_out_of_the_query() {
        let values = json!({ "name": "x'; DROP TABLE t;--", "n": 2 }).as_object().cloned().unwrap();
        let (q, order) = bind("SELECT a::text, ':name', \":n\" -- :name\nFROM t /* :n */ WHERE a = :name AND n>:n OR a=:name", &values, |n| format!("${n}")).unwrap();
        assert_eq!(q, "SELECT a::text, ':name', \":n\" -- :name\nFROM t /* :n */ WHERE a = $1 AND n>$2 OR a=$3");
        assert_eq!(order, [json!("x'; DROP TABLE t;--"), json!(2), json!("x'; DROP TABLE t;--")]);
        assert!(bind("SELECT :gone", &values, |_| "?".into()).unwrap_err().text.contains(":gone"));
        assert_eq!(bind("SELECT 'open", &values, |_| "?".into()).unwrap().0, "SELECT 'open");
        assert_eq!(bind("SELECT '12:30', a:b", &json!({ "b": 1 }).as_object().cloned().unwrap(), |_| "?".into()).unwrap().0, "SELECT '12:30', a?");
    }
}
