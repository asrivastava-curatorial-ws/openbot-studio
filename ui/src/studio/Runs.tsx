// Work that starts by itself, and everything that has been run.
import { ArrowLeft, Clock, FileUp, FolderOpen, Globe, ListChecks, Mail, MessageSquareOff, Play, Plus, RotateCcw, Rss, Square, Table2, TextCursorInput, Trash2, TriangleAlert, X, RefreshCw } from "lucide-preact";
import { useEffect, useState } from "preact/hooks";
import { bot } from "../lib/doc";
import { get, post } from "../lib/net";
import type { Bot, Routine, Run } from "../lib/types";
import { ago, attempt, Button, confirm, CopyText, count, Dialog, Field, IconButton, mb, menuUnder, Num, pickFile, Select, Snippet, Text, toast, Toggle, uid, useLoad, useSettled } from "../lib/ui";
import { agentIds, troubled, Troubles } from "./Agents";
import { Decide } from "./Decide";
import { ConnectionPick, Json, LanguageTabs, Template, Value, Words } from "./fields";
import { flowIds, flowName } from "./nodes";
import { Show, Steps, took } from "./Passing";
import { flow, go, known, MAIN, passed, saveText, tables } from "./state";
import { More } from "./Steps";
import { readCsv } from "./wording";

const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const WHENS: [string, string, any][] = [
  ["time", "At a time of day", Clock], ["every", "Every so many minutes", Clock], ["cron", "By a cron rule", Clock], ["form", "When someone fills in a web form", TextCursorInput], ["call", "When another program calls (webhook)", Globe], ["mail", "When an email arrives", Mail],
  ["row", "When a table changes", Table2], ["feed", "When a feed has something new", Rss], ["folder", "When a file appears in a folder", FolderOpen], ["ended", "When a conversation is over", MessageSquareOff], ["failed", "When another run has failed", TriangleAlert],
];
const iconOf = (when?: string) => WHENS.find((w) => w[0] === when)?.[2] ?? Clock;

export const routineIds = (doc: Bot) => Object.entries(doc.routines ?? {}).sort((a, b) => (a[1].order ?? 0) - (b[1].order ?? 0) || a[1].name.localeCompare(b[1].name)).map((x) => x[0]);

const clock = (unix: number) => new Date(unix * 1000).toLocaleString(undefined, { weekday: "short", day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });

/** When a routine starts, in a few words. */
export function whenText(r: Routine): string {
  const days = r.days?.length && r.days.length < 7 ? r.days.join() === "0,1,2,3,4" ? "on weekdays" : `on ${r.days.map((d) => DAYS[d]).join(", ")}` : "every day";
  switch (r.when ?? "time") {
    case "time": return `At ${r.at ?? "09:00"} ${days}`;
    case "every": return `Every ${count(r.every ?? 60, "minute")}`;
    case "cron": return `By the rule ${r.cron ?? "0 9 * * 1-5"}`;
    case "feed": return `New in ${(r.source ?? "").replace(/^https?:\/\//, "") || "a feed"}`;
    case "folder": return `New file in ${r.source || "a folder"}`;
    case "row": return `Change in ${tables.value.find((t) => t.id === r.table)?.name ?? "a table"}`;
    default: return WHENS.find((w) => w[0] === r.when)?.[1] ?? "";
  }
}

const STATE: Record<string, [string, string]> = { waiting: ["Waiting", "amber"], running: ["Running", "blue"], deciding: ["Needs a decision", "amber"], done: ["Done", "green"], failed: ["Failed", "red"], stopped: ["Stopped", ""] };
const BY: Record<string, string> = { time: "the clock", every: "the clock", cron: "the clock", call: "another program", form: "a web form", mail: "an email", row: "a table", feed: "a feed", folder: "a file", ended: "a conversation", failed: "a failed run", api: "the API", mcp: "a model (MCP)", test: "you, trying it" };

const nameOf = (doc: Bot, r: Run) => doc.routines?.[r.routine]?.name || (r.agent ? doc.agents?.[r.agent]?.name || "An agent" : flowName(doc, r.flow));

/** Follows what the server says about runs of this bot, and whether it is published. */
function useRuns(on: () => void, deps: unknown[]) {
  useEffect(() => {
    let timer = 0;
    const f = (m: any) => { if (m.t === "bots" || (m.t === "run" && m.bot === bot.id)) { clearTimeout(timer); timer = window.setTimeout(on, 200); } };
    bot.heard.add(f);
    return () => { bot.heard.delete(f); clearTimeout(timer); };
  }, deps);
}

export function Runs({ doc, id }: { doc: Bot; id?: string }) {
  const all = routineIds(doc);
  const [making, make] = useState(false);
  const add = (r: Partial<Routine>) => {
    const k = `r${uid()}`;
    const flows = flowIds(doc).filter((f) => f !== MAIN);
    bot.change({ path: ["routines", k], value: { name: "New automation", on: false, order: all.length, when: "time", at: "09:00", ...(flows.length === 1 ? { flow: flows[0] } : {}), ...r } });
    make(false);
    go(`/bot/${doc.id}/runs/${k}`);
  };
  const run = id && /^[0-9a-f]{32}$/.test(id) ? id : "";
  const routine = id && doc.routines?.[id] ? id : "";
  const many = id === "list";
  return (
    <div class="settings">
      <nav aria-label="Automations">
        <a href={`#/bot/${doc.id}/runs`} class={!routine && !many ? "on" : ""}><ListChecks size={15} /><span class="grow">All runs</span></a>
        <a href={`#/bot/${doc.id}/runs/list`} class={many ? "on" : ""}><Table2 size={15} /><span class="grow">Run over a list</span></a>
        <b class="small dim" style="margin-top:14px">Automations</b>
        {all.map((r) => { const Icon = iconOf(doc.routines![r].when); return <a key={r} href={`#/bot/${doc.id}/runs/${r}`} class={r === routine ? "on" : ""}><Icon size={15} /><span class="clip grow">{doc.routines![r].name}</span>{troubled(`routine:${r}`) ? <i class="flag bad" /> : !doc.routines![r].on && <small>off</small>}</a>; })}
        <button type="button" onClick={() => make(true)}><Plus size={15} />New automation</button>
      </nav>
      {run ? <RunPage key={run} doc={doc} id={run} /> : many ? <Many doc={doc} /> : routine ? <RoutinePage key={routine} doc={doc} id={routine} r={doc.routines![routine]} /> : (
        <main class="page wide">
          <div class="row wrap"><h1 class="grow">Automations and runs</h1><Button kind="go" onClick={() => make(true)}><Plus size={15} />New automation</Button></div>
          {!all.length && <p>An automation is a flow or an agent that works without a visitor: every morning, when an email or a form arrives, when a file or a new row appears, or when another program asks for it. Each run is kept with what every step was given and what came of it.</p>}
          <RunTable doc={doc} />
        </main>
      )}
      {making && <NewRoutine doc={doc} onAdd={add} onClose={() => make(false)} />}
    </div>
  );
}

function NewRoutine({ doc, onAdd, onClose }: { doc: Bot; onAdd: (r: Partial<Routine>) => void; onClose: () => void }) {
  return (
    <Dialog title="What starts it?" onClose={onClose} wide footer={<Button onClick={onClose}>Cancel</Button>}>
      <div class="starts services">
        {WHENS.map(([when, name, Icon]) => <button type="button" key={when} onClick={() => onAdd({ when, name: name.replace(/^When /, "").replace(/^./, (c) => c.toUpperCase()), ...(when === "every" || when === "ended" ? { every: 30 } : {}), ...(when === "row" ? { table: tables.value[0]?.id ?? "", may: ["add"] } : {}), ...(when === "form" ? { open: true, title: { [doc.defaultLanguage]: "" } } : {}) })}><span class="row"><Icon size={16} color="var(--dim)" /><b>{name}</b></span></button>)}
      </div>
    </Dialog>
  );
}

function RoutinePage({ doc, id, r }: { doc: Bot; id: string; r: Routine }) {
  const path = (...p: string[]) => ["routines", id, ...p];
  const set = (key: string, value: unknown) => bot.change({ path: path(key), value });
  const [about, reload] = useLoad<any>(() => bot.settled(() => get(`/api/bots/${doc.id}/routines`)), [id, useSettled(JSON.stringify(r))]);
  const [busy, setBusy] = useState(false);
  useRuns(reload, [id]);
  const mine = about?.[id];
  const when = r.when ?? "time";
  const flows = flowIds(doc).filter((f) => f !== MAIN);
  const inputs = (doc.flows?.[r.flow ?? ""]?.inputs ?? []).filter((i) => i.name.trim());
  const what = r.agent ? `agent:${r.agent}` : r.flow ? `flow:${r.flow}` : "";
  const now = async () => {
    setBusy(true);
    const done = await attempt(bot.settled(() => post(`/api/bots/${doc.id}/run`, { routine: id })));
    setBusy(false);
    if (done) go(`/bot/${doc.id}/runs/${done.run}`);
  };
  const remove = async () => { if (await confirm(`Delete ${r.name}?`, "Its earlier runs stay in the list. Undo brings it back.", "Delete")) { bot.change({ path: ["routines", id], value: undefined }); go(`/bot/${doc.id}/runs`); } };
  const put = (name: string, value: string) => set("values", [...(r.values ?? []).filter((v) => v.var !== name), ...(value ? [{ var: name, value }] : [])]);
  const [places] = useLoad<any>(() => get("/api/places"));
  const base = places?.public ?? places?.lan?.[0] ?? location.origin;
  const url = mine?.path ? `${base}${mine.path}` : "";
  const renew = async () => {
    if (!(await confirm("Make a new address?", "Whoever uses the old one is locked out at once, and needs the new one from you.", "Make a new one"))) return;
    if (await attempt(post(`/api/bots/${doc.id}/address`, { what: id }), "Done. The old address is dead.")) reload();
  };
  const event: Record<string, string> = {
    time: "event.date and event.time", every: "event.date and event.time", cron: "event.date and event.time", call: "event.body, event.query, event.headers and event.method. Parts of the same name as an input go in by themselves", form: "event.lang, and event.by for colleagues. The answers go in by themselves",
    mail: "event.from, event.name, event.subject, event.text and event.files", row: "event.row, such as event.row.name, and event.change (add, change or remove)", feed: "event.items, a list with title, link, text and date, and event.item for the newest", folder: "event.file.path, event.file.name and event.file.size",
    ended: "event.text (all that was said), event.messages, event.vars, event.lang, event.channel, event.started and event.seconds", failed: "event.name, event.error and event.run",
  };
  return (
    <main class="page">
      <div class="row wrap sticky">
        <h1 class="unseen">{r.name}</h1>
        <input class="title big grow" value={r.name} aria-label="Name" maxLength={80} onInput={(e) => set("name", e.currentTarget.value)} />
        <Toggle label="On" value={!!r.on} onChange={(v) => set("on", v)} />
        <IconButton kind="bare" label="Delete" onClick={remove}><Trash2 size={15} /></IconButton>
        <Button kind="go" busy={busy} disabled={!what} onClick={now}><Play size={15} />Run it now</Button>
      </div>
      <Troubles about={`routine:${id}`} />
      {mine?.problem && <p class="note red">When it was last looked at: {mine.problem}</p>}
      <p class="dim">{mine?.live ? <>It is on{mine.next && <>, and starts next {clock(mine.next)}</>}.</> : r.on ? "It starts by itself as soon as the bot is published." : "It is switched off. “Run it now” tries it with what it would get."}{mine?.last && <> Last run: <a href={`#/bot/${doc.id}/runs/${mine.last.run}`}>{ago(mine.last.started)}, {STATE[mine.last.state]?.[0].toLowerCase()}</a>.</>}</p>

      <section class="part stack">
        <h2>Starts</h2>
        <Field><Select aria-label="Starts" value={when} options={WHENS.map((w): [string, string] => [w[0], w[1]])} onChange={(v) => set("when", v)} /></Field>
        {when === "time" && <div class="row wrap"><input class="input" style="width:120px" type="time" aria-label="Time" value={r.at ?? "09:00"} onInput={(e) => set("at", e.currentTarget.value)} />{DAYS.map((d, i) => { const on = !r.days?.length || r.days.includes(i); return <button type="button" key={d} class={`btn ${on ? "on" : ""}`} aria-pressed={on} onClick={() => { const now = r.days?.length ? r.days : [0, 1, 2, 3, 4, 5, 6]; const next = on ? now.filter((x) => x !== i) : [...now, i].sort(); set("days", next.length === 7 ? [] : next.length ? next : now); }}>{d}</button>; })}</div>}
        {when === "every" && <div class="row"><div style="width:110px"><Num value={r.every ?? 60} min={1} max={100000} onChange={(v) => set("every", v)} /></div><span class="dim">minutes</span></div>}
        {when === "cron" && <Field hint="Minute, hour, day of the month, month, day of the week. 0 9 * * 1-5 is 9:00 on weekdays, and */15 * * * * is every quarter of an hour."><div class="row"><Text value={r.cron ?? ""} onChange={(v) => set("cron", v)} placeholder="0 9 * * 1-5" aria-label="Rule" /><Button onClick={(e) => menuUnder(e.currentTarget, ([["Every quarter of an hour", "*/15 * * * *"], ["On the hour, 9 to 17, on weekdays", "0 9-17 * * 1-5"], ["Mondays at 8:00", "0 8 * * 1"], ["On the first of the month at 7:00", "0 7 1 * *"], ["Every day at 18:30", "30 18 * * *"]] as const).map(([label, v]) => ({ label, run: () => set("cron", v) })))}>Examples</Button></div></Field>}
        {["time", "every", "cron"].includes(when) && <>
          {mine?.soon?.length > 0 && <p class="dim small">Next times: {mine.soon.map(clock).join("; ")}. By the bot's own time zone, set under “About this bot”.</p>}
          {when !== "every" && <Toggle label="Make up for it when OpenBot wasn't running" hint="It then starts as soon as OpenBot is back." value={!!r.late} onChange={(v) => set("late", v)} />}
        </>}
        {when === "mail" && <><Field label="Mailbox"><ConnectionPick kind="mailbox" value={r.source ?? ""} onChange={(v) => set("source", v)} /></Field><Field label="Only emails with" hint="Optional. Words or senders with commas between them. Emails that are there already are left alone."><Text value={r.only ?? ""} onChange={(v) => set("only", v)} placeholder="booking, @school.example" /></Field></>}
        {when === "feed" && <><Field label="Address" hint="RSS or Atom. What is in it already is left alone."><Text value={r.source ?? ""} onChange={(v) => set("source", v.trim())} placeholder="https://www.isro.gov.in/feed.xml" /></Field><Field label="Only entries with" hint="Optional. Words with commas between them."><Text value={r.only ?? ""} onChange={(v) => set("only", v)} placeholder="launch, mission" /></Field></>}
        {when === "folder" && <><Field label="Folder" hint="On the computer that runs OpenBot. An owner has to allow it under Settings, Safety."><Text value={r.source ?? ""} onChange={(v) => set("source", v)} placeholder="/home/museum/inbox" /></Field><Field label="Only names like" hint="Optional."><Text value={r.only ?? ""} onChange={(v) => set("only", v)} placeholder="*.pdf, *.csv" /></Field></>}
        {when === "ended" && <Field label="Counts as over after a pause of" hint="People rarely say goodbye. It is over at once when the flow comes to its end, a caller hangs up, or someone walks away from a kiosk. If they go on later, what they say then is passed on by itself. 0 waits for a real end."><div class="row"><div style="width:110px"><Num value={r.every ?? 60} min={0} max={10000} onChange={(v) => set("every", v)} /></div><span class="dim">minutes</span></div></Field>}
        {["mail", "feed", "folder"].includes(when) && <Field label="Looks every"><div class="row"><div style="width:110px"><Num value={r.every ?? 60} min={1} max={10000} onChange={(v) => set("every", v)} /></div><span class="dim">minutes</span></div></Field>}
        {when === "row" && <><Field label="Table"><Select value={r.table ?? ""} options={tables.value.map((t): [string, string] => [t.id, t.name])} onChange={(v) => set("table", v)} /></Field><div class="picks">{([["add", "A row is added"], ["change", "A row is changed"], ["remove", "A row is removed"]] as const).map(([m, n]) => <button type="button" key={m} class={`btn ${r.may?.includes(m) ? "on" : ""}`} aria-pressed={!!r.may?.includes(m)} onClick={() => set("may", r.may?.includes(m) ? r.may.filter((x) => x !== m) : [...(r.may ?? []), m])}>{n}</button>)}</div></>}
        {when === "call" && <>
          <Toggle label="Whoever knows the address may call it" hint="For services that can't send a key. The address then has a secret part. Off: callers need an API key from Settings." value={!!r.open} onChange={(v) => set("open", v)} />
          <Toggle label="The caller waits for the result" hint="It gets the flow's result, or what an “Answer the caller” step says. Off: it only hears that the call has arrived." value={r.reply !== false} onChange={(v) => set("reply", v)} />
          {url && <Snippet text={`curl -X POST ${url} \\\n${r.open ? "" : "  -H \"Authorization: Bearer YOUR_API_KEY\" \\\n"}  -H "Content-Type: application/json" \\\n  -d '${JSON.stringify(Object.fromEntries(inputs.map((i) => [i.name, i.kind === "number" ? 1 : i.about || "…"])))}'`} />}
          {r.open && <div><Button onClick={renew}><RefreshCw size={14} />Make a new address</Button></div>}
          {!mine?.live && <p class="dim small">The address works once the bot is published with this automation switched on.</p>}
        </>}
        {when === "form" && <>
          <LanguageTabs doc={doc} part={{ a: r.title, b: r.text, c: r.button, d: r.done }} />
          <Field label="Title"><Words rows={1} path={path("title")} value={r.title} placeholder={r.name} /></Field>
          <Field label="Text above the questions" hint="Optional. Markdown works here."><Words rows={3} path={path("text")} value={r.text} placeholder="Tell us when you would like to come. We answer within two days." /></Field>
          <div class="two"><Field label="On the button"><Words rows={1} path={path("button")} value={r.button} placeholder="Send" /></Field><Field label="Says afterwards" hint={<>Such as <code>{"Thank you, {{name}}!"}</code></>}><Words rows={2} path={path("done")} value={r.done} /></Field></div>
          <Toggle label="Anyone may fill it in" hint="Off: only colleagues who are signed in." value={!!r.open} onChange={(v) => set("open", v)} />
          <Toggle label="Show the result" hint="The page waits until the flow has finished, and shows what it found or made." value={r.reply !== false} onChange={(v) => set("reply", v)} />
          <p class="dim small">The questions are what the flow “needs to know”{r.flow ? <>: {inputs.length ? inputs.map((i) => i.name).join(", ") : "nothing yet"}. <button type="button" class="linkish" onClick={() => { flow.value = r.flow!; go(`/bot/${doc.id}/flow`); }}>Open the flow</button> to change them under its name, “Name and details”.</> : ". Choose the flow below."}</p>
          {url && <div class="row"><pre class="code grow">{url}</pre><CopyText text={url} />{mine.live && <a class="btn" href={url} target="_blank">Open</a>}</div>}
          {!mine?.live && <p class="dim small">The page is there once the bot is published with this automation switched on.</p>}
        </>}
      </section>

      <section class="part stack">
        <h2>Does</h2>
        <Field><Select aria-label="Does" value={what} options={[...flows.map((f): [string, string] => [`flow:${f}`, `Flow: ${flowName(doc, f)}`]), ...agentIds(doc).map((a): [string, string] => [`agent:${a}`, `Agent: ${doc.agents![a].name}`])]} onChange={(v) => { const [k, x] = [v.split(":")[0], v.slice(v.indexOf(":") + 1)]; bot.change({ path: path("flow"), value: k === "flow" ? x : "" }, { path: path("agent"), value: k === "agent" ? x : "" }); }} /></Field>
        {!flows.length && !agentIds(doc).length && <p class="note small">Add a flow for it first, with the flow list at the top left of the canvas, or make an agent.</p>}
        {what && <div class="row wrap">{r.flow ? <Button onClick={() => { flow.value = r.flow!; go(`/bot/${doc.id}/flow`); }}>Open the flow</Button> : <Button onClick={() => go(`/bot/${doc.id}/agents/${r.agent}`)}>Open the agent</Button>}</div>}
        {r.agent && <Field label="Its task" hint={<>Can use {event[when]}.</>}><Template rows={4} value={r.task ?? ""} onChange={(v) => set("task", v)} placeholder={when === "mail" ? "Read this email and draft an answer:\n{{event.subject}}\n{{event.text}}" : "Look through yesterday's feedback and write a short summary for the team."} /></Field>}
        {r.flow && inputs.length > 0 && when !== "form" && <Field label="Is told" hint={<>Can use {event[when]}.</>}>{inputs.map((i) => <Field key={i.name} label={i.name} hint={i.about}><Value value={(r.values ?? []).find((v) => v.var === i.name)?.value ?? ""} onChange={(v) => put(i.name, v)} placeholder={{ mail: "{{event.text}}", row: `{{event.row.${i.name}}}`, folder: "{{event.file.path}}", feed: "=event.items" }[when] ?? ""} /></Field>)}</Field>}
        {r.flow && !inputs.length && <p class="dim small">The flow can use {event[when]}.</p>}
      </section>

      <section class="part stack">
        <h2>Afterwards</h2>
        <Field label="Send the result to" hint="Optional. One or more addresses. They also hear of it when a run fails."><Text value={r.mail ?? ""} onChange={(v) => set("mail", v)} placeholder="team@example.org" /></Field>
        <More><Field label="Example to try it with" hint="What “Run it now” gives it as event. Empty takes the newest row, file or entry, or makes something up. A run's own page can put its event here."><Json rows={6} value={r.sample} onChange={(v) => set("sample", v ?? undefined)} placeholder={'{ "body": { "text": "The lift is broken" } }'} /></Field>
          <Field label="How many may run at the same time" hint="More of them wait for their turn."><Num value={r.atOnce ?? 1} min={1} max={50} onChange={(v) => set("atOnce", v)} /></Field></More>
      </section>

      <section class="part stack"><h2>Its runs</h2><RunTable doc={doc} routine={id} /></section>
    </main>
  );
}

function RunTable({ doc, routine }: { doc: Bot; routine?: string }) {
  const [state, setState] = useState("");
  const [most, setMost] = useState(50);
  const [list, reload] = useLoad<Run[]>(() => get(`/api/bots/${doc.id}/runs?count=${most}&state=${state}${routine ? `&routine=${routine}` : ""}`), [state, routine, most]);
  useRuns(reload, [state, routine, most]);
  if (!list) return null;
  return (
    <>
      <div class="row wrap"><div style="width:190px"><Select aria-label="Which" value={state} options={[["", "All runs"], ...Object.entries(STATE).map(([k, v]): [string, string] => [k, v[0]])]} onChange={setState} /></div></div>
      {list.length ? (
        <div class="gridbox"><table class="grid plain">
          <thead><tr><th>Started</th>{!routine && <th>What</th>}<th>By</th><th>State</th><th>Took</th><th>Tokens</th></tr></thead>
          <tbody>{list.map((r) => (
            <tr key={r.run} class="opens" onClick={() => go(`/bot/${doc.id}/runs/${r.run}`)}>
              <td><a href={`#/bot/${doc.id}/runs/${r.run}`}>{new Date(r.started * 1000).toLocaleString(undefined, { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit", second: "2-digit" })}</a></td>
              {!routine && <td class="clip">{nameOf(doc, r)}{r.draft && <span class="dim"> (draft)</span>}</td>}
              <td class="dim">{BY[r.by] ?? r.by}</td>
              <td><span class={`tag ${STATE[r.state]?.[1] ?? ""}`}>{STATE[r.state]?.[0] ?? r.state}</span> {r.error && <span class="dim small">{r.error.slice(0, 80)}</span>}</td>
              <td class="dim num">{r.ended ? took(r.ms) : ""}</td>
              <td class="dim num">{r.tokens[0] + r.tokens[1] || ""}</td>
            </tr>
          ))}</tbody>
        </table></div>
      ) : <p class="dim">{state ? "None of them." : "Nothing has been run yet."}</p>}
      {list.length >= most && <button type="button" class="linkish" onClick={() => setMost(most + 200)}>Show older ones</button>}
    </>
  );
}

function RunPage({ doc, id }: { doc: Bot; id: string }) {
  const [r, reload, error] = useLoad<Run & { asks?: any }>(async () => {
    const run = await get(`/api/bots/${doc.id}/runs/${id}`);
    const asks = run.state === "deciding" ? (await get(`/api/conversations/${id}`).catch(() => null))?.asks : null;
    return { ...run, asks };
  }, [id]);
  useRuns(reload, [id]);
  // A long step says nothing while it is at work.
  useEffect(() => { if (r?.state !== "running" && r?.state !== "waiting") return; const t = setInterval(reload, 1500); return () => clearInterval(t); }, [r?.state]);
  if (error) return <main class="page"><p>{error}</p><p><a href={`#/bot/${doc.id}/runs`}>All runs</a></p></main>;
  if (!r) return <main class="page" />;
  const going = ["running", "waiting", "deciding"].includes(r.state);
  const again = async () => { const n = await attempt(bot.settled(() => post(`/api/bots/${doc.id}/run`, { again: id }))); if (n) go(`/bot/${doc.id}/runs/${n.run}`); };
  const event = r.input?.event;
  const given = Object.keys(r.input?.values ?? {}).length ? r.input.values : undefined;
  return (
    <main class="page">
      <a href={`#/bot/${doc.id}/runs${r.routine && doc.routines?.[r.routine] ? `/${r.routine}` : ""}`} class="row"><ArrowLeft size={14} />{r.routine && doc.routines?.[r.routine] ? doc.routines[r.routine].name : "All runs"}</a>
      <div class="row wrap">
        <h1 class="grow">{nameOf(doc, r)}</h1>
        <span class={`tag ${STATE[r.state]?.[1] ?? ""}`}>{STATE[r.state]?.[0] ?? r.state}</span>
        {going && <Button onClick={async () => { if (await attempt(post(`/api/bots/${doc.id}/runs/${id}/stop`), "Stopped.")) reload(); }}><Square size={14} />Stop</Button>}
        {!r.inputSize && <Button onClick={again}><RotateCcw size={15} />Run again</Button>}
      </div>
      <p class="dim">{clock(r.started)}, started by {BY[r.by] ?? r.by}{r.ended > 0 && `, took ${took(r.ms)}`}{r.tokens[0] + r.tokens[1] > 0 && `, ${r.tokens[0]} + ${r.tokens[1]} tokens`}{r.draft && ", with the draft"}.</p>
      {r.error && <p class="note red">{r.error}</p>}
      {r.asks && <Decide key={JSON.stringify(r.asks)} id={id} asks={r.asks} onDone={reload} />}
      {r.output !== null && r.output !== undefined && <Field label="Result"><Show value={r.output} /></Field>}
      {!!r.outputSize && <p class="note">The result has {mb(r.outputSize)}, which is too much to keep here. Let the flow write it into a file or a table.</p>}
      {!!r.inputSize && <p class="note">It was given {mb(r.inputSize)}, which is too much to keep.</p>}
      {(event || given) && <details><summary class="dim">What it was given</summary><div class="stack tight" style="padding-top:10px"><Show value={given && event ? { event, ...given } : given ?? event} />
        {event && r.routine && doc.routines?.[r.routine] && <div><Button onClick={() => { bot.change({ path: ["routines", r.routine, "sample"], value: event }); toast("Kept. “Run it now” uses it from now on."); }}>Try it with this from now on</Button></div>}</div></details>}
      <section class="part stack">
        <h2>Step by step</h2>
        {r.steps?.length ? <Steps doc={doc} steps={r.steps} onPick={() => go(`/bot/${doc.id}/flow`)} /> : <p class="dim">{r.state === "waiting" ? "It waits for its turn, for a time, or for another program." : "Nothing yet."}</p>}
      </section>
    </main>
  );
}

// ---- A flow over many rows ------------------------------------------------------------------------------

function Many({ doc }: { doc: Bot }) {
  const flows = flowIds(doc).filter((f) => f !== MAIN);
  const [f, setFlow] = useState(flows[0] ?? "");
  const [csv, setCsv] = useState("");
  const [table, setTable] = useState("");
  const [names, setNames] = useState<Record<string, string>>({});
  const [atOnce, setAtOnce] = useState(4);
  const [busy, setBusy] = useState(false);
  const [r, setResult] = useState<{ rows: any[]; csv: string; failed: number; tokens: [number, number] }>();
  const head = table ? tables.value.find((t) => t.id === table)?.columns.map((c) => c.name) ?? [] : csv.trim() ? (readCsv(csv.split("\n").slice(0, 2).join("\n"))[0] ?? []) : [];
  const inputs = (doc.flows?.[f]?.inputs ?? []).filter((i) => i.name.trim());
  const bring = async () => { const [file] = await pickFile(".csv,.tsv,text/csv"); if (file) { setCsv(await file.text()); setTable(""); } };
  const run = async () => {
    setBusy(true);
    const map = Object.fromEntries(inputs.map((i) => [i.name, names[i.name] ?? (head.includes(i.name) ? "" : "")]).filter(([, c]) => c));
    setResult(await attempt(bot.settled(() => post(`/api/v1/bots/${doc.id}/flows/${f}/many`, { ...(table ? { table } : { csv }), names: map, atOnce, draft: true }))));
    setBusy(false);
  };
  return (
    <main class="page wide">
      <h1>Run over a list</h1>
      <p>Runs one flow for every row of a list, and gives the rows back with what came of each: sorting a hundred letters, translating a list of labels, or checking a flow against many examples at once. The result isn't kept unless you save it.</p>
      {!flows.length ? <p class="note">Add a flow for it first, with the flow list at the top left of the canvas.</p> : <>
        <div class="two"><Field label="Flow" hint={!inputs.length ? "This flow doesn't say what it needs to know, so every row is in event, and its columns are variables." : undefined}><Select value={f} options={flows.map((x): [string, string] => [x, flowName(doc, x)])} onChange={setFlow} /></Field>
          <Field label="At the same time"><Num value={atOnce} min={1} max={32} onChange={setAtOnce} /></Field></div>
        <Field label="Rows"><Select aria-label="Rows" value={table} options={[["", "From a CSV file or a spreadsheet"], ...tables.value.map((t): [string, string] => [t.id, `Table ${t.name}`])]} onChange={setTable} />
          {!table && <><Text rows={7} value={csv} onChange={setCsv} placeholder={"name,text\nAsha,When are you open?\nRavi,The lift is broken!"} aria-label="Rows as CSV" /><div class="row wrap"><Button onClick={bring}><FileUp size={15} />Open a CSV file</Button><span class="dim small">The first line has the names of the columns. Rows copied from a spreadsheet work as well.</span></div></>}</Field>
        {inputs.length > 0 && head.length > 0 && <Field label="Which column goes where">{inputs.map((i) => <div class="pairrow" key={i.name}><span class="key">{i.name}<span class="dim small">{i.about}</span></span><Select aria-label={i.name} value={names[i.name] ?? (head.includes(i.name) ? i.name : "")} options={[["", "nothing"], ...head.map((h): [string, string] => [h, h])]} onChange={(c) => setNames({ ...names, [i.name]: c })} /></div>)}</Field>}
        <div><Button kind="go" busy={busy} disabled={!f || (!table && !csv.trim())} onClick={run}><Play size={15} />Run it</Button></div>
        {r && <section class="part stack">
          <div class="row wrap"><h2 class="grow">{count(r.rows.length, "row")}{r.failed > 0 && `, ${r.failed} failed`}{r.tokens[0] + r.tokens[1] > 0 && `, ${r.tokens[0] + r.tokens[1]} tokens`}</h2><Button onClick={() => saveText("results.csv", r.csv, "text/csv")}>Save as CSV</Button></div>
          <Show value={r.rows} rows={200} />
        </section>}
      </>}
    </main>
  );
}

// ---- Beside the canvas -----------------------------------------------------------------------------------

/** Runs the flow on the canvas by itself, and shows each step's data on it. */
export function RunPanel({ doc, onClose }: { doc: Bot; onClose: () => void }) {
  const f = flow.value;
  const inputs = (doc.flows?.[f]?.inputs ?? []).filter((i) => i.name.trim());
  const starts = routineIds(doc).filter((r) => doc.routines![r].flow === f);
  const [as, setAs] = useState(starts[0] ?? "");
  const [values, setValues] = useState<Record<string, any>>({});
  const [event, setEvent] = useState<any>(null);
  const [id, setId] = useState("");
  const [r, reload] = useLoad<(Run & { asks?: any }) | null>(async () => {
    if (!id) return null;
    const run = await get(`/api/bots/${doc.id}/runs/${id}`);
    return { ...run, asks: run.state === "deciding" ? (await get(`/api/conversations/${id}`).catch(() => null))?.asks : null };
  }, [id]);
  useRuns(() => { if (id) reload(); }, [id]);
  const going = !!id && (!r || ["running", "waiting", "deciding"].includes(r.state));
  useEffect(() => { if (!going) return; const t = setInterval(reload, 700); return () => clearInterval(t); }, [going, id]);
  useEffect(() => {
    if (!r?.steps) return;
    passed.value = r.steps;
    known.value = Object.assign({}, r.input?.values, { event: r.input?.event }, ...r.steps.map((s) => s.sets ?? {}));
  }, [r]);
  useEffect(() => () => { passed.value = []; }, []);
  useEffect(() => { setAs(starts[0] ?? ""); setId(""); passed.value = []; }, [f]);
  const run = async () => {
    const given = Object.fromEntries(Object.entries(values).filter(([, v]) => v !== "" && v !== undefined && v !== null));
    const done = await attempt(bot.settled(() => post(`/api/bots/${doc.id}/run`, as ? { routine: as, values: given, ...(event ? { event } : {}) } : { flow: f, values: given, event })));
    if (done) { passed.value = []; setId(done.run); }
  };
  return (
    <aside class="side test" aria-label="Run this flow">
      <header><h2 class="grow clip">Run “{flowName(doc, f)}”</h2><IconButton kind="bare" label="Close" onClick={onClose}><X size={16} /></IconButton></header>
      <div class="body stack">
        {f === MAIN && <p class="note small">This is the flow that talks with visitors. Use Test for it, and run other flows here.</p>}
        {starts.length > 0 && <Field label="As if"><Select value={as} options={[...starts.map((s): [string, string] => [s, `“${doc.routines![s].name}” had started it`]), ["", "I had started it"]]} onChange={setAs} /></Field>}
        {inputs.map((i) => <Field key={i.name} label={i.name} hint={i.about}>{i.kind === "yesno" ? <Select value={String(values[i.name] ?? "")} options={[["", ""], ["true", "Yes"], ["false", "No"]]} onChange={(v) => setValues({ ...values, [i.name]: v === "" ? "" : v === "true" })} /> : i.kind === "choice" ? <Select value={values[i.name] ?? ""} options={[["", ""], ...(i.options ?? []).map((o): [string, string] => [o, o])]} onChange={(v) => setValues({ ...values, [i.name]: v })} /> : ["list", "any"].includes(i.kind ?? "") ? <Json rows={3} value={values[i.name]} onChange={(v) => setValues({ ...values, [i.name]: v })} placeholder={'[{ "name": "Asha" }]'} /> : <Text value={values[i.name] ?? ""} rows={i.kind === "long" ? 4 : undefined} onChange={(v) => setValues({ ...values, [i.name]: v })} placeholder={i.kind === "date" ? "2027-01-26" : ""} />}</Field>)}
        <details><summary class="dim">What happened (event)</summary><div style="padding-top:10px"><Field hint={as ? "Empty takes an example that suits what starts it: the newest row, file or entry." : "Optional JSON, in the variable event."}><Json rows={5} value={event} onChange={setEvent} placeholder={'{ "row": { "name": "Asha" } }'} /></Field></div></details>
        <div class="row wrap"><Button kind="go" busy={going && r?.state !== "deciding"} disabled={f === MAIN} onClick={run}><Play size={15} />Run</Button>{going && <Button onClick={() => attempt(post(`/api/bots/${doc.id}/runs/${id}/stop`)).then(reload)}><Square size={14} />Stop</Button>}{id && <a class="btn" href={`#/bot/${doc.id}/runs/${id}`}>In full</a>}</div>
        {r && <>
          <p class={`note small ${r.state === "failed" ? "red" : r.state === "done" ? "green" : "amber"}`}>{STATE[r.state]?.[0]}{r.error && `: ${r.error}`}{r.ended > 0 && `, ${took(r.ms)}`}</p>
          {r.asks && <Decide key={JSON.stringify(r.asks)} id={id} asks={r.asks} onDone={reload} />}
          {r.output !== null && r.output !== undefined && <Field label="Result"><Show value={r.output} rows={8} /></Field>}
          {!!r.steps?.length && <Steps doc={doc} steps={r.steps} />}
          <p class="dim small">Choose a step on the canvas to see what went in and out, and to keep its answer as an example while you go on building.</p>
        </>}
      </div>
    </aside>
  );
}
