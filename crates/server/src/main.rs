//! `openbot-server`: OpenBot Studio without a window, for servers, kiosks and scripts.

use openbot_server::publish::Bundle;
use openbot_server::storage::{self, Folders, Kind};
use openbot_server::{backup, db::Db, models, runtime, serve, testing, voice, App, Options};
use serde_json::Value;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "\
OpenBot server

Usage:
  openbot-server [options]              run the studio, the bots and the API
  openbot-server storage                show where files are kept
  openbot-server storage --projects DIR --models DIR [--fresh]
                                        keep them somewhere else; moves existing files unless --fresh
  openbot-server models [LANGUAGE]      list speech and voice models
  openbot-server models get ID...       download some; a URL after one ID is used instead of its own
  openbot-server models add FILE... [--language CODE]
                                        install some from files
  openbot-server say CODE TEXT FILE     read a text aloud into a WAV file
  openbot-server hear CODE FILE         write down what a WAV file says
  openbot-server test FILE.openbot… [--junit REPORT.xml] [--verbose]
                                        play a bot's saved tests; fails when one does
  openbot-server backup [DIR]           write everything into one file
  openbot-server restore FILE           put everything back from such a file (stop the server first)

Options:
  --port N            port to use (7788, or OPENBOT_PORT)
  --host ADDRESS      address to listen on (127.0.0.1, or OPENBOT_HOST)
  --data DIR          keep all files under DIR for this run
  --bots DIR          publish the .openbot files in DIR when they change (OPENBOT_BOTS)
  --public-only       serve only the bots, never the studio (OPENBOT_PUBLIC_ONLY=1)
  --studio ADDRESS    with --public-only: show the studio there all the same, such as
                      127.0.0.1:7789, which SSH can reach (OPENBOT_STUDIO)
  --address URL       where others reach this server, such as https://bots.example.org
                      (OPENBOT_ADDRESS)
  --trust-proxy       read visitors' addresses from X-Forwarded-For (OPENBOT_TRUST_PROXY=1)
  --version, --help

Set OPENBOT_DEPLOY_TOKEN to let OpenBot Studio publish to this server.";

/// Like `println!`, but stops quietly when whoever was reading has enough, as with `| head`.
macro_rules! out {
    ($($t:tt)*) => {{
        use std::io::Write;
        if writeln!(std::io::stdout(), $($t)*).is_err() {
            std::process::exit(0);
        }
    }};
}

struct Args(Vec<String>);

impl Args {
    fn flag(&mut self, name: &str) -> bool {
        let at = self.0.iter().position(|a| a == name);
        at.map(|i| self.0.remove(i)).is_some()
    }
    fn value(&mut self, name: &str) -> Result<Option<String>, String> {
        let Some(i) = self.0.iter().position(|a| a == name) else { return Ok(None) };
        if i + 1 >= self.0.len() {
            return Err(format!("{name} needs a value"));
        }
        self.0.remove(i);
        Ok(Some(self.0.remove(i)))
    }
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn on(name: &str) -> bool {
    env(name).is_some_and(|v| ["1", "true", "yes"].contains(&v.to_lowercase().as_str()))
}

/// Colours are for people; a journal or a container's log would keep their codes as text.
fn log(what: &str) {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| what.into()))
        .with_target(false)
        .with_ansi(std::io::stderr().is_terminal())
        .with_writer(std::io::stderr)
        .init();
}

/// Does the same with each of them, and goes on when one fails.
fn each(list: &[String], none: &str, mut work: impl FnMut(&str) -> Result<(), String>) -> Result<(), String> {
    match list {
        [] => return Err(none.into()),
        [one] => return work(one),
        _ => {}
    }
    let failed = list.iter().filter(|x| work(x).inspect_err(|e| eprintln!("{x}: {e}")).is_err()).count();
    if failed > 0 {
        return Err(format!("{failed} of {} didn't work.", list.len()));
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut args = Args(std::env::args().skip(1).collect());
    if args.flag("--help") || args.flag("-h") {
        out!("{HELP}");
        return Ok(());
    }
    if args.flag("--version") {
        out!("{}", openbot_server::VERSION);
        return Ok(());
    }
    let mut folders = match args.value("--data")?.or(env("OPENBOT_DATA")) {
        Some(dir) => Folders::at(&PathBuf::from(dir)),
        None => Folders::load(),
    };
    let command = args.0.first().filter(|a| !a.starts_with('-')).cloned();
    if command.is_some() {
        args.0.remove(0);
    }
    log(match command.as_deref() {
        None => "openbot_server=info,warn",
        // It says itself what went wrong.
        Some("models") => "error",
        _ => "warn",
    });
    match command.as_deref() {
        Some("storage") => return storage_command(&mut args, &mut folders),
        Some("models") => return models_command(args, &folders),
        Some("say") => return voice_command(true, &args, folders),
        Some("hear") => return voice_command(false, &args, folders),
        Some("test") => return test_command(args, folders),
        Some("backup") => return backup_command(&args, folders),
        Some("restore") => return restore_command(&args, &folders),
        Some(other) => return Err(format!("There is no \"{other}\" command. Try --help.")),
        None => {}
    }
    let port = args.value("--port")?.or(env("OPENBOT_PORT")).map(|p| p.parse().map_err(|_| format!("{p} isn't a port"))).transpose()?;
    let host = args.value("--host")?.or(env("OPENBOT_HOST")).map(|h| h.parse().map_err(|_| format!("{h} isn't an address"))).transpose()?;
    let studio = args.value("--studio")?.or(env("OPENBOT_STUDIO"));
    let studio = studio.map(|a| a.parse().map_err(|_| format!("{a} isn't an address with a port, such as 127.0.0.1:7789"))).transpose()?;
    let address = args.value("--address")?.or(env("OPENBOT_ADDRESS"));
    if let Some(a) = address.as_ref().filter(|a| !a.starts_with("https://") && !a.starts_with("http://")) {
        return Err(format!("{a} isn't an address, such as https://bots.example.org"));
    }
    let defaults = Options::default();
    let options = Options {
        host: host.unwrap_or(defaults.host),
        port: port.unwrap_or(defaults.port),
        public_only: args.flag("--public-only") || on("OPENBOT_PUBLIC_ONLY"),
        studio,
        address,
        trust_proxy: args.flag("--trust-proxy") || on("OPENBOT_TRUST_PROXY"),
        deploy_token: env("OPENBOT_DEPLOY_TOKEN").filter(|t| t.len() >= 16),
        import: args.value("--bots")?.or(env("OPENBOT_BOTS")).map(PathBuf::from),
        desktop: false,
        find_models: !on("OPENBOT_NO_FIND"),
    };
    if let Some(extra) = args.0.first() {
        return Err(format!("I don't know the option {extra}. Try --help."));
    }
    let public = options.public_only;
    if !options.host.is_loopback() && !public {
        eprintln!("Note: the studio is reachable from other computers without encryption. Put it behind HTTPS, or use --public-only.");
    }
    tokio_runtime()?.block_on(async move {
        let running = serve(options, folders).await.map_err(|e| e.text)?;
        if public {
            out!("Bots are at http://{}/b/<bot>", running.address);
        }
        if let Some(studio) = running.studio_url() {
            out!("Studio: {studio}");
            out!("Keep this address private: it signs you in as the owner.");
        }
        wait_for_stop().await;
        running.stop().await;
        Ok(())
    })
}

fn tokio_runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Runtime::new().map_err(|e| e.to_string())
}

async fn wait_for_stop() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = term.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

fn mb(n: u64) -> String {
    if n >= 1 << 30 {
        format!("{:.1} GB", n as f64 / f64::from(1 << 30))
    } else {
        format!("{:.1} MB", n as f64 / f64::from(1 << 20))
    }
}

fn storage_command(args: &mut Args, folders: &mut Folders) -> Result<(), String> {
    let fresh = args.flag("--fresh");
    for (kind, name) in [(Kind::Projects, "--projects"), (Kind::Models, "--models")] {
        let Some(to) = args.value(name)? else { continue };
        let to = std::path::absolute(&to).map_err(|e| e.to_string())?;
        let from = folders.get(kind).to_path_buf();
        if to == from {
            continue;
        }
        let plan = storage::plan(folders, kind, &to);
        if let Some(p) = plan.problem {
            return Err(p);
        }
        let copy = from.exists() && !plan.reuse && !fresh;
        storage::prepare(&to, kind).map_err(|e| e.text)?;
        if copy {
            if plan.size > 0 {
                out!("Moving {} from {} to {}", mb(plan.size), from.display(), to.display());
            }
            storage::copy(&from, &to, kind, |_, _| {}).map_err(|e| e.text)?;
        }
        match kind {
            Kind::Projects => folders.projects = to.clone(),
            Kind::Models => folders.models = to.clone(),
        }
        folders.open(kind).map_err(|e| e.text)?;
        folders.save().map_err(|e| e.text)?;
        if copy {
            storage::arrived(&from, &to).and_then(|arrived| storage::remove_moved(&from, &arrived, kind)).map_err(|e| e.text)?;
        }
    }
    for kind in [Kind::Projects, Kind::Models] {
        let dir = folders.get(kind);
        let state = if dir.exists() { format!("{} used, {} free", mb(storage::size(dir)), mb(storage::free(dir))) } else { "not created yet".into() };
        out!("{:<9} {}  ({state})", kind.name(), dir.display());
    }
    Ok(())
}

fn models_command(mut args: Args, folders: &Folders) -> Result<(), String> {
    folders.open(Kind::Models).map_err(|e| e.text)?;
    let have = models::installed(&folders.models);
    let lang = args.value("--language")?.unwrap_or_default();
    match args.0.first().map(String::as_str) {
        first if first.is_none_or(|f| f.len() <= 3 && f != "add" && f != "get") => {
            // "models ta" shows what serves Tamil.
            let fits = |m: &models::Model| first.is_none_or(|l| m.languages.iter().chain(&m.stands_in).any(|x| x == l || x == "*"));
            for m in models::catalog().iter().filter(|m| fits(m)) {
                let mark = if have.iter().any(|h| h.id == m.id) { "installed" } else { "" };
                out!("{:<18} {:>9}  {:<36} {:<16} {mark}", m.id, mb(m.size), m.name, m.license);
            }
            for m in have.iter().filter(|h| fits(h) && !models::catalog().iter().any(|c| c.id == h.id)) {
                out!("{:<18} {:>9}  {:<36} {:<16} installed", m.id, mb(m.size), m.name, m.license);
            }
            Ok(())
        }
        Some("add") => each(&args.0[1..], "Which file?", |file| {
            let m = models::import(&folders.models, &PathBuf::from(file), &lang).map_err(|e| e.text)?;
            out!("Installed {} ({})", m.name, m.id);
            Ok(())
        }),
        Some("get") => {
            let mut ids = args.0.split_off(1);
            let url = ids.get(1).is_some_and(|u| u.contains("://")).then(|| ids.remove(1));
            let runtime = tokio_runtime()?;
            let app = runtime.block_on(async { App::open(Options::default(), folders.clone()) }).map_err(|e| e.text)?;
            each(&ids, "Which model? See: openbot-server models", |id| {
                runtime.block_on(async {
                    models::download(&app, id, url.clone()).map_err(|e| e.text)?;
                    let mut shown = "";
                    loop {
                        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                        let Some(job) = app.jobs().into_iter().find(|j| j.id == format!("model-{id}")) else { continue };
                        match job.state.as_str() {
                            "running" => {
                                eprint!("\r{}: {} of {}   ", job.title, mb(job.done), mb(job.total));
                                shown = "\n";
                            }
                            "done" => {
                                eprintln!("\rInstalled {}{}", job.title, " ".repeat(24));
                                return Ok(());
                            }
                            _ => {
                                eprint!("{shown}");
                                return Err(job.error);
                            }
                        }
                    }
                })
            })
        }
        _ => Err(format!("There is no \"models {}\" command. Try --help.", args.0.join(" "))),
    }
}

/// Tries a voice or the recogniser without the studio.
fn voice_command(say: bool, args: &Args, folders: Folders) -> Result<(), String> {
    folders.open(Kind::Models).map_err(|e| e.text)?;
    tokio_runtime()?.block_on(async move {
        let app = App::open(Options::default(), folders).map_err(|e| e.text)?;
        match (say, &args.0[..]) {
            (true, [lang, text, file]) => {
                let wav = voice::speak(&app, lang, text).await.map_err(|e| e.text)?;
                std::fs::write(file, wav).map_err(|e| format!("{file}: {e}"))
            }
            (false, [lang, file]) => {
                let wav = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
                out!("{}", voice::listen(&app, lang, &wav).await.map_err(|e| e.text)?);
                Ok(())
            }
            _ => Err("Use: say CODE TEXT FILE, or: hear CODE FILE".into()),
        }
    })
}

fn test_command(mut args: Args, folders: Folders) -> Result<(), String> {
    let junit = args.value("--junit")?;
    let loud = args.flag("--verbose") || args.flag("-v");
    if junit.is_some() && args.0.len() > 1 {
        return Err("A report is about one bot. Test them one after the other.".into());
    }
    let several = args.0.len() > 1;
    each(&args.0, "Which bot? Give an .openbot file, exported from the studio.", |path| {
        if several {
            out!("{path}");
        }
        test_file(path, junit.as_deref(), loud, &folders)
    })
}

fn test_file(path: &str, junit: Option<&str>, loud: bool, folders: &Folders) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let mut bundle = Bundle::parse(&bytes).map_err(|e| e.text)?;
    if bundle.bot.tests.is_empty() {
        return Err("This bot has no saved tests.".into());
    }
    let report = tokio_runtime()?.block_on(async move {
        let app = App::open(Options { find_models: !on("OPENBOT_NO_FIND"), ..Options::default() }, folders.clone()).map_err(|e| e.text)?;
        let tables = bundle.tables.clone();
        let assets = std::mem::take(&mut bundle.assets).into();
        let loaded = runtime::Loaded { assets, ..runtime::from_bundle(bundle) };
        testing::all(&app, &loaded, || Ok(tables.clone())).await.map_err(|e| e.text)
    })?;
    if let Some(file) = junit {
        std::fs::write(file, testing::junit(&report)).map_err(|e| format!("{file}: {e}"))?;
    }
    let tests = report["tests"].as_array().cloned().unwrap_or_default();
    for t in &tests {
        let name = t["name"].as_str().filter(|n| !n.is_empty()).or(t["id"].as_str()).unwrap_or("");
        out!("{} {name} ({} ms)", if t["ok"] == true { "ok    " } else { "FAILED" }, t["ms"]);
        for s in t["steps"].as_array().into_iter().flatten().filter(|_| loud) {
            let said = s["said"].as_str().unwrap_or("");
            out!("       > {}", if said.is_empty() { "(begins)" } else { said });
            s["got"].as_array().into_iter().flatten().filter_map(Value::as_str).for_each(|g| out!("         {}", g.replace('\n', "\n         ")));
        }
        for p in testing::problems(t) {
            out!("         {p}");
        }
    }
    let failed = tests.iter().filter(|t| t["ok"] != true).count();
    let missed = report["missed"].as_array().map_or(0, Vec::len);
    out!("{} tests, {failed} failed; {missed} of {} steps are never reached", tests.len(), report["steps"]);
    if failed > 0 {
        return Err("Some tests failed.".into());
    }
    Ok(())
}

fn backup_command(args: &Args, folders: Folders) -> Result<(), String> {
    let dir = args.0.first().map_or_else(|| folders.projects.join("backups"), PathBuf::from);
    let app = App::open(Options::default(), folders).map_err(|e| e.text)?;
    let path = backup::make(&app, &dir, &backup::stamp()).map_err(|e| e.text)?;
    out!("{}", path.display());
    Ok(())
}

fn restore_command(args: &Args, folders: &Folders) -> Result<(), String> {
    let path = PathBuf::from(args.0.first().ok_or("Which backup? Give an .openbot-backup file.")?);
    folders.open(Kind::Projects).map_err(|e| e.text)?;
    let fresh = folders.projects.join(".fresh.db");
    let result = backup::open(&path, &fresh).map_err(|e| e.text).and_then(|()| {
        let db = folders.projects.join("openbot.db");
        if db.exists() {
            // Writes everything into the one file, and shows whether someone is using it.
            let old = Db::open(&db).and_then(|d| d.flush()).map_err(|e| e.text);
            old?;
            let kept = folders.projects.join("openbot-before-restoring.db");
            std::fs::rename(&db, &kept).map_err(|e| e.to_string())?;
            out!("The files as they were are now {}", kept.display());
        }
        for end in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(folders.projects.join(format!("openbot.db{end}")));
        }
        std::fs::rename(&fresh, &db).map_err(|e| e.to_string())
    });
    let _ = std::fs::remove_file(&fresh);
    result?;
    out!("Restored. Start the server again.");
    Ok(())
}
