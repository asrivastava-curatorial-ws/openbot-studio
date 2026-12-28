//! OpenBot Studio's server: the editor, the visitor pages, the API, voice and channels.
//!
//! The desktop app embeds this crate and opens a window on it; `openbot-server` runs it alone.

pub mod api;
pub mod app;
pub mod auth;
pub mod backup;
pub mod bots;
pub mod channels;
pub mod code;
pub mod db;
pub mod draft;
pub mod effects;
pub mod error;
pub mod files;
pub mod forms;
pub mod history;
pub mod hooks;
pub mod import;
pub mod improve;
pub mod inbox;
pub mod jwt;
pub mod knowledge;
pub mod llm;
pub mod mail;
pub mod mailbox;
pub mod markup;
pub mod mcp;
pub mod meaning;
pub mod models;
pub mod phone;
pub mod publish;
pub mod runs;
pub mod runtime;
pub mod settings;
pub mod share;
pub mod signin;
pub mod sql;
pub mod stats;
pub mod storage;
pub mod tables;
pub mod testing;
pub mod tls;
pub mod tools;
pub mod translate;
pub mod visitor;
pub mod voice;
pub mod web;

pub use app::{App, Options};
pub use error::{Error, Result};
pub use web::{serve, Running};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
