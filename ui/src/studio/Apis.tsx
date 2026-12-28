import { ArrowLeft, Copy, Download, Eye, Plus, RotateCcw, Trash2 } from "lucide-preact";
import { useEffect, useMemo, useState } from "preact/hooks";
import { del, post } from "../lib/net";
import type { ApiCall, ApiDef } from "../lib/types";
import { attempt, Button, confirm, Field, IconButton, menuUnder, Num, pickFile, Select, Text, toast, Toggle, uid } from "../lib/ui";
import { Expression, Rows } from "./fields";
import type { PageProps } from "./Settings";
import { go, saveJson } from "./state";

const KINDS: Record<string, string> = { channel: "Channels", chat: "AI models", stt: "Speech to text", tts: "Voices", translate: "Translation", email: "Email", mcp: "MCP servers", database: "Databases", mailbox: "Mailboxes", signin: "Sign-ins" };

/** What each request is for, and which values it can use besides the connection's own fields. */
const CALLS: Record<string, [string, string]> = {
  token: ["Gets a short-lived key first. What it reads as “token” is there as accessToken for the others", ""],
  test: ["Checks the connection. What it reads is there as “me” for reading messages", ""],
  setup: ["Tells the service where to send messages, whenever the connection is saved", "hookUrl"],
  open: ["Asks where to connect, before the live connection is made", ""],
  models: ["Lists the models", ""],
  chat: ["Writes a reply", "messages, model, temperature, maxTokens"],
  embed: ["Turns texts into meanings", "texts"],
  listen: ["Turns sound into text", "@audio, lang"],
  speak: ["Turns text into sound", "text, lang, voice, speed"],
  translate: ["Translates texts", "texts, from, to"],
  poll: ["Asks for new messages", "cursor"],
  join: ["Accepts an invitation to a room", "join"],
  ack: ["Confirms a tapped button", "reply"],
  typing: ["Shows that a reply is coming", "peer, reply, keep"],
  text: ["Sends a message", "peer, text, keep"],
  choices: ["Sends a message with buttons", "peer, text, choices (id, label, note), menu"],
  links: ["Sends a message with link buttons", "peer, text, links (label, url)"],
  cards: ["Sends choices with pictures", "peer, text, choices (id, label, note, image)"],
  place: ["Asks for a place", "peer, text"],
  image: ["Sends a picture", "peer, caption, @image, media, fileUrl, name"],
  audio: ["Sends a sound", "peer, caption, @file, media, fileUrl, name"],
  video: ["Sends a video", "peer, caption, @file, media, fileUrl, name"],
  file: ["Sends a document", "peer, caption, @file, media, fileUrl, name"],
  attach: ["Sends any picture, sound, video or document that has no request of its own", "peer, caption, @file, media, fileUrl, name, kind, mime"],
  voice: ["Sends a voice note", "peer, @audio, media"],
  upload: ["Uploads a file first. What it reads as “id” is there as media", "@file, mime, name, size"],
  media: ["Finds the address of a file someone sent", "voice"],
  download: ["Fetches a file someone sent", "media"],
  respond: ["Sends everything collected by the other requests, as the first answer", "messages, reply, first"],
  rpc: ["Carries every request to the MCP server. The protocol itself is built in", ""],
  send: ["Sends everything collected by the other requests, or one email", "messages, peer, first; for email: to, from, replyTo, subject, text, html"],
};
/** Some names mean something else for sign-ins. */
const FOR_SIGNIN: Record<string, [string, string]> = {
  open: ["The page where people agree. What stands in the body goes into the address", "back, state, challenge"],
  token: ["Gets the token once they have agreed. For programs, it is all there is", "code, back, verifier, assertion"],
  refresh: ["Renews the token before it runs out", "refresh"],
  revoke: ["Gives it back when someone signs out", "access, refresh"],
};
const aboutCall = (kind: string, name: string) => (kind === "signin" && FOR_SIGNIN[name]) || CALLS[name];
const FOR_KIND: Record<string, string[]> = {
  channel: ["token", "test", "setup", "open", "text", "choices", "cards", "links", "place", "image", "audio", "video", "file", "attach", "voice", "upload", "typing", "ack", "poll", "join", "media", "download", "respond", "send"],
  chat: ["models", "chat", "embed"], stt: ["test", "listen"], tts: ["test", "speak"], translate: ["token", "translate"], email: ["send"], mcp: ["rpc"], signin: ["open", "token", "refresh", "revoke"],
};
const READS: Record<string, string> = {
  items: "The list of messages", id: "Unique id, so nothing is answered twice", peer: "Who wrote, and where replies go", name: "Their name", lang: "Their language",
  text: "What they wrote", choice: "The id of a tapped button", voice: "The id or address of a voice note", file: "The id or address of another file", fileName: "The file's name", lat: "Latitude of a place", lon: "Longitude of a place",
  start: "True when they opened the chat", reply: "Needed to confirm or react to this message", keep: "Values to remember for replies, such as a server address", cursor: "Where to continue next time", joins: "Rooms the bot was invited to",
};
const SAMPLES: Record<string, unknown> = {
  telegram: { ok: true, result: [{ update_id: 101, message: { message_id: 5, from: { id: 7, first_name: "Asha", language_code: "kn" }, chat: { id: 7, type: "private" }, text: "ಯಾವಾಗ ತೆರೆಯುತ್ತದೆ?" } }] },
  whatsapp: { object: "whatsapp_business_account", entry: [{ changes: [{ field: "messages", value: { contacts: [{ profile: { name: "Asha" }, wa_id: "919800000000" }], messages: [{ from: "919800000000", id: "wamid.1", type: "text", text: { body: "Ticket price?" } }] } }] }] },
  webhook: { id: "1", user: "asha", name: "Asha", text: "Hello" },
};

/** New APIs of these kinds begin as a copy of a built-in one. */
const MODELLED: Record<string, string> = { channel: "webhook", mcp: "mcp-http", database: "postgres", mailbox: "imap", signin: "oauth2" };

export function ApiList({ data, reload }: PageProps) {
  const make = async (kind: string) => {
    const def: ApiDef = {
      id: `my-${kind}-${uid().slice(0, 4)}`, kind, name: "My API", about: "", docs: "",
      fields: [{ key: "url", label: "Address", value: "", hint: "", secret: false, required: true, pick: "" }],
      ...(MODELLED[kind] ? structuredClone(data.apis.find((a) => a.def.id === MODELLED[kind])!.def) : { calls: { [{ chat: "chat", stt: "listen", tts: "speak", translate: "translate", email: "send" }[kind]!]: { method: "POST", url: "{{url}}", timeout: 60 } } }),
    };
    def.id = `my-${kind}-${uid().slice(0, 4)}`;
    def.name = "My API";
    if (await attempt(post("/api/apis", def))) { reload(); go(`/settings/apis/${def.id}`); }
  };
  const bring = async () => {
    const [file] = await pickFile(".json,application/json");
    const def = file && (await file.text().then(JSON.parse).catch(() => null));
    if (file && !def) return toast("That isn't an API file.", true);
    if (def && (await attempt(post("/api/apis", def), "Imported."))) { reload(); go(`/settings/apis/${def.id}`); }
  };
  return (
    <>
      <div class="row wrap"><h1 class="grow">APIs</h1><Button onClick={bring}>Import a file</Button><Button kind="go" onClick={(e) => menuUnder(e.currentTarget, Object.entries(KINDS).map(([k, label]) => ({ label: `For ${label.toLowerCase()}`, run: () => make(k) })))}><Plus size={15} />New API</Button></div>
      <p class="dim">Every outside service OpenBot talks to is described here: addresses, versions, what is sent and how replies are read. When a service changes, edit it; you can always go back to the built-in version.</p>
      {Object.entries(KINDS).map(([kind, label]) => (
        <section class="stack tight" key={kind}>
          <h2>{label}</h2>
          <div class="panel list">
            {data.apis.filter((a) => a.def.kind === kind).map(({ def, builtin, edited }) => (
              <a class="row plainlink" key={def.id} href={`#/settings/apis/${def.id}`}><b>{def.name}</b><span class="grow dim clip small">{def.about}</span><span class={`tag ${edited ? "amber" : ""}`}>{!builtin ? "Yours" : edited ? "Edited" : "Built in"}</span></a>
            ))}
          </div>
        </section>
      ))}
    </>
  );
}

export function ApiEditor({ id, data, reload }: PageProps & { id: string }) {
  const entry = data.apis.find((a) => a.def.id === id);
  const [def, set] = useState<ApiDef>(() => structuredClone(entry?.def));
  const [raw, setRaw] = useState(false);
  const [broken, setBroken] = useState<Record<string, boolean>>({});
  const [busy, setBusy] = useState(false);
  if (!entry || !def) return <p>There is no API called “{id}”. <a href="#/settings/apis">All APIs</a></p>;
  const dirty = JSON.stringify(def) !== JSON.stringify(entry.def);
  const put = (part: Partial<ApiDef>) => set({ ...def, ...part });
  const save = async () => {
    setBusy(true);
    if (await attempt(post("/api/apis", def), "Saved. It is used from now on.")) reload();
    setBusy(false);
  };
  const reset = async () => {
    const text = entry.builtin ? "Your changes to this API are thrown away." : "It is deleted.";
    if (!(await confirm(entry.builtin ? "Go back to the built-in version?" : `Delete ${def.name}?`, text, entry.builtin ? "Reset" : "Delete"))) return;
    if (await attempt(del(`/api/apis/${id}`), entry.builtin ? "Reset." : "Deleted.")) { go("/settings/apis"); reload(); }
  };
  const keep = () => saveJson(`${def.id}.json`, def);
  const copy = async () => {
    const made = { ...structuredClone(def), id: `${def.id}-${uid().slice(0, 4)}`, name: `${def.name} copy` };
    if (await attempt(post("/api/apis", made))) { reload(); go(`/settings/apis/${made.id}`); }
  };
  const wrong = Object.values(broken).some(Boolean);
  return (
    <>
      <a href="#/settings/apis" class="row"><ArrowLeft size={14} />All APIs</a>
      <div class="row wrap sticky">
        <h1 class="grow">{def.name}</h1>
        <span class={`tag ${entry.edited ? "amber" : ""}`}>{!entry.builtin ? "Yours" : entry.edited ? "Edited" : "Built in"}</span>
        <IconButton label="Make a copy" onClick={copy}><Copy size={15} /></IconButton>
        <IconButton label="Save as a file" onClick={keep}><Download size={15} /></IconButton>
        {(entry.edited || !entry.builtin) && <Button onClick={reset}>{entry.builtin ? <RotateCcw size={15} /> : <Trash2 size={15} />}{entry.builtin ? "Reset to built-in" : "Delete"}</Button>}
        <Button kind="go" busy={busy} disabled={!dirty || wrong} onClick={save}>Save</Button>
      </div>
      <div class="tabs" role="tablist"><button type="button" role="tab" aria-selected={!raw} class={raw ? "" : "on"} onClick={() => setRaw(false)}>Form</button><button type="button" role="tab" aria-selected={raw} class={raw ? "on" : ""} onClick={() => setRaw(true)}>JSON</button></div>
      {raw ? <Json rows={34} value={def} onChange={(v) => set(v as ApiDef)} onBroken={(b) => setBroken({ raw: b })} /> : <>
        <Field label="Name"><Text value={def.name} onChange={(name) => put({ name })} /></Field>
        <Field label="Help text"><Text rows={2} value={def.about} onChange={(about) => put({ about })} /></Field>
        <Field label="Documentation" aside={def.docs && <a href={def.docs} target="_blank" rel="noopener noreferrer">Open</a>}><Text value={def.docs} onChange={(docs) => put({ docs })} /></Field>

        <section class="part stack">
          <h2>What to fill in</h2>
          <p class="dim">Asked for when someone adds a connection. Each one can be used below as <code>{"{{name}}"}</code>.</p>
          <Rows<any> items={def.fields} blank={() => ({ key: "", label: "", value: "", hint: "", secret: false, required: false, pick: "" })} add="Add a field" onChange={(fields) => put({ fields })}>
            {(f, change) => <>
              <div class="three"><Text value={f.key} onChange={(key) => change({ key: key.trim() })} placeholder="name" aria-label="Name used in the requests" /><Text value={f.label} onChange={(label) => change({ label })} placeholder="Label" aria-label="Label" /><Text value={f.value} onChange={(value) => change({ value })} placeholder="Usual value" aria-label="Usual value" /></div>
              <Text value={f.hint} onChange={(hint) => change({ hint })} placeholder="Help under the box" aria-label="Help under the box" />
              <div class="row wrap" style="gap:20px"><Toggle label="Secret" value={!!f.secret} onChange={(secret) => change({ secret })} /><Toggle label="Required" value={!!f.required} onChange={(required) => change({ required })} /></div>
              <Text value={(f.options ?? []).join(", ")} onChange={(o) => change({ options: o.split(",").map((x) => x.trim()).filter(Boolean) })} placeholder="Only these values, with commas between them (optional)" aria-label="Only these values" />
              {def.kind === "signin" && <Parts value={f.parts ?? []} onChange={(parts) => change({ parts })} />}
            </>}
          </Rows>
        </section>

        {def.run && <section class="part stack">
          <h2>Program</h2>
          <p class="dim">The command and its arguments, one per line. <code>{"{{input}}"}</code> and <code>{"{{output}}"}</code> are sound files.</p>
          <Text rows={Math.max(4, def.run.length + 1)} value={def.run.join("\n")} onChange={(t) => put({ run: t.split("\n") })} />
        </section>}

        {def.kind === "database" && <Field label="Database" hint="OpenBot speaks to each kind in its own way."><Select value={def.speaks ?? "postgres"} options={[["postgres", "PostgreSQL"], ["mysql", "MySQL or MariaDB"], ["sqlite", "SQLite"]]} onChange={(speaks) => put({ speaks })} /></Field>}
        {def.kind === "mailbox" && <p class="dim">OpenBot reads mailboxes with IMAP itself, so there are no requests to edit here.</p>}
        {!def.run?.length && !!FOR_KIND[def.kind] && <Calls def={def} data={data} put={put} setBroken={(k, b) => setBroken((o) => ({ ...o, [k]: b }))} />}
        {def.kind === "channel" && def.id !== "phone" && <>
          <section class="part stack">
            <h2>How messages are written</h2>
            <div class="two">
              <Field label="Bold and links"><Select value={def.markup ?? ""} options={[["", "Plain text"], ["markdown", "Markdown"], ["html", "HTML"], ["whatsapp", "WhatsApp: *bold*"], ["slack", "Slack: *bold* and <links>"]]} onChange={(markup) => put({ markup })} /></Field>
              <Field label="Longest message (letters)" hint="Longer ones are divided. 0 means no limit."><Num value={def.limit ?? 0} min={0} max={1_000_000} onChange={(limit) => put({ limit })} /></Field>
            </div>
          </section>
          <Reading def={def} data={data} put={put} setBroken={(k, b) => setBroken((o) => ({ ...o, [k]: b }))} />
        </>}
      </>}
    </>
  );
}

/** Values to tick, one per line, each with what it means. */
function Parts({ value, onChange }: { value: [string, string][]; onChange: (v: [string, string][]) => void }) {
  const [text, setText] = useState(() => value.map((p) => p.join(" = ")).join("\n"));
  const read = (t: string) => t.split("\n").map((l) => l.trim()).filter(Boolean).map((l): [string, string] => { const at = l.indexOf(" = "); return at < 0 ? [l, l] : [l.slice(0, at).trim(), l.slice(at + 3).trim()]; });
  return <Text rows={Math.max(2, text.split("\n").length)} value={text} onChange={(t) => { setText(t); onChange(read(t)); }} placeholder="Values to tick, one per line: value = what it means (optional)" aria-label="Values to tick" />;
}

function Calls({ def, data, put, setBroken }: { def: ApiDef; data: PageProps["data"]; put: (p: Partial<ApiDef>) => void; setBroken: (key: string, b: boolean) => void }) {
  const calls = def.calls ?? {};
  const names = Object.keys(calls);
  const [open, setOpen] = useState(names.includes("text") ? "text" : names.includes("chat") ? "chat" : names[0] ?? "");
  const [shown, setShown] = useState("");
  const call: ApiCall | undefined = calls[open];
  const change = (part: Partial<ApiCall>) => put({ calls: { ...calls, [open]: { ...call!, ...part } } });
  const preview = async () => {
    const connection = data.settings.connections.find((c: any) => c.api === def.id) ?? { api: def.id, values: Object.fromEntries(def.fields.map((f) => [f.key, f.value || `<${f.key}>`])) };
    const r = await attempt(post("/api/apis/preview", { def, connection, call: open }));
    if (r) setShown(r.request);
  };
  useEffect(() => { setShown(""); }, [open]);
  const more = (FOR_KIND[def.kind] ?? []).filter((n) => !calls[n]);
  return (
    <section class="part stack">
      <h2>Requests</h2>
      <div class="tabs wrap" role="tablist">
        {names.map((n) => <button type="button" role="tab" key={n} aria-selected={open === n} class={open === n ? "on" : ""} onClick={() => setOpen(n)}>{n}</button>)}
        {more.length > 0 && <button type="button" aria-label="Add a request" title="Add a request" onClick={(e) => menuUnder(e.currentTarget, more.map((n) => ({ label: `${n}: ${aboutCall(def.kind, n)?.[0] ?? ""}`, run: () => { put({ calls: { ...calls, [n]: { method: "POST", url: "{{url}}", timeout: 30 } } }); setOpen(n); } })))}><Plus size={14} /></button>}
      </div>
      {call && <div class="stack" key={open}>
        <p class="dim">{aboutCall(def.kind, open)?.[0]}. {aboutCall(def.kind, open)?.[1] && <>Can use: <code>{aboutCall(def.kind, open)[1]}</code></>}</p>
        <div class="row"><div style="width:110px;flex:none"><Select aria-label="Method" value={call.method || "POST"} options={["GET", "POST", "PUT", "PATCH", "DELETE"].map((m): [string, string] => [m, m])} onChange={(method) => change({ method })} /></div><Text value={call.url} onChange={(url) => change({ url })} aria-label="Address" /></div>
        <Pairs label="Headers" value={call.headers} onChange={(headers) => change({ headers })} />
        {call.form ? <Pairs label="Form fields" hint="@audio, @image and @file attach the file itself." value={call.form} onChange={(form) => change({ form })} />
          : ((call.method || "POST") !== "GET" || (def.kind === "signin" && open === "open")) && <Field label="Body" hint={<>JSON. <code>"=name"</code> keeps a value's type, <code>{"\"{{name}}\""}</code> makes text, <code>$each</code> repeats for a list. Fields that come out empty are left out.</>}><Json rows={12} value={call.body ?? {}} onChange={(body) => change({ body })} onBroken={(b) => setBroken(`body-${open}`, b)} /></Field>}
        <Pairs label="Read from the answer" hint="Expressions on response, or on chunk when the answer is streamed." value={call.read} onChange={(read) => change({ read })} expr />
        <details><summary class="dim">More</summary><div class="two" style="padding-top:12px">
          <Field label="Give up after (seconds)"><Num value={call.timeout ?? 30} min={1} max={600} onChange={(timeout) => change({ timeout })} /></Field>
          <Field label="Only when" hint="An expression. Empty means always."><Expression value={call.when ?? ""} onChange={(when) => change({ when })} /></Field>
          {def.kind === "chat" && <Field label="Answer arrives as"><Select value={call.stream ?? ""} options={[["", "One piece"], ["lines", "JSON lines"], ["sse", "Event stream"]]} onChange={(stream) => change({ stream })} /></Field>}
          {["choices", "cards", "links"].includes(open) && <Field label="Most buttons at once" hint="0 means no limit. Extra ones become text."><Num value={call.max ?? 0} min={0} max={100} onChange={(max) => change({ max })} /></Field>}
          <Field label="The body is written as"><Select value={call.encode ?? ""} options={[["", "JSON"], ["form", "A web form"], ["file", "The file itself"]]} onChange={(encode) => change({ encode })} /></Field>
          {(def.kind === "signin" || call.assert) && <Field label="A signed token of our own (JWT)" hint="key: the private key as PEM text. id: its name, if it has one. claims: what the token says. The request finds the result in assertion."><Json rows={7} value={call.assert ?? null} onChange={(assert) => change({ assert: assert ?? undefined })} onBroken={(b) => setBroken(`assert-${open}`, b)} /></Field>}
          {def.kind === "channel" && <>
            <Field label="Collected for one request" hint="Instead of being sent, this is added to a list that “respond” or “send” takes in one go."><Json rows={5} value={call.collect ?? null} onChange={(collect) => change({ collect })} onBroken={(b) => setBroken(`collect-${open}`, b)} /></Field>
            <Field label="Signature on what we send" hint="header, secret, over (a template that may use random and raw) and random (the header that carries it)."><Json rows={5} value={call.sign ?? null} onChange={(sign) => change({ sign: sign as any })} onBroken={(b) => setBroken(`sign-${open}`, b)} /></Field>
          </>}
        </div></details>
        <div class="row wrap"><Button onClick={preview}><Eye size={15} />Show what would be sent</Button>
          <Button kind="bare" onClick={async () => { if (await confirm(`Remove “${open}”?`, "OpenBot then skips this for the service.", "Remove")) { const { [open]: _, ...rest } = calls; put({ calls: rest }); setOpen(Object.keys(rest)[0] ?? ""); } }}>Remove this request</Button></div>
        {shown && <pre class="code">{shown}</pre>}
      </div>}
    </section>
  );
}

function Reading({ def, data, put, setBroken }: { def: ApiDef; data: PageProps["data"]; put: (p: Partial<ApiDef>) => void; setBroken: (key: string, b: boolean) => void }) {
  const [sample, setSample] = useState(() => JSON.stringify(SAMPLES[def.id] ?? SAMPLES.webhook, null, 2));
  const [read, setRead] = useState<any[]>();
  const hook = def.webhook;
  const go = async () => {
    let body;
    try { body = JSON.parse(sample); } catch { return toast("The sample isn't valid JSON.", true); }
    const connection = data.settings.connections.find((c: any) => c.api === def.id) ?? { api: def.id, values: {} };
    const r = await attempt(post("/api/apis/preview", { def, connection, sample: body }));
    if (r) setRead(r.messages);
  };
  return (
    <>
      <section class="part stack">
        <h2>Reading what comes in</h2>
        <p class="dim">Expressions on <code>body</code>, and on <code>item</code> for each message found by <code>items</code>. Start with <code>js:</code> to use JavaScript where an expression isn't enough.</p>
        <Pairs value={def.read} onChange={(r) => put({ read: r })} expr known={READS} />
        <Field label="Try it with a real message" hint="Paste what the service sends. Nothing is sent anywhere."><Text rows={9} value={sample} onChange={setSample} /></Field>
        <div><Button onClick={go}><Eye size={15} />Read it</Button></div>
        {read && (read.length ? <pre class="code">{JSON.stringify(read, null, 2)}</pre> : <p class="note amber">No message was found in this sample. Check “items”.</p>)}
      </section>
      <section class="part stack">
        <h2>Webhook</h2>
        <Toggle label="The service calls OpenBot" hint="Off for services that are asked for new messages instead." value={!!hook} onChange={(on) => put({ webhook: on ? { challenge: "" } : undefined })} />
        {hook && <>
          <Field label="Answer to the address check" hint="An expression on query. Empty refuses the check."><Expression value={hook.challenge ?? ""} onChange={(challenge) => put({ webhook: { ...hook, challenge } })} /></Field>
          <Proof label="Signature" hint="The header with a keyed hash of the message." value={hook.signature} signed onChange={(signature) => put({ webhook: { ...hook, signature } })} />
          <Proof label="Shared secret" hint="The header that must hold the secret itself." value={hook.token} onChange={(token) => put({ webhook: { ...hook, token } })} />
          <Toggle label="Signed token (JWT)" hint="Every message carries a token that the service signs with a published key." value={!!hook.jwt} onChange={(on) => put({ webhook: { ...hook, jwt: on ? { issuer: "", audience: "", keys: "" } : undefined } })} />
          {hook.jwt && <div class="three"><Text value={hook.jwt.issuer} onChange={(issuer) => put({ webhook: { ...hook, jwt: { ...hook.jwt, issuer } } })} placeholder="Issuer" /><Text value={hook.jwt.audience} onChange={(audience) => put({ webhook: { ...hook, jwt: { ...hook.jwt, audience } } })} placeholder="Audience, such as {{appId}}" /><Text value={hook.jwt.keys} onChange={(keys) => put({ webhook: { ...hook, jwt: { ...hook.jwt, keys } } })} placeholder="Address of the published keys" /></div>}
          <details><summary class="dim">What it answers</summary><div class="stack" style="padding-top:12px">
            <Field label="At once, instead of reading the message" hint="An expression on body, such as a check the service makes. Null carries on."><Expression value={hook.first ?? ""} onChange={(first) => put({ webhook: { ...hook, first } })} /></Field>
            <Field label="After taking a message in" hint="Empty says “ok”."><Text value={hook.done ?? ""} onChange={(done) => put({ webhook: { ...hook, done } })} /></Field>
            <Field label="With the bot's replies in it" hint={<>For services that want the reply in the answer to this very request. A template with <code>texts</code> and <code>choices</code>; null when replies are sent on their own.</>}><Json rows={6} value={hook.answer ?? null} onChange={(answer) => put({ webhook: { ...hook, answer } })} onBroken={(b) => setBroken("answer", b)} /></Field>
          </div></details>
        </>}
      </section>
      <section class="part stack">
        <h2>Live connection</h2>
        <Toggle label="OpenBot stays connected over a WebSocket" hint="Messages then arrive without a public address." value={!!def.socket} onChange={(on) => put({ socket: on ? { url: "wss://", send: [] } : undefined })} />
        {def.socket && <>
          <Field label="Address"><Text value={def.socket.url} onChange={(url) => put({ socket: { ...def.socket, url } })} /></Field>
          <Field label="How it goes on" hint={<>JSON. <code>send</code>: what to send back and <code>when</code>. <code>keep</code>: values to remember. <code>every</code> and <code>beat</code>: signs of life. <code>again</code>: connect again. <code>fail</code>: a text means something is wrong. Expressions can use <code>event</code> and what was kept.</>}>
            <Json rows={12} value={(({ url: _, ...rest }) => rest)(def.socket)} onChange={(rest) => put({ socket: { url: def.socket.url, ...(rest as object) } })} onBroken={(b) => setBroken("socket", b)} />
          </Field>
        </>}
      </section>
    </>
  );
}

function Proof({ label, hint, value, signed, onChange }: { label: string; hint: string; value?: any; signed?: boolean; onChange: (v: any) => void }) {
  return (
    <div class="stack tight">
      <Toggle label={label} hint={hint} value={!!value} onChange={(on) => onChange(on ? { header: "", secret: "", prefix: "" } : undefined)} />
      {value && <div class="three">
        <Text value={value.header} onChange={(header) => onChange({ ...value, header })} placeholder="Header" /><Text value={value.secret} onChange={(secret) => onChange({ ...value, secret })} placeholder="{{appSecret}}" />
        {signed ? <Text value={value.prefix ?? ""} onChange={(prefix) => onChange({ ...value, prefix })} placeholder="Text before it, such as sha256=" /> : <Text value={value.read ?? ""} onChange={(read) => onChange({ ...value, read })} placeholder="Or an expression, such as body.token" />}
        {signed && <>
          <Select aria-label="Kind of hash" value={value.hash ?? ""} options={[["", "SHA-256"], ["sha1", "SHA-1"]]} onChange={(hash) => onChange({ ...value, hash })} /><Select aria-label="Written as" value={value.encoding ?? ""} options={[["", "Hexadecimal"], ["base64", "Base64"]]} onChange={(encoding) => onChange({ ...value, encoding })} />
          <Text value={value.over ?? ""} onChange={(over) => onChange({ ...value, over })} placeholder="What is signed, when not just the message" />
        </>}
      </div>}
    </div>
  );
}

/** Names and values, as rows. */
function Pairs({ label, hint, value, onChange, expr, known }: { label?: string; hint?: string; value?: Record<string, string>; onChange: (v: Record<string, string> | undefined) => void; expr?: boolean; known?: Record<string, string> }) {
  const [rows, setRows] = useState(() => Object.entries(value ?? {}));
  const write = (next: [string, string][]) => {
    setRows(next);
    const map = Object.fromEntries(next.filter(([k]) => k));
    onChange(Object.keys(map).length ? map : undefined);
  };
  const free = Object.keys(known ?? {}).filter((k) => !rows.some((r) => r[0] === k));
  const Box = expr ? Expression : Text;
  return (
    <div class="field">
      {label && <span class="label">{label}</span>}
      {rows.map(([k, v], i) => (
        <div class="pairrow" key={i}>
          {known?.[k] ? <span class="key" title={known[k]}><b>{k}</b><span class="dim small">{known[k]}</span></span> : <Text value={k} onChange={(n) => write(rows.map((r, j): [string, string] => (j === i ? [n.trim(), r[1]] : r)))} placeholder="Name" />}
          <Box value={v} onChange={(n: string) => write(rows.map((r, j): [string, string] => (j === i ? [r[0], n] : r)))} />
          <IconButton kind="bare" label="Remove" onClick={() => write(rows.filter((_, j) => j !== i))}><Trash2 size={14} /></IconButton>
        </div>
      ))}
      {hint && <span class="hint">{hint}</span>}
      <div><Button onClick={(e) => (known && free.length ? menuUnder(e.currentTarget, free.map((k) => ({ label: `${k}: ${known[k]}`, run: () => write([...rows, [k, ""]]) }))) : write([...rows, ["", ""]]))}><Plus size={14} />Add</Button></div>
    </div>
  );
}

/** A JSON value edited as text. Changes count only while the text is valid. */
function Json({ value, onChange, onBroken, rows }: { value: unknown; onChange: (v: unknown) => void; onBroken: (b: boolean) => void; rows: number }) {
  const pretty = useMemo(() => JSON.stringify(value, null, 2), []);
  const [error, setError] = useState("");
  return (
    <div class="stack tight" style="gap:4px">
      <Text rows={rows} value={pretty} wrong={!!error} onChange={(t) => {
        try {
          onChange(JSON.parse(t));
          setError("");
          onBroken(false);
        } catch (e) {
          setError((e as Error).message);
          onBroken(true);
        }
      }} />
      {error && <span class="small err">{error}</span>}
    </div>
  );
}
