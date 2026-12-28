// Settings about other systems, and about looking after the installation.
import { Download, FileUp, Pencil, Plus, RotateCcw, Search, Send, Trash2 } from "lucide-preact";
import { useEffect, useState } from "preact/hooks";
import { call, del, get, post, put } from "../lib/net";
import type { Connection } from "../lib/types";
import { ago, attempt, Button, confirm, CopyText, count, Dialog, Field, IconButton, mb, Num, pickFile, Select, Snippet, Text, toast, Toggle, useLoad, useSettled } from "../lib/ui";
import { Connections } from "./Connections";
import { Rows } from "./fields";
import { Group, type PageProps } from "./Settings";
import { SignIns } from "./SignIns";
import { languageName, save as saveFile } from "./state";

const ofKind = ({ data }: PageProps, kind: string) => (data.settings.connections as Connection[]).filter((c) => data.apis.find((a) => a.def.id === c.api)?.def.kind === kind);

// ---- Translation -----------------------------------------------------------------------------------

export function TranslationPage(p: PageProps) {
  const { data, save } = p;
  const list = ofKind(p, "translate");
  const [query, setQuery] = useState("");
  const words = useSettled(query);
  const [memory, reload] = useLoad<any[]>(() => get(`/api/memory?q=${encodeURIComponent(words)}`), [words]);
  const fix = async (m: any, result: string) => { if (result !== m.result) { await attempt(put("/api/memory", { from: m.from, to: m.to, id: m.id, result }), result ? "Corrected." : "Forgotten."); reload(); } };
  return (
    <>
      <h1>Translation</h1>
      <p class="dim">Used to answer in languages a bot isn't written in, to translate its texts for you, and to show your staff what visitors mean. Without a service of its own, your AI model does it.</p>
      <Field label="Translates with"><Select value={data.settings.translator} options={[["", list.length ? `The first service that is on, or the AI model` : "The AI model"], ...list.map((c): [string, string] => [c.id, c.name]), ["off", "Nothing: never translate"]]} onChange={(translator) => save({ translator })} /></Field>
      <Connections kind="translate" {...p} />
      <details><summary class="dim">Run a translation service on this computer</summary><div class="stack tight" style="padding-top:10px">
        <p class="dim small">LibreTranslate is free software and works offline. Load only the languages you need; each takes about 100 MB.</p>
        <Snippet text={"docker run -d --name libretranslate --restart unless-stopped -p 127.0.0.1:5000:5000 \\\n  -e LT_LOAD_ONLY=en,hi,bn,ta,ur -v libretranslate:/home/libretranslate/.local \\\n  libretranslate/libretranslate"} />
        <p class="dim small">For Kannada, Assamese and the other scheduled languages of India, Bhashini is more complete. It is a government service, needs a free account and works online.</p>
      </div></details>
      <Group title="Translations so far">
        <p class="dim">Each is made once and used again. Correct one here and the bot uses yours from then on.</p>
        <div class="searchbox"><Search size={16} /><Text value={query} onChange={setQuery} placeholder="Search" aria-label="Search translations" /></div>
        {memory && !memory.length && <p class="dim">{query ? "Nothing has that." : "None yet."}</p>}
        {!!memory?.length && <div class="panel list">{memory.map((m) => <Translation key={m.from + m.to + m.id} m={m} onFix={(t) => fix(m, t)} />)}</div>}
      </Group>
    </>
  );
}

function Translation({ m, onFix }: { m: any; onFix: (text: string) => void }) {
  const [text, setText] = useState(m.result);
  return (
    <div class="memory">
      <p dir="auto"><span class="dim small">{languageName(m.from)}</span><br />{m.text}</p>
      <div><span class="dim small">{languageName(m.to)}{m.fixed && ", corrected"}</span><Text rows={2} dir="auto" lang={m.to} value={text} onChange={setText} aria-label="Translation" /></div>
      <div class="row"><Button disabled={text.trim() === m.result || !text.trim()} onClick={() => onFix(text.trim())}>Save</Button><IconButton kind="bare" label="Forget this translation" onClick={() => onFix("")}><Trash2 size={15} /></IconButton></div>
    </div>
  );
}

// ---- Email -----------------------------------------------------------------------------------------

export function EmailPage(p: PageProps) {
  const { data, save } = p;
  const list = ofKind(p, "email");
  const [to, setTo] = useState("");
  const [busy, setBusy] = useState(false);
  const test = async () => { setBusy(true); const r = await attempt(post("/api/mail/test", { to })); setBusy(false); if (r) toast(r.text); };
  return (
    <>
      <h1>Email</h1>
      <p class="dim">For the “Send an email” step: booking notes for your office, confirmations for visitors. Use the mail server you already have.</p>
      <Connections kind="email" {...p} />
      {list.length > 1 && <Field label="Send with"><Select value={data.settings.mailer} options={[["", "The first one that is on"], ...list.map((c): [string, string] => [c.id, c.name])]} onChange={(mailer) => save({ mailer })} /></Field>}
      {list.length > 0 && <Field label="Try it"><div class="row"><Text type="email" value={to} onChange={setTo} placeholder="you@example.org" onEnter={test} /><Button busy={busy} disabled={!to.includes("@")} onClick={test}><Send size={15} />Send a test</Button></div></Field>}
      <Group title="Mailboxes">
        <p class="dim">Automations can start when an email arrives, such as a booking request or an invoice. Emails that are there already are left alone.</p>
        <Connections kind="mailbox" {...p} />
      </Group>
      <p class="dim small">Gmail, Outlook and many offices need an “app password” here instead of the usual one. One conversation can send five emails an hour, and an address that visitors type gets no more than that, so nobody can use a bot to flood a mailbox.</p>
    </>
  );
}

// ---- Tools and databases -------------------------------------------------------------------------------

export function ToolsPage(p: PageProps) {
  return (
    <>
      <h1>Tools and databases</h1>
      <p class="dim">What agents and flows can use beyond OpenBot. Connect it once here, and choose in each bot what it may use of it.</p>
      <Group title="MCP servers">
        <p class="dim">Programs offer their tools to agents through the Model Context Protocol: files, calendars, code, maps and much more. Then add their tools to a bot under Tools, MCP server.</p>
        <Connections kind="mcp" {...p} />
      </Group>
      <Group title="Databases">
        <p class="dim">For “Ask a database” steps. A connection only reads unless you allow more, and what visitors say never becomes part of a command.</p>
        <Connections kind="database" {...p} />
      </Group>
      <p class="dim small">Which websites tools may reach, and which folders flows may use, is set under <a href="#/settings/safety">Safety</a>.</p>
    </>
  );
}

// ---- Passwords and keys for flows --------------------------------------------------------------------

export function SecretsPage(p: PageProps) {
  const { data, save } = p;
  const secrets = data.settings.secrets as Record<string, string>;
  const [adding, add] = useState<{ name: string; value: string; old?: boolean }>();
  const run = async () => { await save({ secrets: { ...secrets, [adding!.name]: adding!.value } }, "Saved."); add(undefined); };
  return (
    <>
      <div class="row wrap"><h1 class="grow">Passwords and keys</h1><Button kind="go" onClick={() => add({ name: "", value: "" })}><Plus size={15} />Add one</Button></div>
      <p class="dim">What flows need to use other systems. In tools, and in “Call an API”, “Run code” and “Send an email” steps, they are written <code>{"{{secret.name}}"}</code>. They are never sent to visitors, never shown again here, and never put into files or exported websites.</p>
      {Object.keys(secrets).length ? (
        <div class="panel list">{Object.keys(secrets).sort().map((name) => (
          <div class="row" key={name}><span class="grow"><code>secret.{name}</code></span><span class="dim">••••••••</span><Button onClick={() => add({ name, value: "", old: true })}>Replace</Button>
            <IconButton kind="bare" label={`Remove ${name}`} onClick={async () => { if (await confirm(`Remove ${name}?`, "Steps that use it stop working.", "Remove")) { const { [name]: _, ...rest } = secrets; save({ secrets: rest }, "Removed."); } }}><Trash2 size={15} /></IconButton></div>
        ))}</div>
      ) : <p class="empty">None yet.</p>}
      <Group title="Sign-ins"><SignIns {...p} /></Group>
      {adding && <Dialog title={adding.old ? `Replace ${adding.name}` : "Add a password or key"} onClose={() => add(undefined)} footer={<><Button onClick={() => add(undefined)}>Cancel</Button><Button kind="go" disabled={!adding.name || !adding.value} onClick={run}>Save</Button></>}>
        {!adding.old && <Field label="Name" hint={<>Written <code>{`{{secret.${adding.name || "ticket_api"}}}`}</code></>}><Text value={adding.name} onChange={(name) => add({ ...adding, name: name.replace(/[^\p{L}\p{N}_]/gu, "_") })} autoFocus placeholder="ticket_api" /></Field>}
        <Field label="Value"><Text type="password" value={adding.value} onChange={(value) => add({ ...adding, value })} autoFocus={adding.old} /></Field>
      </Dialog>}
    </>
  );
}

// ---- Keys for other programs -------------------------------------------------------------------------

const ROLES: [string, string][] = [["operator", "Reads and answers conversations, sends events"], ["editor", "Also builds, tests and publishes bots"], ["owner", "Everything, settings and accounts too"]];

export function KeysPage() {
  const [keys, reload] = useLoad<any[]>(() => get("/api/keys"));
  const [bots] = useLoad<any[]>(() => get("/api/bots"));
  const [adding, add] = useState<{ name: string; role: string; readonly: boolean; bots: string[]; days: number }>();
  const [made, setMade] = useState("");
  const run = async () => { const r = await attempt(post("/api/keys", adding)); if (r) { setMade(r.key); add(undefined); reload(); } };
  const base = location.origin;
  return (
    <>
      <div class="row wrap"><h1 class="grow">API keys</h1><Button kind="go" onClick={() => add({ name: "", role: "operator", readonly: false, bots: [], days: 365 })}><Plus size={15} />New key</Button></div>
      <p class="dim">For your own programs, build scripts and monitoring. Everything the studio does can be done over the API; <a href="/api/openapi.json" target="_blank">openapi.json</a> describes it. Talking to a published bot needs no key.</p>
      {keys?.length ? (
        <div class="panel list">{keys.map((k) => {
          const gone = k.until && k.until * 1000 < Date.now();
          return (
            <div class="row wrap" key={k.id}><b>{k.name}</b><code>…{k.tail}</code><span class="tag">{k.role}{k.readonly && ", only reads"}</span>{k.bots && <span class="tag">{k.bots.split(",").map((b: string) => bots?.find((x) => x.id === b)?.name ?? b).join(", ")}</span>}
              <span class="grow" /><span class={`small ${gone ? "err" : "dim"}`}>{gone ? "Expired" : k.until ? `until ${new Date(k.until * 1000).toLocaleDateString()}` : "never expires"}{k.seen ? `, last used ${ago(k.seen)}` : ", not used yet"}</span>
              <IconButton kind="bare" label={`Remove ${k.name}`} onClick={async () => { if (await confirm(`Remove ${k.name}?`, "Programs that use it are locked out at once.", "Remove")) { await attempt(del(`/api/keys/${k.id}`)); reload(); } }}><Trash2 size={15} /></IconButton></div>
          );
        })}</div>
      ) : <p class="empty">No keys yet.</p>}
      <details><summary class="dim">Numbers for Prometheus and Grafana</summary><div class="stack tight" style="padding-top:10px"><p class="dim small">Make a key that only reads, and add this to prometheus.yml:</p>
        <Snippet text={`scrape_configs:\n  - job_name: openbot\n    scheme: ${base.split(":")[0]}\n    authorization: { credentials: obk_… }\n    static_configs: [{ targets: ["${location.host}"] }]`} /></div></details>
      {adding && <Dialog title="New API key" onClose={() => add(undefined)} footer={<><Button onClick={() => add(undefined)}>Cancel</Button><Button kind="go" disabled={!adding.name.trim()} onClick={run}>Make the key</Button></>}>
        <Field label="Name" hint="What will use it."><Text value={adding.name} onChange={(name) => add({ ...adding, name })} autoFocus placeholder="Ticket system" /></Field>
        <Field label="May"><Select value={adding.role} options={ROLES} onChange={(role) => add({ ...adding, role })} /></Field>
        <Toggle label="Only read, never change anything" value={adding.readonly} onChange={(readonly) => add({ ...adding, readonly })} />
        <Field label="Only for" hint="None chosen: all bots."><div class="picks">{bots?.map((b) => { const on = adding.bots.includes(b.id); return <Button key={b.id} on={on} onClick={() => add({ ...adding, bots: on ? adding.bots.filter((x) => x !== b.id) : [...adding.bots, b.id] })}>{b.name}</Button>; })}</div></Field>
        <Field label="Works for"><Select value={String(adding.days)} options={[["30", "30 days"], ["90", "90 days"], ["365", "A year"], ["0", "Until I remove it"]]} onChange={(d) => add({ ...adding, days: Number(d) })} /></Field>
      </Dialog>}
      {made && <Dialog title="Your new key" onClose={() => setMade("")} footer={<Button kind="go" onClick={() => setMade("")}>I have copied it</Button>}>
        <p>It isn't shown again.</p><pre class="code">{made}</pre><div><CopyText text={made} /></div>
        <Snippet text={`curl -H "authorization: Bearer ${made}" ${base}/api/bots`} />
      </Dialog>}
    </>
  );
}

// ---- Webhooks ------------------------------------------------------------------------------------------

const EVENTS: [string, string][] = [["started", "A conversation starts"], ["message", "Someone writes, or the bot answers"], ["handoff", "Someone asks for a person"], ["goal", "A result is counted"], ["miss", "Something isn't understood"], ["rating", "An answer is rated"], ["ended", "A conversation ends"], ["run", "An automation has finished or failed"]];

export function HooksPage({ data, reload }: PageProps) {
  const [bots] = useLoad<any[]>(() => get("/api/bots"));
  const [editing, edit] = useState<any>();
  const [looking, look] = useState<any>();
  const hooks = data.settings.hooks as any[];
  const test = async (h: any) => { const r = await attempt(post(`/api/hooks/${h.id}`)); if (r) toast(`It answered: ${r.text}`); };
  return (
    <>
      <div class="row wrap"><h1 class="grow">Webhooks</h1><Button kind="go" onClick={() => edit({ id: "", name: "", url: "", secret: "", events: ["goal", "handoff"], bots: [], enabled: true })}><Plus size={15} />Add a webhook</Button></div>
      <p class="dim">OpenBot tells another system when something happens, such as n8n, Node-RED, a spreadsheet script or your own server. What can't be delivered is tried again for a day and a half.</p>
      {hooks.length ? <div class="panel list">{hooks.map((h) => (
        <div class="row wrap" key={h.id}><b>{h.name}</b><span class="grow dim clip">{h.url}</span>{!h.enabled && <span class="tag">Off</span>}<span class="dim small">{h.events.length ? count(h.events.length, "event") : "everything"}</span>
          <Button onClick={() => look(h)}>Deliveries</Button><Button onClick={() => test(h)}>Test</Button><IconButton kind="bare" label={`Edit ${h.name}`} onClick={() => edit(structuredClone(h))}><Pencil size={15} /></IconButton>
          <IconButton kind="bare" label={`Remove ${h.name}`} onClick={async () => { if (await confirm(`Remove ${h.name}?`, "It is told nothing any more.", "Remove")) { await attempt(del(`/api/hooks/${h.id}`)); reload(); } }}><Trash2 size={15} /></IconButton></div>
      ))}</div> : <p class="empty">None yet.</p>}
      {editing && <Dialog title={editing.id ? editing.name : "Add a webhook"} onClose={() => edit(undefined)} footer={<><Button onClick={() => edit(undefined)}>Cancel</Button><Button kind="go" disabled={!editing.url.trim()} onClick={async () => { if (await attempt(post("/api/hooks", editing), "Saved.")) { edit(undefined); reload(); } }}>Save</Button></>}>
        <Field label="Address"><Text value={editing.url} onChange={(url) => edit({ ...editing, url })} autoFocus placeholder="https://n8n.example.org/webhook/openbot" /></Field>
        <Field label="Tell it when" hint="None chosen: always."><div class="stack tight">{EVENTS.map(([id, name]) => <label class="check" key={id}><input type="checkbox" checked={editing.events.includes(id)} onChange={(e) => edit({ ...editing, events: e.currentTarget.checked ? [...editing.events, id] : editing.events.filter((x: string) => x !== id) })} /><span>{name}</span></label>)}</div></Field>
        {!!bots?.length && <Field label="Only for" hint="None chosen: all bots."><div class="picks">{bots.map((b) => { const on = editing.bots.includes(b.id); return <Button key={b.id} on={on} onClick={() => edit({ ...editing, bots: on ? editing.bots.filter((x: string) => x !== b.id) : [...editing.bots, b.id] })}>{b.name}</Button>; })}</div></Field>}
        <Field label="Name"><Text value={editing.name} onChange={(name) => edit({ ...editing, name })} /></Field>
        <Field label="Secret" hint={<>Signs every message: <code>x-openbot-signature</code> is <code>sha256=</code> and the HMAC-SHA256 of <code>x-openbot-timestamp</code>, a dot and the body. Empty makes one.</>}><Text type="password" value={editing.secret} onChange={(secret) => edit({ ...editing, secret })} /></Field>
        <Toggle label="On" value={editing.enabled} onChange={(enabled) => edit({ ...editing, enabled })} />
      </Dialog>}
      {looking && <Deliveries hook={looking} onClose={() => look(undefined)} />}
    </>
  );
}

function Deliveries({ hook, onClose }: { hook: any; onClose: () => void }) {
  const [list, reload] = useLoad<any[]>(() => get(`/api/hooks/${hook.id}`));
  const pretty = (b: string) => { try { return JSON.stringify(JSON.parse(b), null, 2); } catch { return b; } };
  useEffect(() => { const t = setInterval(reload, 4000); return () => clearInterval(t); }, []);
  return (
    <Dialog wide title={`Sent to ${hook.name}`} onClose={onClose}>
      {list && !list.length && <p class="dim">Nothing has been sent yet.</p>}
      {list?.map((d) => (
        <details key={d.n}><summary class="row"><span class={`tag ${d.state === "sent" ? "green" : d.state === "waiting" ? "amber" : "red"}`}>{d.state === "sent" ? "Delivered" : d.state === "waiting" ? "Waiting" : "Given up"}</span><b>{d.event}</b><span class="grow dim clip">{d.reply}</span><span class="dim small">{ago(d.at)}{d.tries > 1 && `, ${d.tries} tries`}</span></summary><pre class="code">{pretty(d.body)}</pre></details>
      ))}
    </Dialog>
  );
}

// ---- Teams and saved replies --------------------------------------------------------------------------

export function TeamsPage({ data, save }: PageProps) {
  const [teams, setTeams] = useState<{ name: string }[]>((data.settings.teams as string[]).map((name) => ({ name })));
  const [replies, setReplies] = useState<{ name: string; text: string }[]>(data.settings.replies);
  const dirty = JSON.stringify([teams.map((t) => t.name), replies]) !== JSON.stringify([data.settings.teams, data.settings.replies]);
  return (
    <>
      <div class="row sticky"><h1 class="grow">Teams and saved replies</h1><Button kind="go" disabled={!dirty} onClick={() => save({ teams: teams.map((t) => t.name.trim()).filter(Boolean), replies: replies.filter((r) => r.name.trim() && r.text.trim()) }, "Saved.")}>Save</Button></div>
      <Group title="Teams">
        <p class="dim">“Ask a person” steps can call a team, and colleagues can pass a conversation to one.</p>
        <Rows items={teams} blank={() => ({ name: "" })} add="Add a team" onChange={setTeams}>{(t, set) => <Text value={t.name} onChange={(name) => set({ name })} placeholder="Ticket office" />}</Rows>
      </Group>
      <Group title="Saved replies">
        <p class="dim">Answers your staff give often. In the inbox they are one click away.</p>
        <Rows items={replies} blank={() => ({ name: "", text: "" })} add="Add a reply" onChange={setReplies}>{(r, set) => <><Text value={r.name} onChange={(name) => set({ name })} placeholder="Name, such as Group booking" /><Text rows={3} value={r.text} onChange={(text) => set({ text })} placeholder="Schools can book by writing to…" dir="auto" /></>}</Rows>
      </Group>
    </>
  );
}

// ---- Backups --------------------------------------------------------------------------------------------

export function BackupsPage({ data, save }: PageProps) {
  const [info, reload] = useLoad<any>(() => get("/api/backups"), [data]);
  const [folder, setFolder] = useState(data.settings.backups.folder);
  const [busy, setBusy] = useState(false);
  const b = data.settings.backups;
  const set = (part: any) => save({ backups: { ...b, ...part } });
  const run = async () => { setBusy(true); await attempt(post("/api/backups"), "Backup made."); setBusy(false); reload(); };
  const again = () => { toast("Everything is back. The studio reloads."); setTimeout(() => location.reload(), 1500); };
  const restore = async (name: string) => {
    if (!(await confirm("Bring this backup back?", "Bots, documents, conversations, accounts and settings become what they were then. What you have now is backed up first.", "Bring it back"))) return;
    setBusy(true);
    if (await attempt(post(`/api/backups/${name}`))) again();
    setBusy(false);
  };
  const bring = async () => {
    const [f] = await pickFile(".openbot-backup");
    if (!f || !(await confirm(`Bring ${f.name} back?`, "Everything here becomes what is in the file. What you have now is backed up first.", "Bring it back"))) return;
    setBusy(true);
    if (await attempt(call("PUT", "/api/backups", f))) again();
    setBusy(false);
  };
  return (
    <>
      <div class="row wrap"><h1 class="grow">Backups</h1><Button onClick={bring} disabled={busy}><FileUp size={15} />Restore from a file</Button><Button kind="go" busy={busy} onClick={run}>Back up now</Button></div>
      <p class="dim">One file with all bots, documents, conversations, accounts and settings, passwords included. Keep it as safe as the computer itself. Voices and models aren't in it; they can be downloaded again.</p>
      <div class="two">
        <Field label="By itself"><Select value={b.every} options={[["day", "Every day"], ["week", "Every week"], ["off", "Never"]]} onChange={(every) => set({ every })} /></Field>
        <Field label="Keep the last"><Num value={b.keep} min={1} max={365} onChange={(keep) => set({ keep })} /></Field>
      </div>
      <Field label="Folder" hint="Empty keeps them in the projects folder. A folder on another drive also helps when this one breaks."><div class="row"><Text value={folder} onChange={setFolder} placeholder={info?.folder} /><Button disabled={folder === b.folder} onClick={() => set({ folder: folder.trim() })}>Save</Button></div></Field>
      {info && (info.files.length ? <div class="panel list">{info.files.map((f: any) => (
        <div class="row" key={f.name}><span class="grow clip">{f.name.replace(".openbot-backup", "")}</span><span class="dim small">{mb(f.size)}</span><span class="dim small">{ago(f.at)}</span>
          <IconButton kind="bare" label="Save this file" onClick={() => saveFile(`/api/backups/${f.name}`)}><Download size={15} /></IconButton><IconButton kind="bare" label="Bring it back" onClick={() => restore(f.name)}><RotateCcw size={15} /></IconButton>
          <IconButton kind="bare" label="Delete" onClick={async () => { if (await confirm("Delete this backup?", f.name, "Delete")) { await attempt(del(`/api/backups/${f.name}`)); reload(); } }}><Trash2 size={15} /></IconButton></div>
      ))}</div> : <p class="empty">No backups yet.</p>)}
    </>
  );
}
