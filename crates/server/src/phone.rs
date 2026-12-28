//! Phone calls, through Asterisk's AudioSocket.
//!
//! Asterisk answers the call and opens a TCP connection for it. Both sides then exchange small
//! frames: one byte for the kind, two for the length, then 8 kHz 16-bit audio. The call's id, set in
//! the dialplan, says which connection (and so which bot) it is for.

use crate::app::App;
use crate::error::{Error, Result};
use crate::runtime::{self, Live, New, Note};
use crate::settings::Connection;
use crate::voice::{self, Audio, Ear};
use openbot_core::text::{speakable, split_sentences};
use openbot_core::Input;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc};

pub const PORT: u16 = 9092;
const RATE: i32 = 8000;
/// 20 ms of audio, the pace of a phone line.
const FRAME: usize = 320;

const HANGUP: u8 = 0x00;
const ID: u8 = 0x01;
const DIGIT: u8 = 0x03;
const AUDIO: u8 = 0x10;

pub async fn serve(app: App, port: u16) {
    let listener = match TcpListener::bind(("0.0.0.0", port)).await {
        Ok(l) => l,
        Err(e) => return app.channels.note(&app, "phone", "error", format!("Port {port} can't be used: {e}")),
    };
    app.channels.note(&app, "phone", "ok", format!("Waiting for calls on port {port}"));
    loop {
        let Ok((socket, from)) = listener.accept().await else { continue };
        let _ = socket.set_nodelay(true);
        let app = app.clone();
        tokio::spawn(async move {
            if let Err(e) = answer(&app, socket).await {
                tracing::warn!("call from {from}: {e}");
            }
        });
    }
}

struct Frame {
    kind: u8,
    data: Vec<u8>,
}

async fn read_frame(rx: &mut (impl AsyncReadExt + Unpin)) -> std::io::Result<Frame> {
    let mut head = [0u8; 3];
    rx.read_exact(&mut head).await?;
    let mut data = vec![0; u16::from_be_bytes([head[1], head[2]]) as usize];
    rx.read_exact(&mut data).await?;
    Ok(Frame { kind: head[0], data })
}

fn uuid(bytes: &[u8]) -> String {
    let h = crate::auth::hex(bytes);
    if h.len() != 32 {
        return String::new();
    }
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// What the caller hears, and what the bot is told.
struct Line {
    app: App,
    live: Arc<Live>,
    lang: String,
    /// Sentences on their way to the caller, with how many bytes of sound are left, once there is any.
    script: VecDeque<(String, Option<usize>)>,
    sound: VecDeque<u8>,
    to_say: mpsc::UnboundedSender<(u64, String, String)>,
    /// Counts up when the caller interrupts. Whatever belongs to an earlier number isn't said any more.
    round: Arc<AtomicU64>,
    tell: mpsc::UnboundedSender<Input>,
    /// How many inputs the bot was given, and with which it is busy.
    asked: u64,
    begun: u64,
    busy: bool,
    /// The caller speaks as well. Until it is clear what they said, the rest of the answer waits here.
    held: Option<Vec<String>>,
    /// A colleague has the conversation, or is being waited for.
    staff: bool,
    ending: bool,
}

impl Line {
    fn talks(&self) -> bool {
        !self.script.is_empty()
    }
    fn thinks(&self) -> bool {
        self.busy || self.begun < self.asked
    }
    fn say(&mut self, text: &str) {
        for sentence in split_sentences(&speakable(text)) {
            if let Some(held) = &mut self.held {
                held.push(sentence);
                continue;
            }
            self.script.push_back((sentence.clone(), None));
            let _ = self.to_say.send((self.round.load(Ordering::Relaxed), self.lang.clone(), sentence));
        }
    }
    fn phrase(&mut self, key: &str) {
        let text = self.app.packs().text(&self.lang, key);
        self.say(&text);
    }
    /// Falls silent, because the caller speaks. It may be a noise, so nothing is lost yet.
    fn pause(&mut self) {
        self.round.fetch_add(1, Ordering::Relaxed);
        self.sound.clear();
        // A sentence of which hardly anything was left counts as said.
        let rest = self.script.drain(..).filter(|(_, left)| left.is_none_or(|n| n > FRAME * 20)).map(|(text, _)| text);
        self.held = Some(rest.collect());
    }
    /// It was only a noise: says what is left, from the beginning of the sentence. False when nothing is.
    fn resume(&mut self) -> bool {
        let rest = self.held.take().unwrap_or_default();
        rest.iter().for_each(|text| self.say(text));
        !rest.is_empty()
    }
    /// Stops what is being said, and what is being thought of.
    fn hush(&mut self) {
        if self.talks() || self.held.is_some() || self.thinks() {
            self.live.stop();
        }
        self.pause();
        self.held = None;
    }
    fn pass(&mut self, input: Input) {
        self.hush();
        self.asked += 1;
        let _ = self.tell.send(input);
    }
    /// Sound for a sentence is ready, or couldn't be made.
    fn play(&mut self, round: u64, audio: Option<Audio>) {
        if round != self.round.load(Ordering::Relaxed) {
            return;
        }
        let samples = audio.map(|a| a.samples).unwrap_or_default();
        if let Some((_, left)) = self.script.iter_mut().find(|(_, left)| left.is_none()) {
            *left = Some(samples.len() * 2);
        }
        self.sound.extend(samples.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()));
        self.said(0);
    }
    /// Some more sound has gone out.
    fn said(&mut self, mut bytes: usize) {
        while let Some((_, Some(left))) = self.script.front_mut() {
            let part = bytes.min(*left);
            (*left, bytes) = (*left - part, bytes - part);
            if *left > 0 {
                return;
            }
            self.script.pop_front();
        }
    }
    /// Something happened in the conversation: the bot or a colleague says something, or it is over. It doesn't
    /// matter what made it happen, so reminders and decisions reach the caller as well.
    fn news(&mut self, note: &str) {
        let Ok(v) = serde_json::from_str::<Value>(note) else { return };
        let text = v["text"].as_str().unwrap_or("");
        let wanted = self.begun == self.asked;
        match v["t"].as_str().unwrap_or("") {
            "begin" => (self.begun, self.busy) = (v["n"].as_u64().unwrap_or(self.asked), true),
            "idle" => self.busy = false,
            "lang" => self.lang = v["lang"].as_str().unwrap_or(&self.lang).to_string(),
            "mode" => (self.staff, self.ending) = (v["mode"] == "human", v["mode"] == "ended"),
            "say" if wanted => self.say(text),
            // Choices are read with the key to press.
            "wait" if wanted => {
                for (i, c) in v["choices"].as_array().into_iter().flatten().enumerate() {
                    self.say(&format!("{}: {}.", i + 1, c["label"].as_str().unwrap_or("")));
                }
            }
            "error" if wanted => {
                tracing::warn!("call: {text}");
                self.phrase("unavailable");
            }
            _ => {}
        }
    }
}

/// Turns sentences into sound, one after the other, without holding up the line.
async fn voicing(app: App, round: Arc<AtomicU64>, mut sentences: mpsc::UnboundedReceiver<(u64, String, String)>, ready: mpsc::Sender<(u64, Option<Audio>)>) {
    while let Some((n, lang, text)) = sentences.recv().await {
        let mut sound = None;
        if n == round.load(Ordering::Relaxed) {
            match voice::speak(&app, &lang, &text).await.and_then(|wav| Audio::from_wav(&wav)) {
                Ok(audio) => sound = Some(audio.at(RATE)),
                Err(e) => tracing::warn!("call: {e}"),
            }
        }
        if ready.send((n, sound)).await.is_err() {
            return;
        }
    }
}

/// Gives the bot what the caller says, one after the other. Each time the line hears a number first, so that it
/// can tell the answer from what was still being said before.
async fn answering(app: App, live: Arc<Live>, mut inputs: mpsc::UnboundedReceiver<Input>) {
    let mut n = 0u64;
    while let Some(input) = inputs.recv().await {
        n += 1;
        live.send(&json!({ "t": "begin", "n": n }));
        if let Err(e) = runtime::turn(&app, &live, input).await {
            live.send(&Note::Error { text: &e.text });
            live.send(&Note::Idle);
        }
    }
}

fn find(app: &App, id: &str) -> Option<Connection> {
    let settings = app.settings();
    let mut mine = settings.connections.iter().filter(|c| c.enabled && c.api == "phone");
    mine.find(|c| c.values.get("callId").is_some_and(|v| v.trim().eq_ignore_ascii_case(id))).cloned()
}

async fn answer(app: &App, socket: TcpStream) -> Result<()> {
    let (mut rx, mut tx) = socket.into_split();
    let first = tokio::time::timeout(Duration::from_secs(5), read_frame(&mut rx)).await.map_err(|_| Error::bad("no call id arrived"))??;
    let id = if first.kind == ID { uuid(&first.data) } else { String::new() };
    let Some(conn) = find(app, &id) else {
        let _ = tx.write_all(&[HANGUP, 0, 0]).await;
        return Err(Error::bad(format!("no phone connection uses the call id {id}")));
    };
    let value = |k: &str| conn.values.get(k).map(|v| v.trim().to_string()).unwrap_or_default();
    let live = runtime::create(app, New { bot: &conn.bot, draft: false, lang: &value("lang"), channel: &conn.id, peer: "", name: "Caller", vars: Default::default() })?;
    let mut ear = Ear::new(value("silence").parse().unwrap_or(700))?;
    let round = Arc::new(AtomicU64::new(0));
    let (to_say, sentences) = mpsc::unbounded_channel();
    let (made, mut ready) = mpsc::channel(8);
    let (tell, inputs) = mpsc::unbounded_channel();
    let (to_hear, mut sounds) = mpsc::unbounded_channel::<(Audio, String)>();
    let (understood, mut texts) = mpsc::unbounded_channel::<String>();
    let mut news = live.listen();
    let mut line = Line {
        app: app.clone(),
        lang: live.lang().await,
        live: live.clone(),
        script: VecDeque::new(),
        sound: VecDeque::new(),
        to_say,
        round: round.clone(),
        tell,
        asked: 0,
        begun: 0,
        busy: false,
        held: None,
        staff: false,
        ending: false,
    };
    tokio::spawn(voicing(app.clone(), round, sentences, made));
    let answers = tokio::spawn(answering(app.clone(), live.clone(), inputs));
    // Recognising goes on beside the answer, so that a noise doesn't cost anyone their answer.
    let ears = app.clone();
    tokio::spawn(async move {
        while let Some((audio, lang)) = sounds.recv().await {
            let seconds = audio.seconds();
            let text = voice::hear(&ears, &lang, audio).await.unwrap_or_else(|e| {
                tracing::warn!("call: {e}");
                String::new()
            });
            tracing::debug!("call: heard {text:?} in {seconds:.1} s");
            if understood.send(text).is_err() {
                return;
            }
        }
    });
    line.pass(Input::Start);

    // Frames arrive in their own task, because reading one must never be interrupted half-way.
    let (heard_tx, mut heard) = mpsc::channel::<Frame>(256);
    let reader = tokio::spawn(async move {
        while let Ok(f) = read_frame(&mut rx).await {
            if f.kind == HANGUP || heard_tx.send(f).await.is_err() {
                break;
            }
        }
    });
    let mut double = Doubler::new();
    let mut quiet = Instant::now();
    let mut nudges = 0;
    let mut moments = 0;
    let mut hearing = 0;
    let mut voiced = 0u32;
    let mut digits = String::new();
    let mut last_digit = Instant::now();
    let mut last_sound = Instant::now();
    let mut gone: Option<Instant> = None;
    let mut tick = tokio::time::interval(Duration::from_millis(20));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Burst);
    loop {
        let mut sound: Option<Vec<f32>> = None;
        tokio::select! {
            _ = tick.tick() => {
                // Asterisk wants a steady stream, so silence is sent too.
                let mut frame = vec![AUDIO, (FRAME >> 8) as u8, (FRAME & 0xFF) as u8];
                let n = line.sound.len().min(FRAME);
                frame.extend(line.sound.drain(..n));
                line.said(n);
                frame.resize(3 + FRAME, 0);
                // Once the caller has gone, what they said last may still be on its way here.
                if gone.is_none() && tx.write_all(&frame).await.is_err() {
                    gone = Some(Instant::now());
                }
                if gone.is_some_and(|since| since.elapsed() > Duration::from_secs(1)) {
                    break;
                }
                // Many phones send nothing while it is quiet. Without silence nobody would notice that the
                // caller has finished.
                if last_sound.elapsed() > Duration::from_millis(200) {
                    sound = Some(vec![0.0; FRAME / 2]);
                }
                let still = quiet.elapsed().as_secs();
                if line.talks() {
                    quiet = Instant::now();
                    live.here();
                } else if !digits.is_empty() {
                    if last_digit.elapsed() > Duration::from_millis(1800) {
                        line.pass(Input::Text { text: std::mem::take(&mut digits) });
                    }
                } else if line.held.is_some() && hearing == 0 && still >= 3 {
                    line.resume();
                } else if hearing > 0 || line.thinks() || line.staff {
                    // Nobody stays on a line that seems dead.
                    if still >= if line.staff { 20 } else if moments == 0 { 5 } else { 15 } {
                        moments += 1;
                        line.phrase("thinking");
                    }
                } else if line.ending {
                    let _ = tx.write_all(&[HANGUP, 0, 0]).await;
                    break;
                } else if still >= 12 && live.patience().is_none_or(|soon| soon > Duration::from_secs(30)) {
                    // The bot's own words for silence come first, unless they take long.
                    nudges += 1;
                    if nudges > 2 {
                        let _ = tx.write_all(&[HANGUP, 0, 0]).await;
                        break;
                    }
                    line.phrase("didntHear");
                }
            }
            Some((round, audio)) = ready.recv() => line.play(round, audio),
            item = news.recv() => match item {
                Ok(note) => line.news(&note),
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => break,
            },
            Some(text) = texts.recv() => {
                hearing -= 1;
                if !text.is_empty() {
                    moments = 0;
                    line.pass(Input::Spoken { text });
                } else if hearing == 0 && !line.resume() && !line.talks() && !line.thinks() {
                    line.phrase("didntHear");
                }
            }
            item = heard.recv() => {
                let Some(f) = item else { break };
                match f.kind {
                    DIGIT => if let Some(d) = f.data.first().map(|b| *b as char) {
                        (last_digit, quiet) = (Instant::now(), Instant::now());
                        (nudges, moments) = (0, 0);
                        // Pressing a key skips what is being said.
                        line.hush();
                        if d == '#' {
                            last_digit = Instant::now() - Duration::from_secs(3);
                        } else {
                            digits.push(d);
                        }
                        line.held = (!digits.is_empty()).then(Vec::new);
                    },
                    AUDIO => {
                        last_sound = Instant::now();
                        sound = Some(f.data.chunks_exact(2).map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0).collect());
                    }
                    _ => {}
                }
            }
        }
        let Some(samples) = sound else { continue };
        let (talking, said) = ear.push(&double.push(&samples));
        voiced = if talking { voiced + 1 } else { 0 };
        if talking {
            quiet = Instant::now();
            live.here();
        }
        // A third of a second of speech makes the bot listen, a cough doesn't.
        if voiced == 17 && line.talks() {
            line.pause();
        }
        if let Some(audio) = said.filter(|_| !line.ending) {
            nudges = 0;
            hearing += 1;
            let _ = to_hear.send((audio, line.lang.clone()));
        }
    }
    reader.abort();
    // What was said last still counts, such as "please cancel it" right before hanging up.
    if let Some(audio) = ear.finish() {
        hearing += 1;
        let _ = to_hear.send((audio, line.lang.clone()));
    }
    ear.reset();
    while hearing > 0 && !line.ending {
        let Some(text) = texts.recv().await else { break };
        hearing -= 1;
        if !text.is_empty() {
            let _ = line.tell.send(Input::Spoken { text });
        }
    }
    if !digits.is_empty() {
        let _ = line.tell.send(Input::Text { text: digits });
    }
    drop(line);
    let _ = answers.await;
    // Whoever hangs up has ended the conversation.
    runtime::leave(app, &live, "The caller has hung up.").await
}

/// 8 kHz to 16 kHz, without the mirrored treble that simpler ways add and recognisers stumble over.
/// Remembers the end of each frame, so there is no click where two frames meet.
struct Doubler {
    past: Vec<f32>,
    weights: [f32; Self::REACH],
}

impl Doubler {
    const REACH: usize = 12;

    fn new() -> Self {
        // A windowed sinc, sampled half-way between the input samples.
        let mut weights = std::array::from_fn(|k| {
            let x = k as f32 + 0.5;
            let window = (std::f32::consts::FRAC_PI_2 * x / Self::REACH as f32).cos().powi(2);
            (std::f32::consts::PI * x).sin() / (std::f32::consts::PI * x) * window
        });
        let sum: f32 = weights.iter().sum();
        weights.iter_mut().for_each(|w| *w /= 2.0 * sum);
        Self { past: vec![0.0; 2 * Self::REACH], weights }
    }

    fn push(&mut self, samples: &[f32]) -> Vec<f32> {
        self.past.extend(samples);
        let mut out = Vec::with_capacity(samples.len() * 2);
        for i in Self::REACH..self.past.len() - Self::REACH {
            out.push(self.past[i]);
            out.push(self.weights.iter().enumerate().map(|(k, w)| w * (self.past[i - k] + self.past[i + 1 + k])).sum());
        }
        self.past.drain(..self.past.len() - 2 * Self::REACH);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_noise_costs_nobody_their_answer() {
        let dir = std::env::temp_dir().join(format!("openbot-line-{}", crate::auth::random_id()));
        let app = App::open(crate::Options { find_models: false, ..Default::default() }, crate::storage::Folders::at(&dir)).unwrap();
        let bundle = serde_json::from_value(json!({ "format": "", "bot": {} })).unwrap();
        let live = Arc::new(Live::quiet("x".into(), "b", false, Arc::new(runtime::from_bundle(bundle))));
        let (to_say, mut sentences) = mpsc::unbounded_channel();
        let (tell, mut told) = mpsc::unbounded_channel();
        let (script, sound, round) = (VecDeque::new(), VecDeque::new(), Arc::default());
        let mut line =
            Line { app, live, lang: "en".into(), script, sound, to_say, round, tell, asked: 0, begun: 0, busy: false, held: None, staff: false, ending: false };
        let second = || Some(Audio { samples: vec![0.1; 8000], rate: RATE });
        let mut next = || sentences.try_recv().ok().map(|(n, _, text)| (n, text));
        line.news(r#"{"t":"say","text":"One. Two. Three."}"#);
        let all: Vec<_> = std::iter::from_fn(&mut next).collect();
        assert_eq!(all.iter().map(|s| s.1.as_str()).collect::<Vec<_>>(), ["One.", "Two.", "Three."]);
        line.play(0, second());
        line.play(0, second());
        // The first sentence and a bit of the second have been heard when something interrupts.
        line.sound.drain(..20_000);
        line.said(20_000);
        line.pause();
        assert!(!line.talks() && line.sound.is_empty());
        line.play(0, second());
        assert!(!line.talks(), "sound from before the interruption is too late");
        // What the bot goes on to say meanwhile waits as well.
        line.news(r#"{"t":"say","text":"Four."}"#);
        assert_eq!(next(), None);
        assert!(line.resume());
        assert_eq!(std::iter::from_fn(&mut next).collect::<Vec<_>>(), [(1, "Two.".to_string()), (1, "Three.".into()), (1, "Four.".into())]);
        // Somebody really said something: the rest of the old answer isn't said any more.
        line.pause();
        line.pass(Input::Text { text: "wait".into() });
        line.news(r#"{"t":"say","text":"Five."}"#);
        assert!(next().is_none() && !line.talks() && line.thinks() && told.try_recv().is_ok());
        line.news(r#"{"t":"begin","n":1}"#);
        line.news(r#"{"t":"say","text":"Yes?"}"#);
        let (round, text) = next().unwrap();
        assert!(text == "Yes?" && line.talks());
        line.play(round, None);
        assert!(!line.talks(), "a sentence that can't be spoken holds nothing up");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn doubling_keeps_the_sound() {
        let mut d = Doubler::new();
        // A 1 kHz tone in frames of 20 ms, as a phone line delivers it.
        let tone: Vec<f32> = (0..1600).map(|i| (i as f32 * std::f32::consts::TAU * 1000.0 / 8000.0).sin()).collect();
        let out: Vec<f32> = tone.chunks(160).flat_map(|c| d.push(c)).collect();
        assert_eq!(out.len(), 3200);
        let late = Doubler::REACH as f32;
        for (i, s) in out.iter().enumerate().skip(100) {
            let want = ((i as f32 / 2.0 - late) * std::f32::consts::TAU * 1000.0 / 8000.0).sin();
            assert!((s - want).abs() < 0.01, "sample {i}: {s} instead of {want}");
        }
    }

    #[test]
    fn call_ids() {
        let bytes: Vec<u8> = (0..16).collect();
        assert_eq!(uuid(&bytes), "00010203-0405-0607-0809-0a0b0c0d0e0f");
        assert_eq!(uuid(b"short"), "");
    }
}
