//! The OpenBot engine.
//!
//! Everything here is pure: the engine never touches the network, the disk or the clock. It returns
//! the events to show and, when it needs something from outside (a model reply, a web request, a
//! knowledge search), an [`engine::Effect`] for the host to carry out. The desktop app, the headless
//! server and the WebAssembly build used by exported sites all drive this same code.

pub mod convert;
pub mod cron;
pub mod data;
pub mod detect;
pub mod engine;
pub mod expr;
pub mod funcs;
pub mod lang;
pub mod lint;
pub mod model;
pub mod schema;
pub mod search;
pub mod table;
pub mod template;
pub mod text;
pub mod values;

pub use engine::{Effect, Engine, Event, Input, Mode, Outcome, Session, Step};
pub use lang::{Pack, Packs};
pub use model::Bot;
