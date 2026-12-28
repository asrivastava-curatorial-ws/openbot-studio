import "../lib/blank";
import { signal, useSignal } from "@preact/signals";
import { CircleAlert, CloudUpload, History as HistoryIcon, KeyRound, LogOut, MessageSquareText, MessagesSquare, Play, Search, ShieldCheck, Zap } from "lucide-preact";
import { render } from "preact";
import { useEffect, useState } from "preact/hooks";
import { bot } from "../lib/doc";
import { type ApiError, call, get, post, signedOut, useKey } from "../lib/net";
import { qr } from "../lib/qr";
import { Asking, attempt, Button, Dialog, Field, IconButton, menuUnder, Menus, Text, toast, Toasts } from "../lib/ui";
import "../theme.css";
import { Editor, Problems } from "./Editor";
import { Home } from "./Home";
import { Inbox } from "./Inbox";
import { Palette } from "./Palette";
import { Settings } from "./Settings";
import { beside, canEdit, desktop, flow, go, isOwner, issues, jobs, loadLanguages, MAIN, palette, path, publishing, remarks, running, testing, user, waiting } from "./state";
import { Folders } from "./Storage";
import { Suggestions } from "./Suggest";
import "./studio.css";

type Stage = "wait" | "login" | "invite" | "repair" | "welcome" | "ready" | "down";
const stage = signal<Stage>("wait");
const problem = signal("");
const version = signal("");
let token = "";

async function boot() {
  const [, kind, value] = /^#(key|invite)=(.+)$/.exec(location.hash) ?? [];
  if (kind) {
    // Keep the key out of the address bar and the history.
    history.replaceState(null, "", "#/");
    path.value = "/";
    token = value;
  }
  try {
    if (kind === "key") useKey(value);
    let me = await get("/api/me");
    if (me.problem) {
      problem.value = me.problem;
      stage.value = "repair";
      return;
    }
    useKey("");
    if (kind === "invite") {
      stage.value = "invite";
      return;
    }
    if (kind === "key") {
      await post("/api/login", { key: value });
      me = await get("/api/me");
    }
    version.value = me.version;
    desktop.value = me.desktop;
    if (!me.user) {
      stage.value = "login";
      return;
    }
    user.value = me.user;
    await loadLanguages();
    stage.value = me.firstRun && me.user.role === "owner" ? "welcome" : "ready";
  } catch (e) {
    problem.value = (e as Error).message;
    stage.value = "down";
  }
}

function App() {
  useEffect(() => { boot(); }, []);
  useEffect(() => signedOut.subscribe((out) => {
    if (out && stage.peek() === "ready") { signedOut.value = false; user.value = null; stage.value = "login"; }
  }), []);
  const s = stage.value;
  return (
    <>
      {s === "ready" ? <Main /> : s === "login" ? <Login /> : s === "invite" ? <Invite /> : s === "welcome" ? <Welcome /> : s === "repair" ? <Repair /> : s === "down" ? (
        <Card title="OpenBot isn't answering"><p>{problem.value}</p><Button kind="go" onClick={() => location.reload()}>Try again</Button></Card>
      ) : null}
      <Toasts /><Menus /><Asking />{s === "ready" && canEdit.value && <Suggestions />}
    </>
  );
}

const Logo = () => (
  <svg width="22" height="22" viewBox="0 0 32 32" aria-hidden="true"><path d="M9 7h14a5 5 0 0 1 5 5v7a5 5 0 0 1-5 5h-6l-6 5v-5H9a5 5 0 0 1-5-5v-7a5 5 0 0 1 5-5z" fill="none" stroke="#2f81f7" stroke-width="2.500" stroke-linejoin="round" /><circle cx="12" cy="15.500" r="2" fill="#3fb950" /><circle cx="20" cy="15.500" r="2" fill="#3fb950" /></svg>
);

const Card = ({ title, children }: { title: string; children: any }) => <main class="card"><div class="stack"><div class="row"><Logo /><h1>{title}</h1></div>{children}</div></main>;

function Login() {
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  const [code, setCode] = useState<string>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const go = async (e?: Event) => {
    e?.preventDefault();
    setBusy(true);
    setError("");
    try {
      const r = await post("/api/login", { name, password, code: code ?? "" });
      if (r.code) setCode("");
      else await boot();
    } catch (x) {
      // Right name and password, and this account also wants a code from the phone.
      if ((x as ApiError).needsCode && code === undefined) setCode("");
      else setError((x as Error).message);
    }
    setBusy(false);
  };
  return (
    <Card title="OpenBot Studio">
      <form class="stack" onSubmit={go}>
        <label class="field"><span class="label">Name</span><input class="input" autocomplete="username" value={name} onInput={(e) => setName(e.currentTarget.value)} autofocus /></label>
        <label class="field"><span class="label">Password</span><input class="input" type="password" autocomplete="current-password" value={password} onInput={(e) => setPassword(e.currentTarget.value)} /></label>
        {code !== undefined && <label class="field"><span class="label">Code from your authenticator app</span><input class="input" inputMode="numeric" autocomplete="one-time-code" value={code} onInput={(e) => setCode(e.currentTarget.value)} ref={(el) => el?.focus()} /><span class="hint">Lost your phone? Use one of the spare codes you saved.</span></label>}
        {error && <p class="err">{error}</p>}
        <Button type="submit" kind="go" busy={busy}>Sign in</Button>
      </form>
      <p class="dim small">No account yet? Ask the person who runs OpenBot for an invite link. On the computer it runs on, open the OpenBot app instead.</p>
    </Card>
  );
}

function Invite() {
  const [name, setName] = useState("");
  const [error, setError] = useState("");
  const [password, setPassword] = useState("");
  const [again, setAgain] = useState("");
  useEffect(() => { post("/api/invite", { invite: token }).then((r) => setName(r.name), (e) => setError(e.message)); }, []);
  const go = async (e: Event) => {
    e.preventDefault();
    if (password !== again) return toast("The two passwords are different.", true);
    if (await attempt(post("/api/invite", { invite: token, password }))) await boot();
  };
  if (error) return <Card title="This link can't be used"><p>{error}</p></Card>;
  if (!name) return null;
  return (
    <Card title={`Welcome, ${name}`}>
      <form class="stack" onSubmit={go}>
        <input type="text" autocomplete="username" value={name} hidden readOnly />
        <label class="field"><span class="label">Choose a password</span><input class="input" type="password" autocomplete="new-password" minLength={10} value={password} onInput={(e) => setPassword(e.currentTarget.value)} autofocus /><span class="hint">At least 10 characters.</span></label>
        <label class="field"><span class="label">Once more</span><input class="input" type="password" autocomplete="new-password" value={again} onInput={(e) => setAgain(e.currentTarget.value)} /></label>
        <Button type="submit" kind="go">Start</Button>
      </form>
    </Card>
  );
}

/** The first start: say where things will be kept, before anything large is downloaded. */
function Welcome() {
  useEffect(() => { bot.heard.add(track); bot.connect(); }, []);
  const done = async () => { if (await attempt(post("/api/storage/keep"))) stage.value = "ready"; };
  return (
    <Card title="Where should OpenBot keep its files?">
      <p class="dim">You can change both folders at any time in Settings.</p>
      <Folders />
      <Button kind="go" onClick={done}>Continue</Button>
    </Card>
  );
}

function Repair() {
  const [text, setText] = useState(problem.value);
  const again = async () => {
    try { await post("/api/storage/repair", {}); reconnect(); } catch (e) { setText((e as Error).message); }
  };
  // The app restarts itself with the new folders.
  const reconnect = () => {
    setText("Starting…");
    const timer = setInterval(async () => {
      try {
        const me = await get("/api/me");
        if (!me.problem) { clearInterval(timer); location.replace(`${location.pathname}#key=${token}`); location.reload(); }
      } catch { /* not up yet */ }
    }, 700);
  };
  return (
    <Card title="Your files can't be opened">
      <p class="note amber">{text}</p>
      <Folders repair onChange={reconnect} />
      <Button kind="go" onClick={again}>Try again</Button>
    </Card>
  );
}

function track(m: any) {
  if (m.t === "hello") jobs.value = Object.fromEntries((m.jobs ?? []).map((j: any) => [j.id, j]));
  if (m.t === "job") {
    jobs.value = { ...jobs.value, [m.job.id]: m.job };
    if (m.job.state === "done") toast(m.job.kind === "model" ? `${m.job.title} is ready.` : m.job.kind === "storage" ? "The folder has been moved." : `${m.job.title}: done.`);
    if (m.job.state === "failed") toast(`${m.job.title}: ${m.job.error}`, true);
  }
}

/** `news`: something changed while this page was open, so a new visitor deserves a word. */
async function countWaiting(news = true) {
  const list = await get("/api/conversations?mode=waiting").catch(() => []);
  if (news && list.length > waiting.peek() && !path.peek().startsWith("/inbox")) toast("Someone is asking for a person. Open the inbox.");
  waiting.value = list.length;
  document.title = list.length ? `(${list.length}) OpenBot Studio` : "OpenBot Studio";
}

function Main() {
  useEffect(() => {
    let connected = false;
    const f = (m: any) => {
      track(m);
      if (m.t === "settings" || m.t === "models") loadLanguages();
      // Someone may have asked for a person while the connection was gone.
      if (m.t === "conversation" || (m.t === "hello" && connected)) countWaiting();
      if (m.t === "hello") connected = true;
    };
    bot.heard.delete(track);
    bot.heard.add(f);
    bot.connect();
    countWaiting(false);
    const key = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === "k" && !document.querySelector("dialog[open]")) { e.preventDefault(); palette.value = true; }
    };
    addEventListener("keydown", key);
    return () => { bot.heard.delete(f); removeEventListener("keydown", key); };
  }, []);
  const [, area = "", id, tab, sub] = path.value.split("/");
  if (!canEdit.value && area !== "inbox") go("/inbox");
  return (
    <div class="shell">
      <TopBar area={area} id={id} tab={tab} />
      {area === "bot" && canEdit.value ? <Editor key={id} id={id} tab={tab || "flow"} sub={sub} />
        : area === "inbox" ? <Inbox id={id} />
        : area === "settings" && isOwner.value ? <Settings page={id || "ai"} sub={tab} />
        : <Home />}
      {palette.value && <Palette doc={area === "bot" ? bot.doc.value : null} />}
    </div>
  );
}

function TopBar({ area, id, tab }: { area: string; id: string; tab?: string }) {
  const doc = area === "bot" ? bot.doc.value : null;
  const showing = useSignal(false);
  const [own, setOwn] = useState<"" | "password" | "codes">("");
  const asFlow = (panel: "comments" | "history") => { beside.value = beside.value === panel ? "" : panel; if ((tab || "flow") !== "flow") { beside.value = panel; go(`/bot/${id}/flow`); } };
  const open = remarks.value.filter((r) => !r.done).length;
  const others = bot.people.value.filter((p) => p.id !== bot.me);
  const errors = issues.value.filter((i) => i.error).length;
  const active = Object.values(jobs.value).find((j) => j.state === "running");
  return (
    <header class="top">
      <a href="#/" class="logo" aria-label="OpenBot Studio, all bots" title="All bots"><Logo />{!doc && <b>OpenBot Studio</b>}</a>
      {doc ? (
        <b class="clip botname">{doc.name}</b>
      ) : (
        <nav class="tabs" aria-label="Main">
          {canEdit.value && <a href="#/" class={area === "" ? "on" : ""}>Bots</a>}
          <a href="#/inbox" class={area === "inbox" ? "on" : ""}>Inbox{waiting.value > 0 && <span class="count">{waiting.value}</span>}</a>
          {isOwner.value && <a href="#/settings/ai" class={area === "settings" ? "on" : ""}>Settings</a>}
        </nav>
      )}
      <button type="button" class="find" onClick={() => { palette.value = true; }}><Search size={14} /><span>Go to or do…</span><kbd>Ctrl K</kbd></button>
      <span class="grow" />
      {active && <span class="dim small hide-s clip" style="max-width:260px">{active.title} {active.total ? `${Math.round((active.done / active.total) * 100)}%` : "…"}</span>}
      {doc && <>
        {others.map((p) => <span class="who" key={p.id} title={`${p.name} is here too`}>{p.name.slice(0, 1).toUpperCase()}</span>)}
        <span class="dim small hide-s" role="status">{!bot.line?.up.value ? "Reconnecting…" : bot.saved.value ? "Saved" : "Saving…"}</span>
        <div class="popper">
          <Button kind="bare" aria-expanded={showing.value} onClick={() => { showing.value = !showing.value; }} title="Problems"><CircleAlert size={15} color={errors ? "var(--red)" : issues.value.length ? "var(--amber)" : "var(--green)"} />{issues.value.length}</Button>
          {showing.value && <Problems doc={doc} onClose={() => { showing.value = false; }} />}
        </div>
        <IconButton kind="bare" on={beside.value === "history" && (tab || "flow") === "flow"} label="History" onClick={() => asFlow("history")}><HistoryIcon size={16} /></IconButton>
        <IconButton kind="bare" on={beside.value === "comments" && (tab || "flow") === "flow"} label={open ? `Comments, ${open} open` : "Comments"} onClick={() => asFlow("comments")}><MessagesSquare size={16} color={open ? "var(--purple)" : undefined} /></IconButton>
        {(tab || "flow") === "flow" && flow.value !== MAIN && <Button on={running.value} aria-label="Run this flow" title="Run this flow by itself" onClick={() => { running.value = !running.value; testing.value = false; }}><Zap size={14} /><span class="hide-s">Run</span></Button>}
        <Button on={testing.value} aria-label="Test" title="Talk to the bot" onClick={() => { testing.value = !testing.value; running.value = false; if ((tab || "flow") !== "flow") { testing.value = true; go(`/bot/${id}/flow`); } }}><Play size={14} /><span class="hide-s">Test</span></Button>
        <Button kind="go" aria-label="Publish" onClick={() => { publishing.value = true; }}><CloudUpload size={15} /><span class="hide-s">Publish</span></Button>
        {waiting.value > 0 && <a class="btn icon bare inboxed" href="#/inbox" title="Someone is waiting" aria-label="Someone is waiting"><MessageSquareText size={16} color="var(--red)" /></a>}
      </>}
      <IconButton kind="bare" label={user.value?.name ?? ""} onClick={(e) => menuUnder(e.currentTarget, [
        { label: `${user.value?.name}, ${user.value?.role}`, run: () => {} }, { label: `Version ${version.value}`, run: () => {} }, null,
        ...(user.value?.id === "owner" ? [] : [{ label: "Change my password", icon: <KeyRound size={15} />, run: () => setOwn("password") }, { label: "Sign-in codes", icon: <ShieldCheck size={15} />, run: () => setOwn("codes") }, null]),
        { label: "Sign out", icon: <LogOut size={15} />, run: async () => { await attempt(post("/api/logout")); user.value = null; stage.value = "login"; } },
      ])}><span class="who me">{user.value?.name.slice(0, 1).toUpperCase()}</span></IconButton>
      {own === "password" && <PasswordDialog onClose={() => setOwn("")} />}
      {own === "codes" && <CodesDialog onClose={() => setOwn("")} />}
    </header>
  );
}

function PasswordDialog({ onClose }: { onClose: () => void }) {
  const [old, setOld] = useState("");
  const [fresh, setFresh] = useState("");
  const [again, setAgain] = useState("");
  const run = async () => {
    if (fresh !== again) return toast("The two passwords are different.", true);
    if (await attempt(post("/api/me/password", { old, new: fresh }), "Changed. Other devices have to sign in again.")) onClose();
  };
  return (
    <Dialog title="Change my password" onClose={onClose} footer={<><Button onClick={onClose}>Cancel</Button><Button kind="go" disabled={!old || !fresh} onClick={run}>Change</Button></>}>
      <Field label="Current password"><input class="input" type="password" autocomplete="current-password" value={old} onInput={(e) => setOld(e.currentTarget.value)} /></Field>
      <Field label="New password" hint="At least 10 characters."><input class="input" type="password" autocomplete="new-password" value={fresh} onInput={(e) => setFresh(e.currentTarget.value)} /></Field>
      <Field label="Once more"><input class="input" type="password" autocomplete="new-password" value={again} onInput={(e) => setAgain(e.currentTarget.value)} /></Field>
    </Dialog>
  );
}

/** A second proof at sign-in: six digits from an app on the phone. */
function CodesDialog({ onClose }: { onClose: () => void }) {
  const [setup, setSetup] = useState<{ secret: string; url: string }>();
  const [code, setCode] = useState("");
  const [spare, setSpare] = useState<string[]>();
  const [password, setPassword] = useState("");
  const begin = async () => { const r = await attempt(post("/api/me/codes")); if (r) setSetup(r); };
  const finish = async () => { const r = await attempt(post("/api/me/codes", { secret: setup!.secret, code })); if (r) setSpare(r.codes); };
  const off = async () => { if (await attempt(call("DELETE", "/api/me/codes", { password }), "Switched off.")) onClose(); };
  const drawn = setup && qr(setup.url);
  if (spare) return (
    <Dialog title="Sign-in codes are on" onClose={onClose} footer={<Button kind="go" onClick={onClose}>I have kept them</Button>}>
      <p>Keep these spare codes somewhere safe. Each works once, for the day you don't have your phone. They aren't shown again.</p>
      <pre class="code">{spare.join("\n")}</pre>
    </Dialog>
  );
  return (
    <Dialog title="Sign-in codes" onClose={onClose} footer={setup ? <><Button onClick={onClose}>Cancel</Button><Button kind="go" disabled={code.replace(/\D/g, "").length !== 6} onClick={finish}>Switch on</Button></> : undefined}>
      {!setup ? <>
        <p>With codes on, signing in also needs six digits from an app on your phone, such as Aegis or FreeOTP+. A stolen password alone is then useless.</p>
        <div><Button kind="go" onClick={begin}>Set up codes</Button></div>
        <details><summary class="dim">Switch codes off</summary><div class="row" style="padding-top:10px"><input class="input" type="password" autocomplete="current-password" placeholder="Your password" aria-label="Your password" value={password} onInput={(e) => setPassword(e.currentTarget.value)} /><Button kind="bad" disabled={!password} onClick={off}>Switch off</Button></div></details>
      </> : <>
        <p>Scan this with the app, then enter the code it shows.</p>
        <svg class="qr" viewBox={`0 0 ${drawn!.n} ${drawn!.n}`} role="img" aria-label="QR code for your authenticator app"><rect width={drawn!.n} height={drawn!.n} fill="#fff" /><path d={drawn!.d} fill="#000" /></svg>
        <p class="dim small">Can't scan? Enter this key in the app: <code>{setup.secret}</code></p>
        <Field label="Code"><Text value={code} onChange={setCode} onEnter={finish} placeholder="123 456" /></Field>
      </>}
    </Dialog>
  );
}

render(<App />, document.getElementById("app")!);
