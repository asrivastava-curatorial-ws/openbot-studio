import { Pencil, Plus, Trash2 } from "lucide-preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { del, get, post } from "../lib/net";
import type { ApiDef, Connection } from "../lib/types";
import { attempt, Button, confirm, CopyText, Dialog, Field, IconButton, menuUnder, Select, Snippet, Text, toast, Toggle, useLoad } from "../lib/ui";
import type { Data } from "./Settings";
import { type Begin, Filled, SecretField, SignInDialog } from "./SignIns";

const LOGIN = { password: "User name and password", token: "A sign-in (OAuth 2)" };
const OPTION: Record<string, string> = { ...LOGIN, starttls: "STARTTLS (usual, port 587)", tls: "TLS from the start (port 465)", none: "No encryption, only on your own network" };
/** The same words mean something else for mailboxes and databases. */
const OPTIONS: Record<string, Record<string, string>> = {
  mailbox: { ...LOGIN, tls: "TLS from the start (usual, port 993)", starttls: "STARTTLS (port 143)", off: "No encryption, only on your own network", seen: "Mark them as read", nothing: "Leave them as they are" },
  database: { prefer: "When the server can", require: "Always, and check the certificate", off: "No encryption, only on your own network", yes: "Yes", no: "No, it may also change data" },
};

/** Where a connection leads, in a few words. */
const leads = (kind: string, v: Record<string, string>) => kind === "email" ? v.from ?? v.host ?? "" : kind === "mailbox" ? `${v.user ?? ""} at ${v.host ?? ""}` : kind === "database" ? v.file ?? `${v.database ?? ""} at ${v.host ?? ""}` : v.command ? `${v.command} ${v.args ?? ""}` : v.url ?? "";
const ADD: Record<string, string> = { channel: "Connect a channel", chat: "Add a model server", translate: "Add a translation service", email: "Add a mail server", mcp: "Connect an MCP server", database: "Connect a database", mailbox: "Connect a mailbox" };

/** Whether messages come in through an address of ours, instead of a line we keep open or questions we ask. */
const needsPublic = (def: ApiDef) => !!def.webhook && !def.socket && !def.calls?.poll && !["mattermost", "rocketchat", "zulip", "nextcloud-talk", "android-sms", "webhook"].includes(def.id);

/** The uses of one kind of API: model servers, voice engines or channels. */
export function Connections({ kind, data, reload }: { kind: string; data: Data; reload: () => void }) {
  const defs = data.apis.map((a) => a.def as ApiDef).filter((d) => d.kind === kind);
  const list = (data.settings.connections as Connection[]).filter((c) => defs.some((d) => d.id === c.api));
  const [editing, edit] = useState<Connection>();
  const [bots] = useLoad<any[]>(() => get("/api/bots"));
  const add = (def: ApiDef) => edit({ id: "", api: def.id, name: "", enabled: true, bot: (bots?.find((b) => b.live) ?? bots?.[0])?.id ?? "", voice: true, values: Object.fromEntries(def.fields.map((f) => [f.key, f.value])), start: "" });
  const sorted = [...defs].sort((a, b) => a.name.localeCompare(b.name));
  const remove = async (c: Connection) => {
    if (await confirm(`Remove ${c.name}?`, "Its keys and settings are deleted.", "Remove")) { await attempt(del(`/api/connections/${c.id}`), "Removed."); reload(); }
  };
  return (
    <>
      {!!list.length && (
        <div class="panel list">
          {list.map((c) => {
            const s = data.status[c.id];
            return (
              <div class="row wrap" key={c.id}>
                <b>{c.name}</b>
                <span class="grow dim clip">{kind === "channel" ? `answers with ${bots?.find((b) => b.id === c.bot)?.name ?? "no bot"}` : leads(kind, c.values)}</span>
                {s && <span class={`tag ${s.state === "ok" ? "green" : s.state === "error" ? "red" : "amber"}`} title={s.text}>{s.state === "ok" ? "Connected" : s.state === "error" ? "Not working" : "Connecting"}</span>}
                {!c.enabled && <span class="tag">Off</span>}
                <IconButton kind="bare" label={`Edit ${c.name}`} onClick={() => edit(structuredClone(c))}><Pencil size={15} /></IconButton>
                <IconButton kind="bare" label={`Remove ${c.name}`} onClick={() => remove(c)}><Trash2 size={15} /></IconButton>
                {s?.state === "error" && <p class="small err" style="flex-basis:100%">{s.text}</p>}
              </div>
            );
          })}
        </div>
      )}
      {kind === "channel" && !list.length && <div class="starts services">{sorted.map((d) => <button type="button" key={d.id} onClick={() => add(d)}><b>{d.name}</b><span class="dim small">{needsPublic(d) ? "Needs a public address" : "Works from any network"}</span></button>)}</div>}
      <div><Button onClick={(e) => menuUnder(e.currentTarget, sorted.map((d) => ({ label: d.name, run: () => add(d) })))}><Plus size={15} />{ADD[kind] ?? "Add an engine"}</Button></div>
      {editing && <ConnectionDialog data={data} def={defs.find((d) => d.id === editing.api)!} start={editing} bots={bots ?? []} onClose={() => edit(undefined)} onSaved={reload} />}
    </>
  );
}

function ConnectionDialog({ def, start, bots, data, onClose, onSaved }: { def: ApiDef; start: Connection; bots: any[]; data: Data; onClose: () => void; onSaved: () => void }) {
  const [c, set] = useState(start);
  const [result, setResult] = useState<{ ok: boolean; text: string }>();
  const said = useRef<HTMLParagraphElement>(null);
  useEffect(() => said.current?.scrollIntoView({ block: "nearest" }), [result]);
  const [models, setModels] = useState<string[]>([]);
  const [busy, setBusy] = useState("");
  const [signing, sign] = useState<Begin>();
  const channel = def.kind === "channel";
  const value = (key: string, v: string) => set({ ...c, values: { ...c.values, [key]: v } });
  const testable = !!def.calls?.test || !!def.calls?.models || ["chat", "mcp", "database", "mailbox"].includes(def.kind);
  const test = async () => {
    setBusy("test");
    try {
      const r = await post("/api/connections/test", { connection: c });
      setResult({ ok: !r.failed, text: r.text });
      if (Array.isArray(r.models)) setModels(r.models);
      if (r.values) set({ ...c, values: { ...c.values, ...r.values } });
    } catch (e) {
      setResult({ ok: false, text: (e as Error).message });
    }
    setBusy("");
  };
  const save = async () => {
    setBusy("save");
    const done = await attempt(post("/api/connections", c));
    setBusy("");
    if (!done) return;
    onSaved();
    // New channels have an address or id to copy, which only exists now.
    if (channel && !c.id && (def.webhook || def.id === "phone")) {
      const fresh: Data = await get("/api/settings");
      set(fresh.settings.connections.find((x: Connection) => x.id === done.id));
      toast("Saved. Copy the details below into the other side.");
    } else {
      toast("Saved.");
      onClose();
    }
  };
  // Servers on the web say themselves where people sign in to them.
  const signIn = async () => {
    setBusy("sign");
    const found = await attempt(post("/api/signins/find", { url: c.values.url }));
    setBusy("");
    if (found) sign({ ...found, name: c.name || found.name });
  };
  const base = data.settings.publicUrl || "https://YOUR-PUBLIC-ADDRESS";
  const live = bots.find((b) => b.id === c.bot)?.live > 0;
  return (
    <Dialog title={c.id ? c.name : def.name} onClose={onClose}
      footer={<>{testable && <Button busy={busy === "test"} onClick={test}>Test</Button>}<span class="grow" /><Button onClick={onClose}>{c.id && !start.id ? "Close" : "Cancel"}</Button><Button kind="go" busy={busy === "save"} onClick={save}>Save</Button></>}>
      <p class="dim">{def.about}{def.docs && <> <a href={def.docs} target="_blank" rel="noopener noreferrer">Documentation</a></>}</p>
      {channel && <>
        <Field label="Answers with"><Select value={c.bot} options={bots.map((b): [string, string] => [b.id, b.name])} onChange={(bot) => set({ ...c, bot })} /></Field>
        {c.bot && !live && <p class="note amber">This bot isn't published yet, so it won't answer.</p>}
      </>}
      {def.fields.map((f) => (
        <Field key={f.key} label={f.label} hint={f.hint || (f.generate && !c.values[f.key] ? "Made for you when you save." : undefined)}>
          {f.secret && !channel ? <SecretField f={f} value={c.values[f.key] ?? ""} onChange={(v) => value(f.key, v)}>{def.kind === "mcp" && !def.run?.length && <Button busy={busy === "sign"} disabled={!c.values.url} onClick={signIn}>Sign in</Button>}</SecretField>
            : <Filled f={f} value={c.values[f.key] ?? ""} options={OPTIONS[def.kind] ?? OPTION} list={f.pick ? "picks" : undefined} onChange={(v) => value(f.key, v)} />}
        </Field>
      ))}
      <datalist id="picks">{models.map((m) => <option key={m} value={m} />)}</datalist>
      {channel && !needsPublic(def) && def.id !== "phone" && <p class="dim small">This works without a public address.</p>}
      {channel && needsPublic(def) && !data.settings.publicUrl && <p class="note amber">This service has to reach OpenBot from the internet. Set your public address under <a href="#/settings/network">Sharing</a> first.</p>}
      {channel && def.id !== "phone" && !!def.calls?.voice && <Toggle label="Answer voice notes with voice" value={c.voice} onChange={(voice) => set({ ...c, voice })} />}
      <Field label="Name"><Text value={c.name} placeholder={def.name} onChange={(name) => set({ ...c, name })} /></Field>
      <Toggle label="On" value={c.enabled} onChange={(enabled) => set({ ...c, enabled })} />
      {["chat", "stt", "tts", "translate"].includes(def.kind) && <details><summary class="dim">Start a program with OpenBot</summary><div style="padding-top:10px"><Field label="Command" hint="Kept running while OpenBot is open, such as a speech or model server. {{models}} is the models folder."><Text rows={2} value={c.start} onChange={(v) => set({ ...c, start: v })} placeholder="llama-server -m {{models}}/gemma.gguf --port 8080" /></Field></div></details>}
      {c.id && def.webhook && <Field label="Webhook address" hint={!data.settings.publicUrl ? "Set your public address under Sharing first." : def.calls?.setup ? "OpenBot tells the service this address by itself." : "Paste this into the other service."}><div class="row"><pre class="code grow">{`${base}/hooks/${c.id}`}</pre><CopyText text={`${base}/hooks/${c.id}`} /></div></Field>}
      {c.id && def.id === "phone" && <Field label="For Asterisk, in extensions.conf" hint="Dialling 700 then talks to the bot. Change the address if Asterisk runs on another computer."><Snippet text={`[openbot]\nexten => 700,1,Answer()\n same => n,AudioSocket(${c.values.callId},127.0.0.1:${data.settings.phonePort || 9092})\n same => n,Hangup()`} /></Field>}
      {result && <p ref={said} role="status" class={`note ${result.ok ? "" : "red"}`}>{result.text}</p>}
      {signing && <SignInDialog start={signing} onClose={() => sign(undefined)} onDone={(id) => { sign(undefined); value("key", `{{secret.${id}}}`); setResult(undefined); }} />}
      <p class="small dim">Has {def.name} changed how it works? <a href={`#/settings/apis/${def.id}`}>Edit this API</a></p>
    </Dialog>
  );
}
