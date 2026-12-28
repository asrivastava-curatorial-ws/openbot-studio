import { Activity, Archive, ArrowLeftRight, AudioLines, Bot as BotIcon, Braces, HardDrive, KeyRound, Languages, Link2, LockKeyhole, Mail, MessageCircle, MessageSquareReply, Search, ShieldCheck, UserPlus, Users, Webhook, Wrench } from "lucide-preact";
import type { ComponentChildren } from "preact";
import { useEffect, useState } from "preact/hooks";
import { bot } from "../lib/doc";
import { del, get, post, put } from "../lib/net";
import { ago, attempt, Button, confirm, CopyText, Dialog, Field, menuUnder, Num, Select, Snippet, Text, Toggle, useLoad } from "../lib/ui";
import { BackupsPage, EmailPage, HooksPage, KeysPage, SecretsPage, TeamsPage, ToolsPage, TranslationPage } from "./Admin";
import { ApiEditor, ApiList } from "./Apis";
import { Connections } from "./Connections";
import { Lines } from "./fields";
import { LanguagesPage } from "./LanguagesPage";
import { StoragePage } from "./Storage";
import { VoicePage } from "./Voice";

export interface Data { settings: any; apis: { def: any; builtin: boolean; edited: boolean }[]; languages: any[]; models: { catalog: any[]; own: any[]; installed: any[] }; status: Record<string, { state: string; text: string }>; programs: Record<string, boolean>; chat: any }
export interface PageProps { data: Data; reload: () => void; save: (patch: Record<string, unknown>, done?: string) => Promise<void> }

const PAGES: [string, [string, string, any][]][] = [
  ["What bots can do", [["ai", "AI model", BotIcon], ["voice", "Voice and models", AudioLines], ["languages", "Languages", Languages], ["translation", "Translation", ArrowLeftRight], ["email", "Email", Mail]]],
  ["Other systems", [["channels", "Channels", MessageCircle], ["tools", "Tools and data", Wrench], ["apis", "APIs", Braces], ["hooks", "Webhooks", Webhook], ["secrets", "Passwords and keys", LockKeyhole], ["keys", "API keys", KeyRound]]],
  ["This installation", [["people", "Accounts", Users], ["teams", "Teams and replies", MessageSquareReply], ["network", "Sharing", Link2], ["storage", "Storage", HardDrive], ["backups", "Backups", Archive], ["safety", "Safety", ShieldCheck], ["activity", "Activity", Activity]]],
];

export function Settings({ page, sub }: { page: string; sub?: string }) {
  const [data, reload] = useLoad<Data>(() => get("/api/settings"));
  useEffect(() => {
    let timer = 0;
    const f = (m: any) => {
      if (!["settings", "models", "status", "storage"].includes(m.t)) return;
      clearTimeout(timer);
      timer = window.setTimeout(reload, 80);
    };
    bot.heard.add(f);
    return () => { bot.heard.delete(f); clearTimeout(timer); };
  }, []);
  if (!data) return null;
  const save = async (patch: Record<string, unknown>, done?: string) => { await attempt(put("/api/settings", patch), done); reload(); };
  const props = { data, reload, save };
  return (
    <div class="settings">
      <nav aria-label="Settings">{PAGES.map(([group, list]) => <div key={group}><b class="small dim">{group}</b>{list.map(([id, name, Icon]) => <a key={id} href={`#/settings/${id}`} class={page === id ? "on" : ""} aria-current={page === id ? "page" : undefined}><Icon size={16} />{name}</a>)}</div>)}</nav>
      <main class="page" key={page}>
        {page === "ai" ? <AiPage {...props} /> : page === "voice" ? <VoicePage {...props} /> : page === "channels" ? <ChannelsPage {...props} />
          : page === "apis" ? (sub ? <ApiEditor key={sub} id={sub} {...props} /> : <ApiList {...props} />)
          : page === "translation" ? <TranslationPage {...props} /> : page === "email" ? <EmailPage {...props} /> : page === "tools" ? <ToolsPage {...props} /> : page === "hooks" ? <HooksPage {...props} /> : page === "secrets" ? <SecretsPage {...props} /> : page === "keys" ? <KeysPage />
          : page === "teams" ? <TeamsPage {...props} /> : page === "backups" ? <BackupsPage {...props} />
          : page === "languages" ? <LanguagesPage {...props} /> : page === "people" ? <PeoplePage /> : page === "network" ? <NetworkPage {...props} />
          : page === "storage" ? <StoragePage /> : page === "safety" ? <SafetyPage {...props} /> : <ActivityPage />}
      </main>
    </div>
  );
}

function AiPage(p: PageProps) {
  const { data, save } = p;
  const chats = data.settings.connections.filter((c: any) => data.apis.find((a) => a.def.id === c.api)?.def.kind === "chat");
  const found = data.chat && !chats.some((c: any) => c.id === data.chat.id);
  return (
    <>
      <h1>AI model</h1>
      <p class="dim">Flows, buttons, topics and document search work without a model. Agents, AI replies and translation need one. Any model server works; everything stays on your machines when the server does.</p>
      {data.settings.chat === "off" ? <p class="note">Models are switched off. Agents and AI steps can't answer.</p> : data.chat ? <p class="note">Using {found ? `the ${data.chat.api === "ollama" ? "Ollama" : "model server"} found at ${data.chat.url}` : chats.find((c: any) => c.id === data.chat.id)?.name}.</p>
        : <p class="note amber">No model server is running on this computer. Start one, or add yours below.</p>}
      <Connections kind="chat" {...p} />
      <Field label="Bots use" hint="An agent or an AI step can also have a server and a model of its own."><Select value={data.settings.chat} options={[["", "Whatever runs on this computer"], ...chats.map((c: any): [string, string] => [c.id, c.name]), ["off", "No model at all"]]} onChange={(chat) => save({ chat })} /></Field>
      <section class="part stack">
        <h2>Get a model for this computer</h2>
        <p class="dim">Gemma 4 is Apache-licensed and trained on over 140 languages. Try it with your own questions in Kannada and Assamese before relying on it; small models make more mistakes there than in English and Hindi. Agents that use many tools want the larger one.</p>
        <Snippet text={"curl -fsSL https://ollama.com/install.sh | sh\nollama pull gemma4:e4b-it-qat   # 6.1 GB, for a graphics card with 8 GB or more\nollama pull gemma4:e2b          # smaller, for computers without one\nollama pull bge-m3              # optional, matches questions and documents across languages"} />
        <p class="small dim">OpenBot finds Ollama, llama.cpp and LM Studio by itself when they run on this computer.</p>
      </section>
    </>
  );
}

function ChannelsPage(p: PageProps) {
  const { data } = p;
  const phone = data.settings.connections.some((c: any) => c.api === "phone");
  return (
    <>
      <h1>Channels</h1>
      <p class="dim">Connect a published bot to where people already are. Each connection answers with one bot.</p>
      <Connections kind="channel" {...p} />
      {!data.programs.ffmpeg && <p class="note amber">Voice notes need ffmpeg, which isn't installed on this computer: <code>sudo apt install ffmpeg</code></p>}
      {phone && <Field label="Port for phone calls" hint="Asterisk connects here. 9092 unless you change it."><Num value={data.settings.phonePort || 9092} min={1} max={65535} onChange={(phonePort) => p.save({ phonePort }, "Saved.")} /></Field>}
      <p class="dim small">When a service changes how it works, open <a href="#/settings/apis">APIs</a> and edit the addresses, versions, messages and fields yourself.</p>
    </>
  );
}

// ---- People --------------------------------------------------------------------------------------

const ROLES: [string, string][] = [["operator", "Operator: reads and answers conversations"], ["editor", "Editor: also builds and publishes bots"], ["owner", "Owner: also changes settings and people"]];

function PeoplePage() {
  const [people, reload] = useLoad<any[]>(() => get("/api/users"));
  const [places] = useLoad<any>(() => get("/api/places"));
  const [adding, add] = useState<{ name: string; role: string }>();
  const [invite, setInvite] = useState<{ name: string; url: string }>();
  const link = (token: string) => `${places?.server ? location.origin : places?.lan?.[0] ?? places?.local}/#invite=${token}`;
  const change = async (u: any, body: any, done?: string) => {
    const r = await attempt(put(`/api/users/${u.id}`, body), done);
    if (r?.invite) setInvite({ name: u.name, url: link(r.invite) });
    reload();
  };
  return (
    <>
      <div class="row wrap"><h1 class="grow">Accounts</h1><Button kind="go" onClick={() => add({ name: "", role: "editor" })}><UserPlus size={15} />Add a person</Button></div>
      <p class="dim">Give each colleague their own account. They set their own password from a link you send them.</p>
      {places && !places.lan && !places.server && <p class="note amber">Other computers can't reach the studio yet. <a href="#/settings/network">Turn on network sharing</a></p>}
      {places?.server && <p class="note">Colleagues need a way to this studio: SSH as you do, or an address of its own. The README of the server kit shows both.</p>}
      <div class="panel list">
        <div class="row"><b class="grow">You, on this computer</b><span class="dim small">Owner. Opening the app signs you in.</span></div>
        {people?.map((u) => (
          <div class="row wrap" key={u.id}>
            <b class="grow">{u.name}</b>
            {u.codes && <span class="tag" title="Signs in with a code from a phone as well">Codes</span>}
            <span class="dim small">{u.disabled ? "Blocked" : u.active ? (u.seen ? `Last here ${ago(u.seen)}` : "") : u.invited ? "Invited" : "Invite expired"}</span>
            <div style="width:140px"><Select aria-label={`Role of ${u.name}`} value={u.role} options={ROLES.map(([v, l]): [string, string] => [v, l.split(":")[0]])} onChange={(role) => change(u, { role }, "Role changed.")} /></div>
            <Button onClick={(e) => menuUnder(e.currentTarget, [
              { label: u.active ? "New password link" : "New invite link", run: () => change(u, { invite: true }) },
              ...(u.codes ? [{ label: "Switch off sign-in codes", run: () => change(u, { codesOff: true }, "Switched off. They can set them up again themselves.") }] : []),
              { label: u.disabled ? "Allow again" : "Block", run: () => change(u, { disabled: !u.disabled }) },
              { label: "Remove", bad: true, run: async () => { if (await confirm(`Remove ${u.name}?`, "They are signed out at once.", "Remove")) { await attempt(del(`/api/users/${u.id}`)); reload(); } } },
            ])}>More</Button>
          </div>
        ))}
      </div>
      <ul class="plain dim">{ROLES.map(([v, l]) => <li key={v}>{l}</li>)}</ul>
      {adding && (
        <Dialog title="Add a person" onClose={() => add(undefined)} footer={<><Button onClick={() => add(undefined)}>Cancel</Button><Button kind="go" onClick={async () => {
          const r = await attempt(post("/api/users", adding));
          if (r) { setInvite({ name: adding.name, url: link(r.invite) }); add(undefined); reload(); }
        }}>Create the link</Button></>}>
          <Field label="Name"><Text value={adding.name} onChange={(name) => add({ ...adding, name })} autoFocus /></Field>
          <Field label="Role"><Select value={adding.role} options={ROLES} onChange={(role) => add({ ...adding, role })} /></Field>
        </Dialog>
      )}
      {invite && (
        <Dialog title={`Link for ${invite.name}`} onClose={() => setInvite(undefined)} footer={<Button kind="go" onClick={() => setInvite(undefined)}>Done</Button>}>
          <p>Send this to {invite.name}. It works once, for seven days. It isn't shown again.</p>
          <pre class="code">{invite.url}</pre><div><CopyText text={invite.url} /></div>
        </Dialog>
      )}
    </>
  );
}

// ---- Sharing -------------------------------------------------------------------------------------

function NetworkPage({ data, save }: PageProps) {
  const s = data.settings;
  const [places, reload] = useLoad<any>(() => get("/api/places"), [s.lan, s.lanPort, s.publicUrl, s.publicPort]);
  const [url, setUrl] = useState(s.publicUrl);
  useEffect(() => { reload(); }, [data]);
  const state = (id: string) => data.status[id] && <span class={`tag ${data.status[id].state === "ok" ? "green" : "red"}`}>{data.status[id].state === "ok" ? "Open" : data.status[id].text}</span>;
  const address = (hint: string) => <Field label="Public address" hint={hint}><div class="row"><Text value={url} onChange={setUrl} placeholder="https://bots.example.org" /><Button disabled={url === s.publicUrl} onClick={() => save({ publicUrl: url }, "Saved.")}>Save</Button></div></Field>;
  if (places?.server) {
    return (
      <>
        <h1>Sharing</h1>
        <p>This server shows its bots to everyone, and its studio only here.</p>
        {address("Used in links, website snippets and webhooks. When the server starts, OPENBOT_ADDRESS sets it.")}
      </>
    );
  }
  return (
    <>
      <h1>Sharing</h1>
      <Toggle label="Share on this network" hint="Colleagues can build bots with you in their browser, and phones, tablets and kiosks can open them. People need an account to see the studio." value={s.lan} onChange={(lan) => save({ lan })} />
      {s.lan && <>
        <div class="row wrap">{places?.lan?.map((a: string) => <span class="row" key={a}><a href={a} target="_blank">{a}</a><CopyText text={a} /></span>)}{state("lan")}</div>
        <Field label="Port"><Num value={s.lanPort} min={1} max={65535} onChange={(lanPort) => save({ lanPort })} /></Field>
        <p class="dim small">The address uses https with a certificate this computer made, because browsers only allow the microphone on secure pages. Each browser asks once whether to trust it. If a firewall is on: <code>sudo ufw allow {s.lanPort}/tcp</code></p>
      </>}
      <section class="part stack">
        <h2>On the internet</h2>
        <p class="dim">To make bots on this computer reachable from outside, open a port that serves only the public bot pages and webhooks, never the studio. Then point a tunnel or reverse proxy at it.</p>
        <Toggle label="Open the public port" hint="Only this computer can connect to it, so nothing is exposed until you add a tunnel or proxy." value={s.publicPort !== 0} onChange={(on) => save({ publicPort: on ? 7790 : 0 })} />
        {s.publicPort !== 0 && <>
          <div class="row">{state("public")}</div>
          <Field label="Port"><Num value={s.publicPort} min={1} max={65535} onChange={(publicPort) => save({ publicPort })} /></Field>
          <Snippet text={`# A quick public address for trying things out:\ncloudflared tunnel --url http://127.0.0.1:${s.publicPort}\n\n# Or with your own domain, using Caddy:\ncaddy reverse-proxy --from bots.example.org --to 127.0.0.1:${s.publicPort}`} />
        </>}
        {address("Used in links, website snippets and webhooks.")}
      </section>
    </>
  );
}

function SafetyPage({ data, save }: PageProps) {
  const s = data.settings;
  const [hosts, setHosts] = useState<string[]>(s.apiHosts);
  const [folders, setFolders] = useState<string[]>(s.folders);
  return (
    <>
      <h1>Safety</h1>
      <Field label="Websites that tools and flows may reach" hint="One host per line, such as api.example.org or *.example.org. This keeps a bot from being used to reach other machines on your network. A single * allows everything.">
        <Lines rows={4} value={hosts} onChange={setHosts} />
      </Field>
      <div><Button disabled={hosts.join() === s.apiHosts.join()} onClick={() => save({ apiHosts: hosts }, "Saved.")}>Save</Button></div>
      <Field label="Folders that flows may use" hint="One per line. “Read or write a file” steps and automations that watch a folder only reach files in these folders. Empty allows none.">
        <Lines rows={3} value={folders} onChange={setFolders} placeholder="/home/museum/reports" />
      </Field>
      <div><Button disabled={folders.join() === s.folders.join()} onClick={() => save({ folders }, "Saved.")}>Save</Button></div>
      <Field label="Keep conversations and runs for (days)" hint="Older ones are deleted. 0 keeps conversations for an hour, and runs for a day."><Num value={s.keepDays} min={0} max={3650} onChange={(keepDays) => save({ keepDays }, "Saved.")} /></Field>
      <Field label="AI replies at the same time" hint="More visitors wait less, but each reply gets slower. Takes effect after a restart."><Num value={s.parallel} min={1} max={64} onChange={(parallel) => save({ parallel }, "Saved.")} /></Field>
    </>
  );
}

function ActivityPage() {
  const [list] = useLoad<any[]>(() => get("/api/activity"));
  const [query, setQuery] = useState("");
  return (
    <>
      <h1>Activity</h1>
      {list && !list.length && <p class="dim">Nothing yet.</p>}
      <div class="searchbox"><Search size={16} /><Text value={query} onChange={setQuery} placeholder="A name, a bot or what was done" aria-label="Search" /></div>
      <table class="values wide"><tbody>{list?.filter((a) => !query.trim() || `${a.who} ${a.what} ${a.detail}`.toLowerCase().includes(query.trim().toLowerCase())).map((a, i) => <tr key={i}><td class="dim">{new Date(a.at * 1000).toLocaleString()}</td><th>{a.who}</th><td>{a.what}</td><td class="dim">{a.detail}</td></tr>)}</tbody></table>
    </>
  );
}

export function Group({ title, children, aside }: { title: string; children: ComponentChildren; aside?: ComponentChildren }) {
  return <section class="part stack"><div class="row"><h2 class="grow">{title}</h2>{aside}</div>{children}</section>;
}
