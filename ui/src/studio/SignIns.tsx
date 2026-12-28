// Signing in to other services, so that bots may work there. Bots know each sign-in as secret.name.
import { ExternalLink, LogIn, LogOut, Pencil, Plus, Trash2 } from "lucide-preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { bot } from "../lib/doc";
import { del, get, post, put } from "../lib/net";
import type { ApiDef, ApiField, Connection } from "../lib/types";
import { ago, attempt, Button, by, confirm, CopyText, Dialog, Field, IconButton, menuUnder, Select, Text, toast, Toggle, useLoad } from "../lib/ui";
import type { Data, PageProps } from "./Settings";
import { can, loadLanguages } from "./state";

/** What a sign-in begins with. With an `id` that is there already, it is changed. */
export interface Begin { api: string; id?: string; name?: string; values?: Record<string, string>; note?: string }
interface State { state: "ok" | "none" | "again"; alone: boolean; until: number; at: number; who: string; scopes: string; problem: string; renews: boolean }
interface Info { back: string; list: Record<string, State> }

const OPTIONS: Record<string, string> = { form: "In the body of the request (usual)", header: "In a header of the request" };

/** Where people sign in at services that many use. */
const KNOWN: Record<string, { authorize: string; token: string; scopes?: string; send?: string }> = {
  Asana: { authorize: "https://app.asana.com/-/oauth_authorize", token: "https://app.asana.com/-/oauth_token" },
  "Atlassian (Jira, Confluence)": { authorize: "https://auth.atlassian.com/authorize?audience=api.atlassian.com&prompt=consent", token: "https://auth.atlassian.com/oauth/token", scopes: "offline_access read:jira-work write:jira-work" },
  Box: { authorize: "https://account.box.com/api/oauth2/authorize", token: "https://api.box.com/oauth2/token" },
  Dropbox: { authorize: "https://www.dropbox.com/oauth2/authorize?token_access_type=offline", token: "https://api.dropboxapi.com/oauth2/token" },
  GitHub: { authorize: "https://github.com/login/oauth/authorize", token: "https://github.com/login/oauth/access_token", scopes: "repo" },
  GitLab: { authorize: "https://gitlab.com/oauth/authorize", token: "https://gitlab.com/oauth/token", scopes: "api" },
  LinkedIn: { authorize: "https://www.linkedin.com/oauth/v2/authorization", token: "https://www.linkedin.com/oauth/v2/accessToken", scopes: "openid profile w_member_social" },
  Reddit: { authorize: "https://www.reddit.com/api/v1/authorize?duration=permanent", token: "https://www.reddit.com/api/v1/access_token", scopes: "identity read submit", send: "header" },
  Salesforce: { authorize: "https://login.salesforce.com/services/oauth2/authorize", token: "https://login.salesforce.com/services/oauth2/token", scopes: "api refresh_token" },
  Spotify: { authorize: "https://accounts.spotify.com/authorize", token: "https://accounts.spotify.com/api/token", send: "header" },
  Todoist: { authorize: "https://todoist.com/oauth/authorize", token: "https://todoist.com/oauth/access_token", scopes: "data:read_write" },
  "WordPress.com": { authorize: "https://public-api.wordpress.com/oauth2/authorize", token: "https://public-api.wordpress.com/oauth2/token" },
  X: { authorize: "https://x.com/i/oauth2/authorize", token: "https://api.x.com/2/oauth2/token", scopes: "tweet.read tweet.write users.read offline.access", send: "header" },
  "Zoho (India)": { authorize: "https://accounts.zoho.in/oauth/v2/auth?access_type=offline&prompt=consent", token: "https://accounts.zoho.in/oauth/v2/token" },
  Zoom: { authorize: "https://zoom.us/oauth/authorize", token: "https://zoom.us/oauth/token", send: "header" },
};

/** One thing to fill in, however it is best asked for. */
export function Filled({ f, value, options, list, onChange }: { f: ApiField; value: string; options: Record<string, string>; list?: string; onChange: (v: string) => void }) {
  if (f.options?.length) return <Select value={value || f.value} options={f.options.map((o): [string, string] => [o, options[o] ?? o])} onChange={onChange} />;
  if (!f.parts?.length) return <Text type={f.secret ? "password" : "text"} value={value} placeholder={f.value} list={list} onChange={(v) => onChange(v.trim())} />;
  const all = value.split(/\s+/).filter(Boolean);
  const named = f.parts.map((p) => p[0]);
  const others = all.filter((v) => !named.includes(v));
  return (
    <div class="stack tight">
      {f.parts.map(([v, label]) => <Toggle key={v} label={label} value={all.includes(v)} onChange={(on) => onChange((on ? [...all, v] : all.filter((x) => x !== v)).join(" "))} />)}
      <Text value={others.join(" ")} placeholder="Other permissions, as the service writes them" aria-label="Other permissions" onChange={(t) => onChange([...all.filter((v) => named.includes(v)), ...t.split(/\s+/).filter(Boolean)].join(" "))} />
    </div>
  );
}

/** The sign-ins there are, on the page with the passwords and keys. */
export function SignIns({ data, reload }: PageProps) {
  const defs = data.apis.map((a) => a.def as ApiDef).filter((d) => d.kind === "signin");
  const list = (data.settings.connections as Connection[]).filter((c) => defs.some((d) => d.id === c.api));
  const [info, again] = useLoad<Info>(() => get("/api/signins"), [JSON.stringify(list)]);
  const [open, setOpen] = useState<Begin>();
  useEffect(() => {
    const f = (m: any) => { if (m.t === "settings") again(); };
    bot.heard.add(f);
    return () => { bot.heard.delete(f); };
  }, []);
  const remove = async (c: Connection) => {
    if (await confirm(`Remove ${c.name}?`, "Bots that use it stop working there.", "Remove")) { await attempt(del(`/api/connections/${c.id}`), "Removed."); reload(); }
  };
  const leave = async (c: Connection) => {
    if (await confirm(`Sign out of ${c.name}?`, "Bots that use it stop working there until someone signs in again.", "Sign out")) { await attempt(del(`/api/signins/${c.id}`), "Signed out."); again(); }
  };
  return (
    <>
      <p class="dim">For Google, Microsoft 365 and other services that let people in with OAuth instead of a key. Bots use a sign-in like a key, and OpenBot renews its access before it runs out.</p>
      {list.length > 0 && <div class="panel list">{list.map((c) => {
        const s = info?.list[c.id];
        const edit = () => setOpen({ api: c.api, id: c.id, name: c.name, values: c.values });
        return (
          <div class="row wrap" key={c.id}>
            <b>{c.name}</b><code class="small">secret.{c.id}</code>
            <span class="grow dim small">{s?.state === "ok" && s.at > 0 && <>{s.alone ? "Renewed" : `Signed in${by(s.who)}`} {ago(s.at)}{!s.renews && s.until > 0 && ". It can't be renewed, so someone has to sign in again when it runs out"}</>}</span>
            {!c.enabled ? <span class="tag">Off</span> : s && <span class={`tag ${s.state === "ok" ? "green" : "amber"}`}>{s.state === "ok" ? "Ready" : s.state === "again" ? "Needs a new sign-in" : "Not signed in"}</span>}
            {c.enabled && s && s.state !== "ok" && <Button onClick={edit}><LogIn size={15} />Sign in</Button>}
            <IconButton kind="bare" label={`Edit ${c.name}`} onClick={edit}><Pencil size={15} /></IconButton>
            {s?.state === "ok" && !s.alone && <IconButton kind="bare" label={`Sign out of ${c.name}`} onClick={() => leave(c)}><LogOut size={15} /></IconButton>}
            <IconButton kind="bare" label={`Remove ${c.name}`} onClick={() => remove(c)}><Trash2 size={15} /></IconButton>
            {s?.problem && <p class="small err" style="flex-basis:100%">{s.problem}</p>}
          </div>
        );
      })}</div>}
      <div><Button onClick={(e) => menuUnder(e.currentTarget, defs.map((d) => ({ label: d.name, run: () => setOpen({ api: d.id }) })))}><Plus size={15} />Sign in to a service</Button></div>
      {open && <SignInDialog start={open} onClose={() => { setOpen(undefined); reload(); }} onDone={() => { setOpen(undefined); reload(); again(); }} />}
    </>
  );
}

export function SignInDialog(p: { start: Begin; onClose: () => void; onDone: (id: string) => void }) {
  const [data] = useLoad<Data>(() => get("/api/settings"));
  const [info] = useLoad<Info>(() => get("/api/signins"));
  const def = data?.apis.find((a) => a.def.id === p.start.api)?.def as ApiDef | undefined;
  return data && info && def ? <Form {...p} def={def} info={info} known={(data.settings.connections as Connection[]).some((c) => c.id === p.start.id)} /> : null;
}

function Form({ start, def, info, known, onClose, onDone }: { start: Begin; def: ApiDef; info: Info; known: boolean; onClose: () => void; onDone: (id: string) => void }) {
  const [id, setId] = useState(known ? start.id! : "");
  const [name, setName] = useState(start.name ?? "");
  const [values, set] = useState<Record<string, string>>(() => ({ ...Object.fromEntries(def.fields.map((f) => [f.key, f.value])), ...Object.fromEntries(Object.entries(start.values ?? {}).filter(([, v]) => v)) }));
  const [busy, setBusy] = useState("");
  const [url, setUrl] = useState("");
  const [landed, setLanded] = useState("");
  const before = useRef(info.list[start.id ?? ""]?.at ?? 0);
  const alone = !def.calls?.open;
  const done = (id: string) => { toast(`Signed in to ${name || def.name}.`); loadLanguages(); onDone(id); };
  const save = async () => {
    const made = await attempt(post("/api/connections", { id: id || start.id || "", api: def.id, name: name.trim() || def.name, enabled: true, bot: "", voice: false, values, start: "" }));
    if (made) { setId(made.id); if (!name) setName(def.name); }
    return made?.id as string | undefined;
  };
  // Each address is good for one try, so another one is fetched after it was opened.
  const begin = async (id: string) => {
    const r = await attempt(post(`/api/signins/${id}`, {}));
    if (r?.done) done(id);
    else if (r?.url) setUrl(r.url);
  };
  const go = async () => { setBusy("go"); const made = await save(); if (made) await begin(made); setBusy(""); };
  const keep = async () => { setBusy("keep"); const made = await save(); setBusy(""); if (made) { toast("Saved."); loadLanguages(); onClose(); } };
  const finish = async () => { setBusy("finish"); await attempt(put(`/api/signins/${id}`, { address: landed })); setBusy(""); };
  useEffect(() => {
    if (!url) return;
    const timer = setInterval(async () => {
      const now = (await get("/api/signins").catch(() => null))?.list[id] as State | undefined;
      if (now?.state === "ok" && now.at > before.current) { clearInterval(timer); done(id); }
    }, 1200);
    return () => clearInterval(timer);
  }, [url]);
  const missing = def.fields.some((f) => f.required && !values[f.key]?.trim());
  const called = id || start.id || (name || def.name).toLowerCase().replace(/[^\p{L}\p{N}]+/gu, "_").replace(/^_+|_+$/g, "");
  if (url) {
    return (
      <Dialog title={`Sign in to ${name}`} onClose={onClose} footer={<><Button onClick={() => setUrl("")}>Back</Button><span class="grow" /><Button onClick={onClose}>Cancel</Button></>}>
        <p>Open the service's own page, sign in there and agree. This window notices when you are done.</p>
        <div><a class="btn go" data-focus href={url} target="_blank" rel="noopener" onClick={() => setTimeout(() => begin(id), 1500)}><ExternalLink size={15} />Open the sign-in page</a></div>
        <details><summary class="dim">The page that comes afterwards doesn't open?</summary><div class="stack tight" style="padding-top:10px">
          <p class="dim small">That happens when OpenBot runs on another computer. Copy the whole address from the browser's address bar and paste it here. It begins with {info.back}.</p>
          <div class="row"><Text value={landed} onChange={setLanded} placeholder={`${info.back}?code=…`} aria-label="Address of the page" onEnter={finish} /><Button busy={busy === "finish"} disabled={!landed.includes("state=")} onClick={finish}>Use it</Button></div>
        </div></details>
      </Dialog>
    );
  }
  return (
    <Dialog title={start.name || def.name} onClose={onClose}
      footer={<>{known && <Button busy={busy === "keep"} disabled={missing || !!busy} onClick={keep}>Save</Button>}<span class="grow" /><Button onClick={onClose}>Cancel</Button><Button kind="go" busy={busy === "go"} disabled={missing || !!busy} onClick={go}>{alone ? "Save and connect" : "Save and sign in"}</Button></>}>
      <p class="dim">{def.about}{def.docs && <> <a href={def.docs} target="_blank" rel="noopener noreferrer">Documentation</a></>}</p>
      {start.note && <p class="note amber">{start.note}</p>}
      {def.id === "oauth2" && !values.authorize && <Field label="Fill in the addresses of"><Select value="" options={[["", "Choose a service, or type them below"], ...Object.keys(KNOWN).map((k): [string, string] => [k, k])]} onChange={(k) => { if (KNOWN[k]) { set({ ...values, scopes: "", send: "form", ...KNOWN[k] }); setName(name || k.replace(/ \(.*/, "")); } }} /></Field>}
      {!alone && <Field label="Redirect address" hint={info.back.startsWith("https") ? "Register it at the service. It has to be the same there, letter by letter." : "Register it at the service. It has to be the same there, letter by letter. A few services only take addresses with https: then set your public address under Sharing first."}><div class="row"><pre class="code grow">{info.back}</pre><CopyText text={info.back} /></div></Field>}
      {def.fields.map((f) => <Field key={f.key} label={f.label} hint={f.hint}><Filled f={f} value={values[f.key] ?? ""} options={OPTIONS} onChange={(v) => set({ ...values, [f.key]: v })} /></Field>)}
      <Field label="Name" hint={<>Bots use it as <code>{`{{secret.${called}}}`}</code></>}><Text value={name} placeholder={def.name} onChange={setName} /></Field>
      <p class="small dim">Has {def.name} changed how it works? <a href={`#/settings/apis/${def.id}`}>Edit this API</a></p>
    </Dialog>
  );
}

const KEPT = /^\{\{secret\.([\p{L}\p{M}\p{N}_]+)\}\}$/u;

/** A secret of a connection: typed in, or the name of a kept key or a sign-in. */
export function SecretField({ f, value, onChange, children }: { f: ApiField; value: string; onChange: (v: string) => void; children?: any }) {
  const named = KEPT.exec(value)?.[1];
  const names = can.value.secrets;
  return (
    <div class="row wrap">
      {named ? <pre class="code grow">secret.{named}</pre> : <div class="grow"><Text type="password" value={value} placeholder={f.value} aria-label={f.label} onChange={(v) => onChange(v.trim())} /></div>}
      {named ? <Button onClick={() => onChange("")}>Type it in instead</Button> : names.length > 0 && <Button onClick={(e) => menuUnder(e.currentTarget, names.map((n) => ({ label: n, run: () => onChange(`{{secret.${n}}}`) })))}>Use a kept one</Button>}
      {children}
    </div>
  );
}
