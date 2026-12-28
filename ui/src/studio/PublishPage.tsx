import { CloudUpload, Download, ExternalLink, Globe, History, Link2, Plug, RefreshCw, Server, Trash2, Wrench } from "lucide-preact";
import type { ComponentChildren } from "preact";
import { useEffect, useMemo, useState } from "preact/hooks";
import { bot } from "../lib/doc";
import { del, get, post } from "../lib/net";
import { qr } from "../lib/qr";
import type { Bot } from "../lib/types";
import { ago, attempt, by, count, Button, confirm, CopyText, Dialog, Field, IconButton, Select, Snippet, Text, toast, Toggle, useLoad } from "../lib/ui";
import { agentIds } from "./Agents";
import { Lines } from "./fields";
import { flowIds, flowName } from "./nodes";
import { editing, isOwner, issues, MAIN, save, selected } from "./state";

export function PublishPage({ doc }: { doc: Bot }) {
  const [state, reload] = useLoad<any>(() => get(`/api/bots/${doc.id}/versions`), [doc.id]);
  const [places] = useLoad<any>(() => get("/api/places"));
  const [stats] = useLoad<any>(() => get(`/api/bots/${doc.id}/stats?days=30`), [doc.id]);
  const [asking, ask] = useState(false);
  useEffect(() => {
    const f = (m: any) => { if (m.t === "bots" || (m.t === "ops" && m.bot === doc.id)) reload(); };
    bot.heard.add(f);
    return () => { bot.heard.delete(f); };
  }, [doc.id]);
  if (!state || !places) return null;
  const live = state.live > 0;
  const talks = Object.values((stats?.totals?.start ?? {}) as Record<string, number>).reduce((a, b) => a + b, 0);
  const current = state.versions.find((v: any) => v.version === state.live);
  const best = places.public ?? places.lan?.[0] ?? places.local;
  const phones = Boolean(places.public || places.lan?.length);
  const addresses: [string, string][] = [
    ...(places.public ? [["Online", places.public] as [string, string]] : []),
    ...(places.lan ?? []).slice(0, 2).map((a: string): [string, string] => ["On your network", a]),
    ["On this computer", places.local],
  ];

  return (
    <main class="page">
      <div class="row wrap">
        <div class="grow">
          <h1>{live ? `Version ${state.live} is live` : "Not live yet"}</h1>
          <p class="dim">{!live ? "Visitors can't reach it until you publish. You can test it before that." : state.changed ? "The editor has changes that visitors don't see yet." : `Published ${ago(current?.at ?? 0)}${by(current?.who)}. Nothing has changed since.`}</p>
        </div>
        {live && <Button onClick={async () => { if (await confirm("Take this bot offline?", "Its page, kiosk, chat buttons and channels stop answering until you publish again.", "Take offline")) await attempt(del(`/api/bots/${doc.id}/publish`), "Offline."); }}>Take offline</Button>}
        <Button kind="go" disabled={live && !state.changed} onClick={() => ask(true)}><CloudUpload size={15} />{live ? "Publish changes" : "Publish"}</Button>
      </div>
      {asking && <PublishDialog doc={doc} onClose={() => ask(false)} />}

      {live && talks > 0 && <p class="dim">{count(talks, "conversation")} in the last 30 days. <a href={`#/bot/${doc.id}/results`}>Results</a>, <a href="#/inbox">inbox</a></p>}

      <Part icon={<Link2 size={17} />} title="Links and kiosk">
        {!live && <p class="dim">These work as soon as the bot is published.</p>}
        <div class="links">
          {addresses.map(([name, base]) => (
            <div class="link" key={base}>
              <span class="dim small">{name}</span>
              {[["Page", "b"], ["Kiosk", "k"]].map(([label, p]) => (
                <div class="row" key={p}><span class="what">{label}</span><a class="grow clip" href={`${base}/${p}/${doc.id}`} target="_blank">{base}/{p}/{doc.id}</a><CopyText text={`${base}/${p}/${doc.id}`} /></div>
              ))}
            </div>
          ))}
        </div>
        <div class="row wrap" style="align-items:flex-start;gap:20px">
          {phones && <Code text={`${best}/b/${doc.id}`} />}
          <div class="stack tight grow" style="min-width:240px">
            {phones ? <p>Scan this to open the bot on a phone.</p> : <p class="dim">Phones and tablets can open it once network sharing is on. {isOwner.value && <a href="#/settings/network">Turn it on</a>}</p>}
            {places.lan && !places.public && <p class="dim">Browsers warn once about the certificate, because this computer made it itself. The connection is still encrypted, and the microphone needs it.</p>}
            <p class="dim">On a kiosk computer:</p>
            <Snippet text={`openbot-studio --kiosk ${doc.id}\n\n# Or in a browser:\nchromium --kiosk --autoplay-policy=no-user-gesture-required --use-fake-ui-for-media-stream ${places.local}/k/${doc.id}`} />
          </div>
        </div>
      </Part>

      <Part icon={<Globe size={17} />} title="On another website, as a chat button">
        <p class="dim">Paste this before <code>&lt;/body&gt;</code> on any page. It shows a button that opens the chat. Its colour, words and invitation are set under <a href={`#/bot/${doc.id}/look`}>Look</a> and change on the website when you publish.</p>
        {!places.public && <p class="note amber">Visitors on the internet can't reach {best}. Deploy to a server, export a website below{isOwner.value && <>, or <a href="#/settings/network">set your public address</a></>}, then use that address here.</p>}
        <Snippet text={`<script src="${best}/embed.js" data-bot="${doc.id}" defer></script>`} />
        <details><summary class="dim">Open it from your own buttons, and tell it about the page</summary><div style="padding-top:10px"><Snippet text={`<!-- Values the flow can use. Visitors can change them, so never rely on them for access. -->\n<script src="${best}/embed.js" data-bot="${doc.id}" data-vars='{"page": "tickets"}' defer></script>\n\n<button onclick="OpenBot.open()">Chat with us</button>\n<button onclick="OpenBot.say('How much is a ticket?')">Ask about prices</button>`} /></div></details>
        <details><summary class="dim">Put the chat inside the page instead</summary><div style="padding-top:10px"><Snippet text={`<iframe src="${best}/w/${doc.id}" allow="microphone; autoplay; geolocation" style="width:400px;height:640px;border:0" title="${doc.name.replace(/"/g, "&quot;")}"></iframe>`} /></div></details>
        <Field label="Websites that may show it" hint="One per line, such as https://www.example.org. Empty allows every website. Takes effect when you publish.">
          <Lines rows={2} value={doc.access?.sites ?? []} onChange={(v) => bot.change({ path: ["access", "sites"], value: v })} />
        </Field>
      </Part>

      <StaticSite doc={doc} live={live} />
      <OwnServer doc={doc} live={live} />

      <Offers doc={doc} base={best} />

      <Part icon={<Plug size={17} />} title="From your own programs">
        <Runs doc={doc} base={best} />
        <h3>Talk to it</h3>
        <p class="dim">OpenAvatar Studio, a game or a script can talk to the bot over HTTP or a WebSocket.</p>
        <Snippet text={`BOT=${best}/api/v1\nS=$(curl -sk -X POST $BOT/bots/${doc.id}/sessions -H 'content-type: application/json' -d '{"lang":"${editing.value}"}' | jq -r .session)\ncurl -sk $BOT/sessions/$S/messages -H 'content-type: application/json' -d '{"text":"Hello"}'\ncurl -sk $BOT/sessions/$S/audio --data-binary @question.wav\ncurl -sk $BOT/sessions/$S/speech -H 'content-type: application/json' -d '{"text":"Welcome"}' -o welcome.wav`} />
        <p class="small dim">Add <code>-H "accept: text/event-stream"</code> to a message to get the reply as it is written. Every call is described in <a href="/api/openapi.json" target="_blank">openapi.json</a>.{isOwner.value && <> Programs that manage bots need an <a href="#/settings/keys">API key</a>, and other systems can be told what happens through <a href="#/settings/hooks">webhooks</a>.</>}</p>
      </Part>

      <Part icon={<History size={17} />} title="Versions" aside={<SaveButton path={`/api/bots/${doc.id}/export`}>Save as a file</SaveButton>}>
        {!state.versions.length && <p class="dim">Every time you publish, a version is kept here. The latest 20 stay.</p>}
        {!!state.versions.length && <div class="panel list">
          {state.versions.map((v: any) => (
            <div class="row" key={v.version}>
              <b style="width:88px">Version {v.version}</b>
              <span class="grow clip">{v.note || <span class="dim">No note</span>}</span>
              <span class="dim small hide-s">{ago(v.at)}{by(v.who)}</span>
              {v.version === state.live ? <span class="tag green">Live</span> : <Button onClick={() => attempt(post(`/api/bots/${doc.id}/revert`, { version: v.version }), `Version ${v.version} is live.`)}>Make live</Button>}
              <Button onClick={async () => { if (await confirm(`Open version ${v.version} in the editor?`, "It replaces the flow, look and documents in the editor for everyone. What is live doesn't change.", "Replace the draft")) await attempt(post(`/api/bots/${doc.id}/revert`, { version: v.version, draft: true }), "Restored."); }}>Edit</Button>
            </div>
          ))}
        </div>}
      </Part>
    </main>
  );
}

/** Flows other than the main one, and agents: what can work without a conversation. */
const workers = (doc: Bot): [string, string, string][] => [
  ...flowIds(doc).filter((f) => f !== MAIN).map((f): [string, string, string] => [`flow:${f}`, `Flow: ${flowName(doc, f)}`, doc.flows?.[f]?.about ?? ""]),
  ...agentIds(doc).map((a): [string, string, string] => [`agent:${a}`, `Agent: ${doc.agents![a].name}`, doc.agents![a].about ?? ""]),
];

/** Lets other programs and agents use parts of this bot as their tools. */
function Offers({ doc, base }: { doc: Bot; base: string }) {
  const chosen = doc.access?.tools ?? [];
  const all: [string, string, string][] = [...workers(doc), ["documents", "Search the documents", "Finds passages in what the bot has read"]];
  const [about, reload] = useLoad<{ names: Record<string, string>; token: string }>(() => bot.settled(() => get(`/api/bots/${doc.id}/offers`)), [doc.id, chosen.join(), doc.flows, doc.agents]);
  const open = !!doc.access?.openTools;
  const address = `${base}/mcp/${doc.id}${open ? `/${about?.token ?? "…"}` : ""}`;
  const put = (key: string, value: unknown) => bot.change({ path: ["access", key], value });
  const renew = async () => {
    if (!(await confirm("Make a new address?", "Whoever uses the old one is locked out at once, and needs the new one from you.", "Make a new one"))) return;
    if (await attempt(post(`/api/bots/${doc.id}/address`, { what: "mcp" }), "Done. The old address is dead.")) reload();
  };
  return (
    <Part icon={<Wrench size={17} />} title="As tools for other agents (MCP)">
      <p class="dim">Programs that speak the Model Context Protocol, such as Claude, code editors, n8n and other OpenBots, can use what you choose here as their own tools. It takes effect when you publish.</p>
      <div class="stack tight">{all.map(([id, name, hint]) => (
        <label class="check" key={id}><input type="checkbox" checked={chosen.includes(id)} onChange={(e) => put("tools", e.currentTarget.checked ? [...chosen, id] : chosen.filter((x) => x !== id))} />
          <span>{name}{chosen.includes(id) && about?.names[id] && <> <code>{about.names[id]}</code></>}{hint ? <span class="dim small"> {hint}</span> : id !== "documents" && chosen.includes(id) && <span class="small err"> Say in its details what it is for: that is how others choose it.</span>}</span></label>
      ))}</div>
      {chosen.length > 0 && <>
        <Toggle label="Whoever knows the address may use them" hint="The address then has a secret part. Off: every caller needs an API key." value={open} onChange={(v) => put("openTools", v)} />
        <Snippet text={JSON.stringify({ mcpServers: { [doc.id]: { type: "http", url: address, ...(open ? {} : { headers: { Authorization: "Bearer YOUR_API_KEY" } }) } } }, null, 2)} />
        <div class="row wrap">{open && <Button onClick={renew}><RefreshCw size={14} />Make a new address</Button>}{!open && isOwner.value && <a href="#/settings/keys">Make an API key</a>}</div>
      </>}
    </Part>
  );
}

/** How a program runs a flow or an agent and gets the result. */
function Runs({ doc, base }: { doc: Bot; base: string }) {
  const all = workers(doc);
  const [pick, setPick] = useState("");
  const now = all.find(([id]) => id === pick) ?? all[0];
  if (!now) return null;
  const [kind, id] = [now[0].split(":")[0], now[0].slice(now[0].indexOf(":") + 1)];
  const inputs = Object.fromEntries((doc.flows?.[id]?.inputs ?? []).filter((i) => i.name).map((i) => [i.name, i.kind === "number" ? 1 : i.kind === "yesno" ? true : i.kind === "choice" ? i.options?.[0] ?? "" : i.about || "…"]));
  const body = kind === "flow" ? { inputs } : { task: "What it has to do" };
  const head = `-H "Authorization: Bearer YOUR_API_KEY" -H "Content-Type: application/json"`;
  return (
    <>
      <h3>Run a flow or an agent</h3>
      <p class="dim">A program gives it what it needs, and gets the result as JSON. With <code>"wait": false</code> it gets the run's id at once, and asks later.</p>
      {all.length > 1 && <Select aria-label="Which" value={now[0]} options={all.map(([v, n]): [string, string] => [v, n])} onChange={setPick} />}
      <Snippet text={`curl -X POST ${base}/api/v1/bots/${doc.id}/${kind}s/${id}/run \\\n  ${head} \\\n  -d '${JSON.stringify(body)}'${kind === "flow" ? `\n\n# Every row of a list, up to 10,000:\ncurl -X POST ${base}/api/v1/bots/${doc.id}/flows/${id}/many \\\n  ${head} \\\n  -d '${JSON.stringify({ rows: [inputs, inputs] })}'` : ""}`} />
    </>
  );
}

const Part = ({ icon, title, aside, children }: { icon: ComponentChildren; title: string; aside?: ComponentChildren; children: ComponentChildren }) => (
  <section class="part stack"><div class="row">{icon}<h2 class="grow">{title}</h2>{aside}</div>{children}</section>
);

function Code({ text }: { text: string }) {
  const svg = useMemo(() => qr(text), [text]);
  return <svg class="qr" viewBox={`0 0 ${svg.n} ${svg.n}`} role="img" aria-label={`QR code for ${text}`}><rect width={svg.n} height={svg.n} fill="#fff" /><path d={svg.d} fill="#000" /></svg>;
}

export function PublishDialog({ doc, onClose }: { doc: Bot; onClose: () => void }) {
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const bad = issues.value.filter((i) => i.error);
  const soft = issues.value.length - bad.length;
  const run = async () => {
    setBusy(true);
    const done = await attempt(bot.settled(() => post(`/api/bots/${doc.id}/publish`, { note })));
    setBusy(false);
    if (done) { toast(`Version ${done.version} is live.`); onClose(); }
  };
  return (
    <Dialog title="Publish" onClose={onClose} footer={<><Button onClick={onClose}>Cancel</Button><Button kind="go" busy={busy} disabled={!!bad.length} onClick={run}>Publish</Button></>}>
      {bad.length ? <>
        <p>These have to be fixed first:</p>
        <div class="stack tight">{bad.map((i) => <button type="button" class="problem" key={`${i.node}${i.text}`} onClick={() => { if (i.node) selected.value = [i.node]; location.hash = `/bot/${doc.id}/flow`; onClose(); }}><i class="dot red" /><span><b>{doc.nodes[i.node ?? ""]?.title || doc.nodes[i.node ?? ""]?.type || "Bot"}</b> {i.text}</span></button>)}</div>
      </> : <>
        <p>Visitors see the new version from their next message.{soft > 0 && ` There ${soft > 1 ? `are ${soft} warnings` : "is 1 warning"} you may want to look at.`}</p>
        <Field label="What changed?" hint="Optional. Helps you find this version again."><Text value={note} onChange={setNote} autoFocus onEnter={run} /></Field>
      </>}
    </Dialog>
  );
}

/** Saves a file that takes the server a moment to make. */
function SaveButton({ path, disabled, children }: { path: string; disabled?: boolean; children: ComponentChildren }) {
  const [busy, setBusy] = useState(false);
  return <Button disabled={disabled} busy={busy} onClick={async () => { setBusy(true); await save(path); setBusy(false); }}><Download size={15} />{children}</Button>;
}

function StaticSite({ doc, live }: { doc: Bot; live: boolean }) {
  const [limits] = useLoad<string[]>(() => get(`/api/bots/${doc.id}/site/limits`), [doc.id]);
  return (
    <Part icon={<Globe size={17} />} title="As a website that needs no server">
      <p class="dim">A folder of plain files with the bot inside it, for GitHub Pages, Amazon S3 or any web host. The whole conversation runs in the visitor's browser.</p>
      {limits && <ul class="plain">{limits.map((l) => <li key={l}>{l}</li>)}</ul>}
      <div class="row"><SaveButton disabled={!live} path={`/api/bots/${doc.id}/site`}>Download website (.zip)</SaveButton>{!live && <span class="dim small">Publish first.</span>}</div>
      <details><summary class="dim">Commands to put it online</summary>
        <div class="stack tight" style="padding-top:10px">
          <p class="small dim">GitHub Pages</p>
          <Snippet text={`unzip ${doc.id}-website.zip -d ${doc.id} && cd ${doc.id}\ngit init -b main && git add -A && git commit -m "Publish ${doc.id}"\ngh repo create ${doc.id} --public --source . --push\ngh api -X POST "repos/{owner}/{repo}/pages" -f "source[branch]=main" -f "source[path]=/"`} />
          <p class="small dim">Amazon S3</p>
          <Snippet text={`unzip ${doc.id}-website.zip -d ${doc.id}\naws s3 sync ${doc.id} s3://YOUR-BUCKET/${doc.id}/`} />
        </div>
      </details>
    </Part>
  );
}

function OwnServer({ doc, live }: { doc: Bot; live: boolean }) {
  const [targets, reload] = useLoad<any[]>(() => get("/api/targets"));
  const [adding, add] = useState(false);
  const [busy, setBusy] = useState("");
  const [done, setDone] = useState<Record<string, { url: string; missing?: string[] }>>({});
  const deploy = async (t: any) => {
    setBusy(t.id);
    const r = await attempt(post(`/api/bots/${doc.id}/deploy`, { target: t.id }));
    setBusy("");
    if (r) setDone({ ...done, [t.id]: r });
  };
  return (
    <Part icon={<Server size={17} />} title="On your own server">
      <p class="dim">Everything works there: agents, automations, voice, staff handoff and channels. Set the server up once, then deploy each version with one click. Models, keys and connections aren't part of a bot. They belong into the server's own studio, and its README says how to open that.</p>
      {!!targets?.length && <div class="panel list">{targets.map((t) => (
        <div class="row wrap" key={t.id}>
          <b>{t.name}</b><span class="grow dim clip">{t.url}</span>
          {done[t.id] && <a href={done[t.id].url} target="_blank"><ExternalLink size={13} /> Open</a>}
          <Button kind="go" busy={busy === t.id} disabled={!live} onClick={() => deploy(t)}>Deploy</Button>
          {isOwner.value && <IconButton kind="bare" label={`Forget ${t.name}`} onClick={async () => { if (await confirm(`Forget ${t.name}?`, "The bot keeps running there. You just can't deploy to it from here any more.", "Forget")) { await attempt(del(`/api/targets/${t.id}`)); reload(); } }}><Trash2 size={15} /></IconButton>}
          {!!done[t.id]?.missing?.length && <div class="note amber" style="flex-basis:100%"><p>It is live. In that server's studio, this is still to do:</p><ul class="plain">{done[t.id].missing!.map((m) => <li key={m}>{m}</li>)}</ul></div>}
        </div>
      ))}</div>}
      {isOwner.value ? (
        <div class="row wrap">
          <Button onClick={() => add(true)}>Add your server</Button>
          <SaveButton disabled={!live} path={`/api/bots/${doc.id}/kit`}>Download server kit (.zip)</SaveButton>
          <span class="dim small">The kit has Docker Compose files with automatic HTTPS, the bot and its token.</span>
        </div>
      ) : !targets?.length && <p class="dim">An owner can add a server here.</p>}
      {adding && <AddServer onClose={() => { add(false); reload(); }} />}
    </Part>
  );
}

function AddServer({ onClose }: { onClose: () => void }) {
  const [t, set] = useState({ name: "", url: "", token: "" });
  const [busy, setBusy] = useState(false);
  const save = async () => {
    setBusy(true);
    const ok = await attempt(post("/api/targets", t), "Server added.");
    setBusy(false);
    if (ok) onClose();
  };
  return (
    <Dialog title="Add your server" onClose={onClose} footer={<><Button onClick={onClose}>Cancel</Button><Button kind="go" busy={busy} onClick={save}>Check and add</Button></>}>
      <Field label="Address"><Text value={t.url} onChange={(url) => set({ ...t, url })} placeholder="https://bots.example.org" autoFocus /></Field>
      <Field label="Token" hint="OPENBOT_DEPLOY_TOKEN from the .env file in the server kit."><Text type="password" value={t.token} onChange={(token) => set({ ...t, token })} /></Field>
      <Field label="Name"><Text value={t.name} onChange={(name) => set({ ...t, name })} placeholder="Museum website" /></Field>
    </Dialog>
  );
}
