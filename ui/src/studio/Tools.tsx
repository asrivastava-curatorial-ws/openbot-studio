// The bot's tools: made from a service, an OpenAPI description, a curl command or an MCP server, or by hand.
import { CloudDownload, Copy, FileUp, LogIn, Play, Plus, RefreshCw, Trash2, Wrench } from "lucide-preact";
import { useState } from "preact/hooks";
import { bot } from "../lib/doc";
import { get, post, put as putTo } from "../lib/net";
import type { Bot, Header, Tool } from "../lib/types";
import { attempt, Button, confirm, count, Dialog, Field, IconButton, Num, pickFile, Select, Text, toast, Toggle, uid, useLoad } from "../lib/ui";
import { agentIds, troubled, Troubles } from "./Agents";
import { Assign, Choices, ConnectionPick, Expression, Json, Rows, Template, Value } from "./fields";
import { Show, took } from "./Passing";
import { type Begin, SignInDialog } from "./SignIns";
import { can, go, isOwner, loadLanguages } from "./state";
import { CodeBox } from "./Steps";

const toolIds = (doc: Bot) => Object.entries(doc.tools ?? {}).sort((a, b) => (a[1].order ?? 0) - (b[1].order ?? 0) || a[1].name.localeCompare(b[1].name)).map((x) => x[0]);
const EMPTY = { type: "object", properties: {} };
const blank = (kind: string, order: number): Tool => ({ name: { http: "New tool", code: "New code tool", email: "Send an email" }[kind] ?? "New tool", about: "", kind, order, schema: structuredClone(EMPTY), ...(kind === "http" ? { method: "GET", url: "https://" } : {}) });

interface Change { field: string; text: string; was: any; now: any; mine: any; clash: boolean }
interface Checked { problem?: string; gone?: boolean; changes?: Change[]; tool?: Tool }

export function Tools({ doc, id }: { doc: Bot; id?: string }) {
  const [adding, setAdding] = useState(false);
  const [checked, setChecked] = useState<Record<string, Checked>>({});
  const [busy, setBusy] = useState(false);
  const all = toolIds(doc);
  const open = id && doc.tools?.[id] ? id : all[0];
  const linked = all.filter((t) => doc.tools![t].origin?.url);
  const add = (tools: Tool[]) => {
    const made = tools.map((t, i) => ({ id: `t${uid()}`, tool: { ...t, order: all.length + i } }));
    bot.change(...made.map((m) => ({ path: ["tools", m.id], value: m.tool })));
    setAdding(false);
    if (made[0]) go(`/bot/${doc.id}/tools/${made[0].id}`);
    if (made.length) toast(`${count(made.length, "tool")} added. Agents may use ${made.length === 1 ? "it" : "them"} once you allow it, and flows with the “Use a tool” step.`);
  };
  const check = async (only?: string) => {
    setBusy(true);
    const r = await attempt(bot.settled(() => post(`/api/bots/${doc.id}/tools/check`, only ? { tool: only } : {})));
    setBusy(false);
    if (!r) return;
    setChecked({ ...checked, ...r });
    const news = Object.values<Checked>(r).filter((c) => c.gone || c.problem || c.changes?.length).length;
    if (!only) toast(news ? `${count(news, "tool")} need${news === 1 ? "s" : ""} a look.` : "Nothing has changed.");
  };
  const mark = (t: string) => { const c = checked[t]; return c && (c.gone || c.problem || c.changes?.length) ? <i class="flag" title="Its description has changed" /> : troubled(`tool:${t}`) ? <i class="flag bad" title="Has problems" /> : null; };
  return (
    <div class="settings">
      <nav aria-label="Tools">
        {all.map((t) => <a key={t} href={`#/bot/${doc.id}/tools/${t}`} class={t === open ? "on" : ""}><Wrench size={14} /><span class="clip grow">{doc.tools![t].name || "Tool"}</span>{mark(t)}</a>)}
        <button type="button" onClick={() => setAdding(true)}><Plus size={15} />Add tools</button>
        {linked.length > 1 && <button type="button" disabled={busy} onClick={() => check()}><RefreshCw size={14} />{busy ? "Asking…" : "Check all for changes"}</button>}
      </nav>
      {open ? <ToolPage key={open} doc={doc} id={open} t={doc.tools![open]} checked={checked[open]} onCheck={() => check(open)} busy={busy} forget={() => setChecked({ ...checked, [open]: {} })} /> : (
        <main class="page">
          <h1>Tools</h1>
          <p>A tool lets agents and flows do something outside of the conversation: look up the weather, write to Slack, open an issue, switch a light, ask your own programs. Make them from what a service publishes about itself, and OpenBot can tell you later what has changed there.</p>
          <div class="row wrap"><Button kind="go" onClick={() => setAdding(true)}><Plus size={15} />Add tools</Button></div>
        </main>
      )}
      {adding && <AddTools onAdd={add} onClose={() => setAdding(false)} order={all.length} />}
    </div>
  );
}

// ---- Adding ----------------------------------------------------------------------------------------

const WAYS: [string, string][] = [["service", "Services"], ["openapi", "OpenAPI"], ["curl", "curl command"], ["mcp", "MCP server"], ["own", "By hand"]];
interface Found { title: string; shut: string[]; secrets: { name: string; about: string; have: boolean; value?: string; signin?: Begin | null }[]; tools: { id: string; group: string; notes: string[]; tool: Tool; destroys?: boolean }[] }

function AddTools({ onAdd, onClose, order }: { onAdd: (t: Tool[]) => void; onClose: () => void; order: number }) {
  const [way, setWay] = useState("service");
  const [found, setFound] = useState<Found>();
  const [chosen, choose] = useState<number[]>([]);
  const [query, setQuery] = useState("");
  const [text, setText] = useState("");
  const [server, setServer] = useState(() => can.peek().connections.find((c) => c.kind === "mcp" && c.enabled)?.id ?? "");
  const [busy, setBusy] = useState(false);
  const [services] = useLoad<any[]>(() => get("/api/tools/services"));
  const read = async (body: unknown) => {
    setBusy(true);
    const r: Found | undefined = await attempt(post("/api/tools/read", body));
    setBusy(false);
    if (!r) return;
    setFound(r);
    setQuery("");
    choose(r.tools.length <= 5 ? r.tools.map((_, i) => i) : []);
  };
  const file = async () => { const [f] = await pickFile(".json,.yaml,.yml"); if (f) read({ text: await f.text() }); };
  const back = () => { setFound(undefined); choose([]); setQuery(""); };
  const bare = (s: string) => s.toLowerCase();
  if (found) {
    const list = found.tools.map((t, i) => ({ ...t, i })).filter((t) => !query || bare(`${t.id} ${t.group} ${t.tool.name} ${t.tool.about}`).includes(bare(query)));
    const groups = [...new Set(list.map((t) => t.group))];
    const all = list.length > 0 && list.every((t) => chosen.includes(t.i));
    return (
      <Dialog title={found.title || "What it offers"} onClose={onClose} wide footer={<><Button onClick={back}>Back</Button><span class="grow" /><Button onClick={onClose}>Cancel</Button><Button kind="go" disabled={!chosen.length} onClick={() => onAdd(chosen.map((i) => found.tools[i].tool))}>{chosen.length ? `Add ${count(chosen.length, "tool")}` : "Choose some"}</Button></>}>
        <Needs secrets={found.secrets} hosts={found.shut} onDone={(s, h) => setFound({ ...found, secrets: s, shut: h })} />
        {found.tools.length > 5 && <div class="row"><div class="grow"><Text value={query} onChange={setQuery} autoFocus placeholder={`Search in ${found.tools.length}`} aria-label="Search" /></div><Button onClick={() => choose(all ? chosen.filter((i) => !list.some((t) => t.i === i)) : [...new Set([...chosen, ...list.map((t) => t.i)])])}>{all ? "None of these" : "All of these"}</Button></div>}
        {found.tools.length > 30 && chosen.length > 20 && <p class="note amber small">Agents choose better among a few tools. Take only what you need; more can be added at any time.</p>}
        <div class="offers">
          {groups.map((g) => <section key={g}>{g && <h3>{g}</h3>}{list.filter((t) => t.group === g).slice(0, 200).map((t) => (
            <Toggle key={t.i} label={<><b>{t.tool.name}</b> {t.id && <code class="small">{t.id}</code>}{t.destroys && <span class="tag amber">Can delete or change things</span>}</>} value={chosen.includes(t.i)} onChange={(on) => choose(on ? [...chosen, t.i] : chosen.filter((x) => x !== t.i))}
              hint={<>{t.tool.about !== t.tool.name && shorten(t.tool.about ?? "", 240)}{t.notes.map((n) => <span class="warn" key={n}> {n}</span>)}</>} />
          ))}</section>)}
          {!list.length && <p class="dim">Nothing has that in it.</p>}
        </div>
      </Dialog>
    );
  }
  const pick = (s: any) => {
    setFound({ title: s.name, shut: s.shut, secrets: s.secrets, tools: s.tools.map((t: any) => ({ id: "", group: "", notes: [], tool: t.tool })) });
    choose(s.tools.map((_: any, i: number) => i));
  };
  const groups = [...new Set((services ?? []).map((s) => s.group as string))];
  return (
    <Dialog title="Add tools" onClose={onClose} wide footer={<Button onClick={onClose}>Cancel</Button>}>
      <div class="tabs wrap" role="tablist">{WAYS.map(([w, name]) => <button type="button" role="tab" key={w} aria-selected={way === w} class={way === w ? "on" : ""} onClick={() => setWay(w)}>{name}</button>)}</div>
      {way === "service" && <>
        <Text value={query} onChange={setQuery} placeholder="Search services" aria-label="Search services" autoFocus />
        <div class="offers">
          {groups.map((g) => { const list = (services ?? []).filter((s) => s.group === g && bare(`${s.name} ${s.about}`).includes(bare(query))); return list.length > 0 && (
            <section key={g}><h3>{g}</h3><div class="starts services">{list.map((s) => <button type="button" key={s.id} onClick={() => pick(s)}><b>{s.name}</b><span class="dim small">{s.about}</span></button>)}</div></section>
          ); })}
        </div>
        <p class="dim small">Not here? Nearly every service publishes an OpenAPI description, or shows a curl command in its documentation. Both work.</p>
      </>}
      {way === "openapi" && <>
        <p>Give the address of the service's OpenAPI description (also called Swagger), as JSON or YAML. You then choose which of its operations become tools. OpenBot remembers the address, and “Check for changes” compares them with it later.</p>
        <Field label="Address"><Text value={text} onChange={setText} autoFocus placeholder="https://api.example.org/openapi.json" onEnter={() => read({ url: text })} /></Field>
        <div class="row wrap"><Button kind="go" busy={busy} disabled={!text.trim()} onClick={() => read({ url: text })}><CloudDownload size={15} />Read it</Button><Button disabled={busy} onClick={file}><FileUp size={15} />Or open a file</Button></div>
        {(services ?? []).some((s) => s.openapi) && <div class="small dim">Published by: {(services ?? []).filter((s) => s.openapi).map((s, i) => <>{i > 0 && ", "}<button type="button" class="linkish" key={s.id} onClick={() => setText(s.openapi)}>{s.name}</button></>)}</div>}
      </>}
      {way === "curl" && <>
        <p>Paste a command from a service's documentation. Its values become inputs that agents may fill in, and keep what you pasted as their usual value. Keys are taken out and kept in Settings.</p>
        <Text rows={8} value={text} onChange={setText} autoFocus aria-label="curl command" placeholder={"curl https://api.example.org/v1/bookings \\\n  -H \"Authorization: Bearer YOUR_KEY\" \\\n  -d '{\"day\": \"2027-01-26\", \"people\": 4}'"} />
        <div><Button kind="go" busy={busy} disabled={!text.trim()} onClick={() => read({ curl: text })}>Make a tool of it</Button></div>
      </>}
      {way === "mcp" && <>
        <p>Programs and services with an MCP server offer their tools ready to use. Connect one, then choose which of them this bot may have.</p>
        <Field label="Server"><ConnectionPick kind="mcp" value={server} onChange={setServer} /></Field>
        <div class="row wrap"><Button kind="go" busy={busy} disabled={!server} onClick={() => read({ server })}><CloudDownload size={15} />See what it offers</Button>{isOwner.value && can.value.connections.some((c) => c.kind === "mcp") && <a class="btn" href="#/settings/tools">Connect another</a>}</div>
      </>}
      {way === "own" && <div class="starts">
        <button type="button" onClick={() => onAdd([blank("http", order)])}><b>Web request</b><span class="dim small">Any address that takes a request and answers.</span></button>
        <button type="button" onClick={() => onAdd([{ ...blank("code", order), code: "return { answer: input.a * input.b };", schema: { type: "object", properties: { a: { type: "number" }, b: { type: "number" } }, required: ["a", "b"] } }])}><b>JavaScript</b><span class="dim small">For sums, checks and rules that a model shouldn't do in its head.</span></button>
        <button type="button" onClick={() => onAdd([blank("email", order)])}><b>Email</b><span class="dim small">Writes to an address you set, or one the agent finds out.</span></button>
      </div>}
    </Dialog>
  );
}

/** Keys and hosts a service needs. Owners can deal with both right here. */
function Needs({ secrets, hosts, onDone }: { secrets: Found["secrets"]; hosts: string[]; onDone: (s: Found["secrets"], h: string[]) => void }) {
  const missing = secrets.filter((s) => !s.have);
  const wanted = missing.filter((s) => !s.signin);
  const [signing, sign] = useState<Begin>();
  const [values, setValues] = useState<Record<string, string>>(() => Object.fromEntries(secrets.map((s) => [s.name, s.value ?? ""])));
  if (!missing.length && !hosts.length) return null;
  if (!isOwner.value) return <p class="note amber small">{hosts.length > 0 && <>Calls to {hosts.join(", ")} aren't allowed yet. </>}{missing.length > 0 && <>Missing keys and sign-ins: {missing.map((s) => s.name).join(", ")}. </>}An owner can add these in Settings.</p>;
  const allow = async () => {
    const s = await attempt(get("/api/settings"));
    if (s && (await attempt(putTo("/api/settings", { apiHosts: [...s.settings.apiHosts, ...hosts] }), "Allowed."))) onDone(secrets, []);
  };
  const keep = async () => {
    const s = await attempt(get("/api/settings"));
    const filled = Object.fromEntries(wanted.filter((w) => values[w.name]?.trim()).map((w) => [w.name, values[w.name].trim()]));
    if (s && (await attempt(putTo("/api/settings", { secrets: { ...s.settings.secrets, ...filled } }), "Kept."))) { onDone(secrets.map((x) => ({ ...x, have: x.have || x.name in filled })), hosts); loadLanguages(); }
  };
  return (
    <div class="needs stack">
      {hosts.length > 0 && <div class="row wrap"><span class="grow">OpenBot only calls hosts that you allow. This needs {hosts.map((h) => <code key={h}>{h}</code>)}</span><Button onClick={allow}>Allow</Button></div>}
      {missing.filter((s) => s.signin).map((s) => <div class="row wrap" key={s.name}><span class="grow"><b>{s.name}</b><br /><span class="dim small">{s.about}</span></span><Button onClick={() => sign({ ...s.signin!, id: s.name, name: s.name.replace(/_/g, " ").replace(/^./, (c) => c.toUpperCase()) })}><LogIn size={15} />Sign in</Button></div>)}
      {signing && <SignInDialog start={signing} onClose={() => sign(undefined)} onDone={(id) => { sign(undefined); onDone(secrets.map((x) => ({ ...x, have: x.have || x.name === id })), hosts); }} />}
      {wanted.length > 0 && <>
        {wanted.map((s) => <Field key={s.name} label={s.name} hint={s.about}><Text type={/^the address/i.test(s.about) ? "text" : "password"} value={values[s.name] ?? ""} onChange={(v) => setValues({ ...values, [s.name]: v })} /></Field>)}
        <div class="row wrap"><Button disabled={!wanted.some((w) => values[w.name]?.trim())} onClick={keep}>{wanted.length === 1 ? "Keep it" : "Keep them"}</Button><span class="dim small grow">Kept in Settings on this computer, never in the bot. You can also do it later.</span></div>
      </>}
    </div>
  );
}

// ---- One tool ----------------------------------------------------------------------------------------

function ToolPage({ doc, id, t, checked, onCheck, busy, forget }: { doc: Bot; id: string; t: Tool; checked?: Checked; onCheck: () => void; busy: boolean; forget: () => void }) {
  const set = (key: string, value: unknown) => bot.change({ path: ["tools", id, key], value });
  const kind = t.kind ?? "http";
  const users = agentIds(doc).filter((a) => doc.agents![a].uses?.some((u) => u.id === `tool:${id}`));
  const steps = Object.values(doc.nodes).filter((n) => n.type === "tool" && n.data?.tool === id).length;
  const remove = async () => {
    const used = users.length + steps;
    if (!(await confirm(`Delete ${t.name}?`, used ? `${count(users.length, "agent")} and ${count(steps, "step")} use it. Undo brings it back.` : "Undo brings it back.", "Delete"))) return;
    bot.change({ path: ["tools", id], value: undefined }, ...users.map((a) => ({ path: ["agents", a, "uses"], value: doc.agents![a].uses!.filter((u) => u.id !== `tool:${id}`) })));
    go(`/bot/${doc.id}/tools`);
  };
  const copy = () => { const c = `t${uid()}`; bot.change({ path: ["tools", c], value: { ...structuredClone(t), name: `${t.name} copy`, order: (t.order ?? 0) + 0.5 } }); go(`/bot/${doc.id}/tools/${c}`); };
  const [tried, setTried] = useState<{ input: Record<string, unknown>; result: any }>();
  // For formulas to know what the tool was told and what came back.
  const inputs = Object.fromEntries(Object.entries<any>(t.schema?.properties ?? {}).map(([name, rule]) => [name, tried?.input[name] ?? example(rule)]));
  const seen = JSON.stringify({ input: inputs, ...(tried?.result ? { response: tried.result.got, status: tried.result.status } : {}) });
  const from = t.origin?.url?.startsWith("mcp:") ? can.value.connections.find((c) => c.id === t.origin!.url!.slice(4))?.name ?? "an MCP server" : t.origin?.url;
  return (
    <main class="page" data-known={seen.length < 300_000 ? seen : JSON.stringify({ input: inputs })}>
      <div class="row wrap sticky">
        <h1 class="unseen">{t.name}</h1>
        <input class="title big grow" value={t.name} aria-label="Name" maxLength={80} onInput={(e) => set("name", e.currentTarget.value)} />
        <IconButton kind="bare" label="Duplicate" onClick={copy}><Copy size={15} /></IconButton>
        <IconButton kind="bare" label="Delete" onClick={remove}><Trash2 size={15} /></IconButton>
        {t.origin?.url && <Button busy={busy} onClick={onCheck}><RefreshCw size={15} />Check for changes</Button>}
      </div>
      <Troubles about={`tool:${id}`} />
      {checked && <News doc={doc} id={id} t={t} c={checked} forget={forget} />}
      <Field label="What it does, and when to use it" hint={<>The agent reads this to decide. {users.length > 0 ? <>Used by {users.map((a) => doc.agents![a].name).join(", ")}.</> : "No agent may use it yet: allow it on the agent's page."}{from && <> Made from <span class="wordwrap">{from}</span>.</>}</>}><Text rows={3} value={t.about ?? ""} onChange={(v) => set("about", v)} placeholder="Looks up free seats of a show. Use it before promising any." /></Field>

      <section class="part stack">
        <h2>What it needs to be told</h2>
        {kind === "email" ? <p class="dim">Subject and text{t.to ? "" : ", and the address"}. The agent writes them.</p> : <Inputs value={t.schema ?? EMPTY} onChange={(v) => set("schema", v)} />}
        {kind !== "email" && <Field label="Always the same" hint="Inputs that you fill in yourself. The agent neither sees nor chooses them, so they are the place for limits and for who the visitor is."><Assign items={t.fixed ?? []} onChange={(v) => set("fixed", v)} placeholder="{{contact.email}}" /></Field>}
      </section>

      {kind === "http" && <Request t={t} set={set} />}
      {kind === "code" && <section class="part stack"><h2>Code</h2><Field hint={<><code>input</code> holds what it was told, <code>vars</code> the variables, and <code>secret</code> your keys. What it returns is the result. It can't reach the network or files.</>}><CodeBox value={t.code ?? ""} onChange={(v) => set("code", v)} /></Field></section>}
      {kind === "mcp" && <section class="part stack"><h2>Where it is</h2><div class="two"><Field label="MCP server"><ConnectionPick kind="mcp" value={t.server ?? ""} onChange={(v) => set("server", v)} /></Field><Field label="Its name there"><Text value={t.tool ?? ""} onChange={(v) => set("tool", v.trim())} /></Field></div></section>}
      {kind === "email" && <section class="part stack"><h2>Who gets it</h2><Field hint="Empty lets the agent choose the address, such as the visitor's. Set it, and it always writes to the same people."><Template value={t.to ?? ""} onChange={(v) => set("to", v)} placeholder="bookings@example.org" /></Field></section>}

      {kind !== "email" && <section class="part stack">
        <h2>What comes back</h2>
        <Field label="Show the agent" hint={<>An expression on <code>response</code>, such as <code>{"map(response.items, {name: it.name, price: it.price})"}</code>. Empty shows everything. Less is better: the agent reads faster and mistakes less.</>}><Expression value={t.read ?? ""} onChange={(v) => set("read", v)} placeholder="response" /></Field>
        <Field label="It went wrong when" hint={<>For services that answer “200 OK” with an error inside. The text is what the agent hears: <code>{'if(response.ok, "", response.error)'}</code></>}><Expression value={t.error ?? ""} onChange={(v) => set("error", v)} /></Field>
        <div class="two"><Field label="Letters at most"><Num value={t.limit ?? 6000} min={100} max={200000} step={500} onChange={(v) => set("limit", v)} /></Field><Field label="Give up after (seconds)"><Num value={t.timeout ?? 15} min={1} max={600} onChange={(v) => set("timeout", v)} /></Field></div>
      </section>}

      <TryIt doc={doc} t={t} onTried={setTried} />
    </main>
  );
}

const TYPES: [string, string][] = [["string", "Text"], ["number", "Number"], ["integer", "Whole number"], ["boolean", "Yes or no"], ["array", "List"], ["object", "Object"]];

/** The inputs of a tool. What this form can't show stays as it is, and can be changed as JSON. */
function Inputs({ value, onChange }: { value: any; onChange: (v: any) => void }) {
  const [raw, setRaw] = useState(false);
  const rules = Object.entries<any>(value?.properties ?? {});
  const needed: string[] = value?.required ?? [];
  const write = (list: [string, any][], must: string[]) => { const { required: _, ...rest } = value ?? {}; onChange({ type: "object", ...rest, properties: Object.fromEntries(list), ...(must.length ? { required: must } : {}) }); };
  const rows = rules.map(([name, rule], i) => ({ id: String(i), name, rule, needed: needed.includes(name) }));
  if (raw) return <Field label="Inputs, as JSON Schema" aside={<button type="button" class="linkish" onClick={() => setRaw(false)}>Form</button>}><Json rows={16} value={value ?? EMPTY} onChange={(v) => onChange(v ?? EMPTY)} /></Field>;
  return (
    <Field label="Inputs" aside={<button type="button" class="linkish" onClick={() => setRaw(true)}>JSON Schema</button>} hint="The agent fills these in. Say what each one means, in which form, and with an example where that helps.">
      <Rows<any> items={rows} blank={() => ({ name: `input${rows.length + 1}`, rule: { type: "string", description: "" }, needed: false })} add="Add an input"
        onChange={(list) => write(list.map((r: any) => [r.name, r.rule]), list.filter((r: any) => r.needed).map((r: any) => r.name))}>
        {(r, change) => {
          const kind = Array.isArray(r.rule?.type) ? r.rule.type.find((x: string) => x !== "null") : r.rule?.type;
          const rule = (part: any) => change({ rule: { ...r.rule, ...part } });
          return <>
            <div class="row"><Text value={r.name} onChange={(name) => change({ name: name.trim() })} placeholder="day" aria-label="Name" /><div style="width:136px;flex:none"><Select aria-label="Kind" value={kind ?? ""} options={kind ? TYPES : [["", "Anything"], ...TYPES]} onChange={(type) => rule({ type, ...(type === "array" && !r.rule?.items ? { items: { type: "string" } } : {}) })} /></div></div>
            <Text value={r.rule?.description ?? ""} onChange={(description) => rule({ description })} placeholder="The day of the visit, as YYYY-MM-DD" aria-label="What it means" />
            {(kind === "string" || r.rule?.enum) && <Choices value={(r.rule?.enum ?? []).map(String)} onChange={(e) => { const { enum: _, ...rest } = r.rule ?? {}; change({ rule: e.length ? { ...rest, enum: e } : rest }); }} placeholder="Only these values (optional): adult, child" />}
            <Toggle label="Has to be there" value={r.needed} onChange={(n) => change({ needed: n })} />
          </>;
        }}
      </Rows>
    </Field>
  );
}

function Heads({ value, onChange, name = "Name", add }: { value: Header[]; onChange: (v: Header[]) => void; name?: string; add: string }) {
  return <Rows<Header> items={value} blank={() => ({ name: "", value: "" })} add={add} onChange={onChange}>{(h, put) => <div class="two tight"><Text value={h.name} onChange={(n) => put({ name: n })} placeholder={name} aria-label="Name" /><Value secret value={h.value} onChange={(v) => put({ value: v })} placeholder="=input.day" /></div>}</Rows>;
}

function Request({ t, set }: { t: Tool; set: (key: string, v: unknown) => void }) {
  return (
    <section class="part stack">
      <h2>Request</h2>
      <Field label="Address" hint={<>Inputs go in as <code>{"{{input.day}}"}</code>, and keys as <code>{"{{secret.name}}"}</code>.</>}>
        <div class="row"><div style="width:104px;flex:none"><Select aria-label="Method" value={t.method ?? "GET"} options={["GET", "POST", "PUT", "PATCH", "DELETE"].map((m): [string, string] => [m, m])} onChange={(v) => set("method", v)} /></div><div class="grow"><Template secret value={t.url ?? ""} onChange={(v) => set("url", v)} placeholder="https://api.example.org/v1/shows/{{input.id}}" /></div></div>
      </Field>
      <Field label="Added to the address" hint="Parts that come out empty are left away."><Heads value={t.query ?? []} onChange={(v) => set("query", v)} add="Add a part" name="day" /></Field>
      <Field label="Headers"><Heads value={t.headers ?? []} onChange={(v) => set("headers", v)} add="Add a header" name="Authorization" /></Field>
      {(t.method ?? "GET") !== "GET" && <>
        <Field label="Body" hint={<>JSON. <code>"=input.people"</code> keeps a value's kind, <code>{'"{{input.name}}"'}</code> makes a text. Fields that come out empty are left away.</>}><Json rows={8} value={t.body} onChange={(v) => set("body", v ?? undefined)} placeholder={'{\n  "day": "=input.day",\n  "people": "=input.people"\n}'} /></Field>
        <Field label="Sent as"><Select value={t.encode ?? "json"} options={[["json", "JSON"], ["form", "A web form"]]} onChange={(v) => set("encode", v)} /></Field>
      </>}
    </section>
  );
}

const shorten = (text: string, most: number) => (text.length > most ? `${text.slice(0, most).trimEnd()}…` : text);

const example = (rule: any): unknown => rule?.enum?.[0] ?? rule?.default ?? { number: 1, integer: 1, boolean: true, array: [], object: {} }[(Array.isArray(rule?.type) ? rule.type[0] : rule?.type) as string] ?? "";

/** Uses the tool once, as it stands in the form. */
function TryIt({ doc, t, onTried }: { doc: Bot; t: Tool; onTried: (x: { input: Record<string, unknown>; result: any }) => void }) {
  const names = Object.entries<any>(t.kind === "email" ? { ...(t.to ? {} : { to: {} }), subject: {}, text: {} } : t.schema?.properties ?? {});
  const [input, setInput] = useState<Record<string, any>>({});
  const [raw, setRaw] = useState(false);
  const [r, setResult] = useState<any>();
  const [busy, setBusy] = useState(false);
  const needed: string[] = t.schema?.required ?? [];
  const run = async () => {
    setBusy(true);
    const full = Object.fromEntries(Object.entries(input).filter(([, v]) => v !== "" && v !== undefined));
    const result = await attempt(post(`/api/bots/${doc.id}/tools/try`, { tool: t, input: full }));
    setResult(result);
    onTried({ input: full, result });
    setBusy(false);
  };
  const put = (name: string, v: unknown) => setInput({ ...input, [name]: v });
  return (
    <section class="part stack">
      <h2>Try it</h2>
      <p class="dim">This really calls the service, with what you fill in here.</p>
      {raw ? <Json rows={8} value={input} onChange={(v) => setInput(v ?? {})} /> : names.map(([name, rule]) => (
        <Field key={name} label={<>{name}{needed.includes(name) && <span class="err"> *</span>}</>} hint={rule?.description?.slice(0, 200)}>
          {rule?.enum ? <Select value={String(input[name] ?? "")} options={[["", ""], ...rule.enum.map((e: any): [string, string] => [String(e), String(e)])]} onChange={(v) => put(name, v)} />
            : rule?.type === "boolean" ? <Select value={String(input[name] ?? "")} options={[["", ""], ["true", "Yes"], ["false", "No"]]} onChange={(v) => put(name, v === "" ? "" : v === "true")} />
            : ["array", "object"].includes(rule?.type) ? <Json rows={3} value={input[name]} onChange={(v) => put(name, v ?? "")} placeholder={JSON.stringify(example(rule))} />
            : <Text value={String(input[name] ?? "")} onChange={(v) => put(name, v)} rows={name === "text" ? 3 : undefined} />}
        </Field>
      ))}
      <div class="row wrap"><Button kind="go" busy={busy} onClick={run}><Play size={15} />Use it once</Button>{names.length > 0 && <Button kind="bare" onClick={() => setRaw(!raw)}>{raw ? "Form" : "As JSON"}</Button>}</div>
      {r && <div class="stack">
        <p class={`note small ${r.ok ? "green" : "red"}`}>{r.ok ? "It worked" : "It failed"}{r.status ? `, status ${r.status}` : ""}, {took(r.ms)}.</p>
        <Field label="What the agent sees"><Show value={r.seen} /></Field>
        <Field label="What was asked"><pre class="shown">{r.asked}</pre></Field>
        <Field label="What came back"><Show value={r.got} /></Field>
      </div>}
    </section>
  );
}

/** What the service says about this tool today, next to what the bot has. */
function News({ doc, id, t, c, forget }: { doc: Bot; id: string; t: Tool; c: Checked; forget: () => void }) {
  if (c.problem) return <p class="note red">Its description can't be read now: {c.problem}</p>;
  if (c.gone) return <p class="note red">The service doesn't offer this any more. The tool may still work for a while. Look for what replaced it under “Add tools”.</p>;
  if (!c.changes) return null;
  if (!c.changes.length) return <p class="note green">It is still the same as the service describes it.</p>;
  const clashes = c.changes.filter((x) => x.clash);
  const take = (all: boolean) => {
    // Everything the author hasn't touched follows by itself; the rest only when they say so.
    const next: any = { ...c.tool };
    if (all) for (const x of clashes) next[x.field] = x.now;
    bot.change({ path: ["tools", id], value: { ...next, name: t.name, order: t.order } });
    forget();
    toast("Taken over. Try it once before you publish.");
  };
  return (
    <section class="needs stack">
      <h3>The service has changed</h3>
      <ul class="plain">{c.changes.map((x, i) => <li key={i}>{x.text}{x.clash && <> <span class="tag amber">You changed this as well</span></>}</li>)}</ul>
      {clashes.map((x) => <details key={x.field}><summary>{x.text} Compare</summary><div class="two" style="padding-top:8px"><Field label="Yours"><Show value={x.mine} /></Field><Field label="Theirs now"><Show value={x.now} /></Field></div></details>)}
      <div class="row wrap"><Button kind="go" onClick={() => take(false)}>{clashes.length ? "Take the changes, keep what is mine" : "Take the changes"}</Button>{clashes.length > 0 && <Button onClick={() => take(true)}>Take theirs everywhere</Button>}</div>
      {Object.values(doc.agents ?? {}).some((a) => a.uses?.some((u) => u.id === `tool:${id}`)) && <p class="dim small">Agents use the new form from their next message on. The published bot changes when you publish.</p>}
    </section>
  );
}

