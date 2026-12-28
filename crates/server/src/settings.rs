//! App-wide settings, kept in the database as one JSON document.

use crate::api::ApiDef;
use openbot_core::lang::Pack;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A configured use of an API: a model server, a voice, or a channel for one bot.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Connection {
    pub id: String,
    /// The API definition it uses.
    pub api: String,
    pub name: String,
    pub enabled: bool,
    /// For channels: the bot that answers.
    pub bot: String,
    /// For channels: reply to voice notes with voice.
    pub voice: bool,
    pub values: BTreeMap<String, String>,
    /// A program to start with OpenBot, such as a local speech server. `{{models}}` is the models folder.
    pub start: String,
}

/// How one language is heard and spoken. Empty means "choose for me".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Voice {
    /// `model:<id>` for a downloaded model, or a connection id.
    pub stt: String,
    pub tts: String,
    /// Voice name or speaker number, as the engine understands it.
    pub voice: String,
    pub speed: f64,
}

impl Default for Voice {
    fn default() -> Self {
        Self { stt: String::new(), tts: String::new(), voice: String::new(), speed: 1.0 }
    }
}

/// Another OpenBot server that bots can be deployed to.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Target {
    pub id: String,
    pub name: String,
    pub url: String,
    pub token: String,
}

/// Another system that is told when something happens.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Hook {
    pub id: String,
    pub name: String,
    pub url: String,
    /// Signs every message, so the receiver knows it came from here.
    pub secret: String,
    /// started, message, handoff, ended, goal, miss, rating. Empty means all.
    pub events: Vec<String>,
    /// Only these bots. Empty means all.
    pub bots: Vec<String>,
    pub enabled: bool,
}

/// An answer staff use often.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Reply {
    pub name: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Backups {
    /// off, day or week
    pub every: String,
    pub keep: u32,
    /// Empty keeps them beside the projects.
    pub folder: String,
}

impl Default for Backups {
    fn default() -> Self {
        Self { every: "week".into(), keep: 4, folder: String::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub connections: Vec<Connection>,
    /// The connection AI steps use. Empty looks for a local server.
    pub chat: String,
    pub voices: BTreeMap<String, Voice>,
    /// Clean up microphone noise before recognition (needs the noise model).
    pub denoise: bool,
    /// Customised API definitions, by id. Built-in ones not listed here are used as shipped.
    pub apis: BTreeMap<String, ApiDef>,
    pub languages: Vec<Pack>,

    /// Let other devices on the network open the studio and the bots.
    pub lan: bool,
    pub lan_port: u16,
    /// A port with only the public bot pages, for tunnels and reverse proxies. 0 is off.
    pub public_port: u16,
    /// The address visitors use, such as `https://bots.example.org`.
    pub public_url: String,
    /// Hosts that API steps in a flow may call. `*` allows any.
    pub api_hosts: Vec<String>,
    /// Folders on this computer that file steps may read and write.
    pub folders: Vec<String>,
    pub keep_days: u32,
    pub parallel: usize,
    pub phone_port: u16,
    pub targets: Vec<Target>,

    /// Passwords and keys that API, code and email steps may use as `secret.name`.
    pub secrets: BTreeMap<String, String>,
    pub hooks: Vec<Hook>,
    /// Groups of colleagues a conversation can be handed to.
    pub teams: Vec<String>,
    pub replies: Vec<Reply>,
    /// What translates live: a connection, `off`, or empty for the first one that is there.
    pub translator: String,
    /// The connection that sends email. Empty uses the first one.
    pub mailer: String,
    /// Compare questions by meaning when that model is installed.
    pub meaning: bool,
    pub backups: Backups,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            connections: vec![],
            chat: String::new(),
            voices: BTreeMap::new(),
            denoise: false,
            apis: BTreeMap::new(),
            languages: vec![],
            lan: false,
            lan_port: 7789,
            public_port: 0,
            public_url: String::new(),
            api_hosts: vec!["localhost".into(), "127.0.0.1".into()],
            folders: vec![],
            keep_days: 30,
            parallel: 2,
            phone_port: 0,
            targets: vec![],
            secrets: BTreeMap::new(),
            hooks: vec![],
            teams: vec![],
            replies: vec![],
            translator: String::new(),
            mailer: String::new(),
            meaning: true,
            backups: Backups::default(),
        }
    }
}

impl Settings {
    pub fn connection(&self, id: &str) -> Option<&Connection> {
        self.connections.iter().find(|c| c.id == id)
    }
}
