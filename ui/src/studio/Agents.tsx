// Making agents: a job in plain words, rules, tools, and a place to try them out.
import { ArrowDown, ArrowUp, Copy, Play, Plus, Sparkles, Trash2, Undo2, Wand2 } from "lucide-preact";
import { useState } from "preact/hooks";
import { bot } from "../lib/doc";
import { post } from "../lib/net";
import type { Agent, Bot, Tool, Use } from "../lib/types";
import { attempt, Button, confirm, Dialog, Field, IconButton, menuUnder, Num, Select, Text, toast, Toggle, uid } from "../lib/ui";
import { blankAgent, nearest, STARTERS } from "./starters";
import { ConnectionPick, Labels, LanguageTabs, Lines, Params, Rows, TextList, Words } from "./fields";
import { addNear, inFlow, spare } from "./flowkit";
import { flowIds, flowName, flowOf } from "./nodes";
import { editing, flow, go, hasModel, isOwner, issues, MAIN, selected, tables } from "./state";
import { ModelName, More } from "./Steps";
import { TestPanel } from "./Test";

export const agentIds = (doc: Bot) => Object.entries(doc.agents ?? {}).sort((a, b) => (a[1].order ?? 0) - (b[1].order ?? 0) || a[1].name.localeCompare(b[1].name)).map((x) => x[0]);

/** Problems that are about one agent, tool or automation. */
export const Troubles = ({ about }: { about: string }) => <>{issues.value.filter((i) => i.about === about).map((i) => <p key={i.text} class={`note small ${i.error ? "red" : "amber"}`}>{i.text}</p>)}</>;
export const troubled = (about: string) => issues.value.some((i) => i.about === about && i.error);

export function Agents({ doc, id }: { doc: Bot; id?: string }) {
  const [making, make] = useState(false);
  const [trying, setTrying] = useState(false);
  const all = agentIds(doc);
  const open = id && doc.agents?.[id] ? id : all[0];
  const [offered, offer] = useState<{ agent: string; tools: Offer[] }>();
  const add = (agent: Agent, offers: Offer[] = []) => {
    const a = `a${uid()}`;
    bot.change({ path: ["agents", a], value: { ...blankAgent(all.length), ...agent, order: all.length } });
    make(false);
    go(`/bot/${doc.id}/agents/${a}`);
    if (offers.length) offer({ agent: a, tools: offers });
  };
  return (
    <div class="settings">
      <nav aria-label="Agents">
        {all.map((a) => <a key={a} href={`#/bot/${doc.id}/agents/${a}`} class={a === open ? "on" : ""}><span aria-hidden="true">{doc.agents![a].icon || "🧭"}</span><span class="clip grow">{doc.agents![a].name || "Agent"}</span>{troubled(`agent:${a}`) && <i class="flag bad" title="Has problems" />}</a>)}
        <button type="button" onClick={() => make(true)}><Plus size={15} />New agent</button>
      </nav>
      {open ? <AgentPage key={open} doc={doc} id={open} a={doc.agents![open]} trying={trying} onTry={() => setTrying(!trying)} /> : (
        <main class="page">
          <h1>Agents</h1>
          <p>An agent is a worker with a job. You say in plain words what it has to do, what it must never do, and which tools it may use. It then decides by itself which tool to use next, asks for what is missing, and stops when the job is done.</p>
          {!hasModel.value && <p class="note amber">Agents think with a language model, and none is running yet. You can prepare them now. {isOwner.value && <a href="#/settings/ai">Set up a model</a>}</p>}
          <Starters onPick={(a) => add(a)} />
          <div class="row wrap"><Button kind="go" onClick={() => make(true)}><Wand2 size={15} />Describe one in your own words</Button><Button onClick={() => add(blankAgent(0))}>Start with an empty one</Button></div>
        </main>
      )}
      {open && trying && <TestPanel key={open} doc={doc} agent={open} onClose={() => setTrying(false)} />}
      {making && <NewAgent doc={doc} onAdd={add} onClose={() => make(false)} />}
      {offered && doc.agents?.[offered.agent] && <Offered doc={doc} agent={offered.agent} tools={offered.tools} onClose={() => offer(undefined)} />}
    </div>
  );
}

export interface Offer { service: string; id: string; tool: Tool }

/** Tools the new agent could use, which the bot doesn't have yet. */
function Offered({ doc, agent, tools: all, onClose }: { doc: Bot; agent: string; tools: Offer[]; onClose: () => void }) {
  const [chosen, choose] = useState(all.map((_, i) => i));
  const add = () => {
    const a = doc.agents![agent];
    const made = all.filter((_, i) => chosen.includes(i)).map((o) => ({ id: `t${uid()}`, tool: o.tool }));
    const order = Object.keys(doc.tools ?? {}).length;
    // Whatever writes, sends or costs something is asked about first, until the author says otherwise.
    bot.change(...made.map((m, i) => ({ path: ["tools", m.id], value: { ...m.tool, order: order + i } })), { path: ["agents", agent, "uses"], value: [...(a.uses ?? []), ...made.map((m) => ({ id: `tool:${m.id}`, ask: (m.tool.method ?? "GET") === "GET" ? "" : "visitor" }))] });
    onClose();
    if (made.length) toast("Added. Look under Tools for keys that are still missing.");
  };
  return (
    <Dialog title="Tools for its job" onClose={onClose} footer={<><Button onClick={onClose}>Not now</Button><Button kind="go" disabled={!chosen.length} onClick={add}>Add {chosen.length}</Button></>}>
      <p>For what you described, the agent could use these ready-made tools. They become part of the bot, and you can change everything in them.</p>
      {all.map((o, i) => <Toggle key={i} label={<b>{o.tool.name}</b>} hint={o.tool.about} value={chosen.includes(i)} onChange={(on) => choose(on ? [...chosen, i] : chosen.filter((x) => x !== i))} />)}
    </Dialog>
  );
}

const Starters = ({ onPick }: { onPick: (a: Agent) => void }) => (
  <div class="starts">{STARTERS.map((s) => <button type="button" key={s.id} onClick={() => onPick(structuredClone(s.agent) as Agent)}><b>{s.icon} {s.name}</b><span class="dim small">{s.about}</span></button>)}</div>
);

function NewAgent({ doc, onAdd, onClose }: { doc: Bot; onAdd: (a: Agent, offers?: Offer[]) => void; onClose: () => void }) {
  const [wish, setWish] = useState("");
  const [busy, setBusy] = useState(false);
  const write = async () => {
    setBusy(true);
    const r = await attempt(bot.settled(() => post(`/api/bots/${doc.id}/agents/draft`, { wish })));
    setBusy(false);
    if (r) onAdd(r.agent ?? nearest(wish), r.offers);
  };
  return (
    <Dialog title="New agent" onClose={onClose} wide footer={<><Button onClick={() => onAdd(blankAgent(0))}>Start with an empty one</Button><span class="grow" /><Button onClick={onClose}>Cancel</Button></>}>
      <Field label="What should it do?" hint={hasModel.value ? "The model writes a first version, with rules and with the tools, flows and tables of this bot that fit. You change whatever you like." : "No model is running, so the closest starting point below is taken and your words become its job."}>
        <Text rows={4} value={wish} onChange={setWish} autoFocus placeholder="Take bookings for guided tours: ask for the day, the number of people and the language of the tour, look up which tours have free places, and write the booking down after the visitor has agreed." />
      </Field>
      <div><Button kind="go" busy={busy} disabled={!wish.trim()} onClick={write}><Wand2 size={15} />Write it for me</Button></div>
      <h3>Or start from one of these</h3>
      <Starters onPick={(a) => onAdd(a)} />
    </Dialog>
  );
}

const ICONS = ["🧭", "🛎️", "📅", "🔎", "🗂️", "🧾", "✍️", "🧑‍🏫", "🤖", "🦉", "🐝", "🚀", "🔬", "🎟️", "📚", "🛠️", "💬", "📈", "🌍", "🎨"];

function AgentPage({ doc, id, a, trying, onTry }: { doc: Bot; id: string; a: Agent; trying: boolean; onTry: () => void }) {
  const path = (...p: string[]) => ["agents", id, ...p];
  const set = (key: string, value: unknown) => bot.change({ path: path(key), value });
  const remove = async () => {
    const steps = Object.values(doc.nodes).filter((n) => n.type === "agent" && n.data?.agent === id).length;
    if (!(await confirm(`Delete ${a.name}?`, steps ? `${steps === 1 ? "One step puts" : `${steps} steps put`} it to work and will need another agent. Undo brings it back.` : "Undo brings it back.", "Delete"))) return;
    bot.change({ path: ["agents", id], value: undefined });
    go(`/bot/${doc.id}/agents`);
  };
  const copy = () => { const c = `a${uid()}`; bot.change({ path: ["agents", c], value: { ...structuredClone(a), name: `${a.name} copy`, order: (a.order ?? 0) + 0.5 } }); go(`/bot/${doc.id}/agents/${c}`); };
  return (
    <main class="page">
      <div class="row wrap sticky">
        <h1 class="unseen">{a.name}</h1>
        <button type="button" class="btn emoji" aria-label="Its icon" title="Its icon" onClick={(e) => menuUnder(e.currentTarget, ICONS.map((i) => ({ label: i, run: () => set("icon", i) })))}>{a.icon || "🧭"}</button>
        <input class="title big grow" value={a.name} aria-label="Name" maxLength={60} onInput={(e) => set("name", e.currentTarget.value)} />
        <IconButton kind="bare" label="Duplicate" onClick={copy}><Copy size={15} /></IconButton>
        <IconButton kind="bare" label="Delete" onClick={remove}><Trash2 size={15} /></IconButton>
        <Employ doc={doc} id={id} a={a} />
        <Button kind="go" on={trying} onClick={onTry}><Play size={15} />Try it out</Button>
      </div>
      {!hasModel.value && <p class="note amber">Agents need a language model, and none is running yet. {isOwner.value && <a href="#/settings/ai">Set up a model</a>}</p>}
      <Troubles about={`agent:${id}`} />
      <Field label="What it is good at" hint="One sentence, for your colleagues and for other agents that may ask it."><Text value={a.about ?? ""} onChange={(v) => set("about", v)} placeholder="Takes bookings for guided tours" /></Field>

      <section class="part stack">
        <h2>Its job</h2>
        <Field hint={<>Say what has to be done, how, and when it is finished, as you would to a new colleague. Variables such as <code>{"{{name}}"}</code> work here.</>}><Text rows={8} value={a.instructions ?? ""} onChange={(v) => set("instructions", v)} aria-label="Its job" placeholder="Take a booking for a guided tour. Find out the day, how many people are coming and which language they speak…" /></Field>
        <Polish value={a.instructions ?? ""} about={a.name} doc={doc} onChange={(v) => set("instructions", v)} />
        <Field label="Always and never" hint="One rule per line. They are repeated to the agent before every answer."><Lines rows={4} value={a.rules ?? []} onChange={(v) => set("rules", v)} placeholder={"Never promise a discount.\nAsk one question at a time."} /></Field>
      </section>

      <Tools doc={doc} id={id} a={a} set={set} />

      <section class="part stack">
        <h2>What it knows</h2>
        <Field label="The bot's documents"><Select value={a.documents ?? "first"} options={[["first", "Looked through before every answer"], ["tool", "Looked through when the agent wants to"], ["", "Not used"]]} onChange={(v) => set("documents", v)} /></Field>
        {!!(a.documents ?? "first") && <>
          <Toggle label="Only say what documents and tools say" hint="When they don't have the answer, it says so instead of using what the model believes to know." value={!!a.grounded} onChange={(v) => set("grounded", v)} />
          <div class="two"><Field label="Only documents labelled"><Labels value={a.labels ?? []} onChange={(v) => set("labels", v)} /></Field><Field label="Passages to read"><Num value={a.top ?? 4} min={1} max={12} onChange={(v) => set("top", v)} /></Field></div>
        </>}
      </section>

      <section class="part stack">
        <h2>When it is done</h2>
        <Field label="What it has to find out" hint="It asks until everything that has to be there is known. The answers are variables for the steps after it, and the result of an automation."><Params value={a.results ?? []} onChange={(v) => set("results", v)} add="Add something to find out" placeholder="people" about="How many people are coming" /></Field>
        <Field label="Ways it can end" hint="Each one is a path of its own in the flow. Without any, it ends when it has said its last word."><Rows items={a.exits ?? []} blank={() => ({ id: uid(), name: "", about: "" })} add="Add an ending" onChange={(v) => set("exits", v)}>{(x, put) => <><Text value={x.name} onChange={(name) => put({ name })} placeholder="Booked" aria-label="Name" /><Text value={x.about ?? ""} onChange={(about) => put({ about })} placeholder="When the visitor has agreed to everything" aria-label="When" /></>}</Rows></Field>
      </section>

      <section class="part stack">
        <h2>How it speaks</h2>
        <Field label="Answers"><Select value={a.style ?? "talk"} options={[["talk", "A few plain sentences, good to read aloud"], ["text", "Longer texts, with headings and lists where they help"]]} onChange={(v) => set("style", v)} /></Field>
        <LanguageTabs doc={doc} part={{ g: a.greeting, s: a.suggest, f: a.fallback }} />
        <Field label="Says first" hint="Optional. When a visitor is handed over to it."><Words rows={2} path={path("greeting")} value={a.greeting} placeholder="Hello! Which day would you like to come?" /></Field>
        <Field label="Suggestions"><TextList path={path("suggest")} value={a.suggest ?? []} add="Suggest a question" placeholder="Which tours are there tomorrow?" /></Field>
        <Field label="Says when it can't go on" hint="Empty uses the standard text for the language."><Words rows={2} path={path("fallback")} value={a.fallback} /></Field>
      </section>

      <section class="part stack">
        <h2>Model and limits</h2>
        <Field label="Model server"><ConnectionPick kind="chat" value={a.server ?? ""} none="The one chosen in Settings" onChange={(v) => set("server", v)} /></Field>
        <div class="two"><Field label="Model" hint="Empty uses the bot's."><ModelName server={a.server ?? ""} value={a.model ?? ""} onChange={(v) => set("model", v)} /></Field><Field label="Creativity" hint="0 is strict, 1 is free."><Num value={a.temperature ?? 0.3} min={0} max={2} step={0.1} onChange={(v) => set("temperature", v)} /></Field></div>
        <More label="Limits">
          <div class="two">
            <Field label="Rounds of tools for one message" hint="Then it has to answer with what it has."><Num value={a.rounds ?? 10} min={1} max={50} onChange={(v) => set("rounds", v)} /></Field>
            <Field label="Longest answer (tokens)" hint="0 is automatic: 1000 when it speaks to visitors in plain sentences, otherwise 4000."><Num value={a.maxTokens ?? 0} min={0} max={64000} step={100} onChange={(v) => set("maxTokens", v)} /></Field>
            <Field label="Earlier messages it hears of"><Num value={a.history ?? 12} min={0} max={200} onChange={(v) => set("history", v)} /></Field>
            <Field label="Letters of its own work it remembers" hint="Older results of tools are shortened first."><Num value={a.memory ?? 24000} min={2000} max={2000000} step={1000} onChange={(v) => set("memory", v)} /></Field>
          </div>
        </More>
      </section>
    </main>
  );
}

/** Helps with writing instructions, and can take its help back. */
export function Polish({ value, onChange, doc, about }: { value: string; onChange: (v: string) => void; doc: Bot; about: string }) {
  const [wish, setWish] = useState("");
  const [busy, setBusy] = useState(false);
  const [before, setBefore] = useState<string>();
  if (!hasModel.value) return null;
  const run = async () => {
    setBusy(true);
    const r = await attempt(post(`/api/bots/${doc.id}/prompt`, { text: value, wish, about }));
    setBusy(false);
    if (!r) return;
    setBefore(value);
    onChange(r.text);
    setWish("");
  };
  return (
    <div class="row wrap">
      <div class="grow" style="min-width:200px"><Text value={wish} onChange={setWish} onEnter={run} placeholder="What should be different? Empty makes it clearer." aria-label="What should be different" /></div>
      <Button busy={busy} disabled={!value.trim() && !wish.trim()} onClick={run}><Sparkles size={15} />{value.trim() ? "Improve" : "Write"}</Button>
      {before !== undefined && <Button onClick={() => { onChange(before); setBefore(undefined); }}><Undo2 size={15} />As before</Button>}
    </div>
  );
}

const ASK: [string, string][] = [["", "Without asking"], ["visitor", "After the visitor agrees"], ["staff", "After a colleague agrees"]];

/** Everything an agent may use, in words. */
export function useName(doc: Bot, use: string): { icon: string; name: string; about: string; gone?: boolean } {
  const [kind, ref] = [use.split(":")[0], use.slice(use.indexOf(":") + 1)];
  const gone = { icon: "⚠️", name: "Something that is gone", about: "", gone: true };
  switch (kind) {
    case "tool": { const t = doc.tools?.[ref]; return t ? { icon: "🔧", name: t.name, about: t.about ?? "" } : gone; }
    case "flow": return doc.flows?.[ref] ? { icon: "🔀", name: flowName(doc, ref), about: doc.flows[ref].about ?? "" } : gone;
    case "table": { const t = tables.value.find((x) => x.id === ref); return t ? { icon: "🗃️", name: `Table ${t.name}`, about: t.columns.map((c) => c.name).join(", ") } : gone; }
    case "ask": case "over": { const x = doc.agents?.[ref]; return x ? { icon: x.icon || "🧭", name: kind === "ask" ? `Ask ${x.name}` : `Hand over to ${x.name}`, about: kind === "ask" ? "Gives it a task and gets the answer back" : "The other one carries on with the visitor" } : gone; }
    case "person": return { icon: "🙋", name: "Ask a person", about: "Calls your staff into the conversation" };
    case "memory": return { icon: "💾", name: "Remember", about: "Keeps things about the visitor for the next visit" };
    default: return gone;
  }
}

function Tools({ doc, id, a, set }: { doc: Bot; id: string; a: Agent; set: (key: string, v: unknown) => void }) {
  const uses = a.uses ?? [];
  const has = (u: string) => uses.some((x) => x.id === u);
  const add = (u: Use) => set("uses", [...uses, u]);
  const put = (i: number, part: Partial<Use>) => set("uses", uses.map((x, j) => (i === j ? { ...x, ...part } : x)));
  const offer = (u: string, more: Partial<Use> = {}) => (has(u) ? [] : [{ label: `${useName(doc, u).icon} ${useName(doc, u).name}`, run: () => add({ id: u, ...more }) }]);
  const choose = (e: MouseEvent) => {
    const groups = [
      Object.keys(doc.tools ?? {}).flatMap((t) => offer(`tool:${t}`)),
      flowIds(doc).filter((f) => f !== MAIN).flatMap((f) => offer(`flow:${f}`)),
      tables.value.flatMap((t) => offer(`table:${t.id}`, { may: ["find"] })),
      agentIds(doc).filter((x) => x !== id).flatMap((x) => [...offer(`ask:${x}`), ...offer(`over:${x}`)]),
      [...offer("person"), ...offer("memory")],
    ].filter((g) => g.length);
    menuUnder(e.currentTarget as Element, [...groups.flatMap((g, i) => (i ? [null, ...g] : g)), null, { label: "Add a new tool to this bot…", run: () => go(`/bot/${doc.id}/tools`) }]);
  };
  return (
    <section class="part stack">
      <h2>What it may use</h2>
      <p class="dim">Tools for services and programs, flows of this bot, its tables, other agents, and your staff. The agent chooses by their names and descriptions, so say there what each is for.</p>
      {uses.map((u, i) => {
        const about = useName(doc, u.id);
        const table = u.id.startsWith("table:");
        const [kind, ref] = [u.id.split(":")[0], u.id.slice(u.id.indexOf(":") + 1)];
        const link = kind === "tool" ? `#/bot/${doc.id}/tools/${ref}` : kind === "ask" || kind === "over" ? `#/bot/${doc.id}/agents/${ref}` : kind === "flow" ? `#/bot/${doc.id}/flow` : kind === "table" ? `#/bot/${doc.id}/tables` : "";
        return (
          <div class={`usebox ${about.gone ? "gone" : ""}`} key={u.id}>
            <div class="row">
              <span aria-hidden="true">{about.icon}</span>
              <span class="grow" style="min-width:0">{link && !about.gone ? <a href={link} class="plainname" onClick={() => { if (kind === "flow") { flow.value = ref; selected.value = []; } }}><b>{about.name}</b></a> : <b>{about.name}</b>}<span class="dim small clip" style="display:block">{about.about}</span></span>
              <IconButton kind="bare" label="Up" disabled={!i} onClick={() => { const n = [...uses]; [n[i - 1], n[i]] = [n[i], n[i - 1]]; set("uses", n); }}><ArrowUp size={14} /></IconButton>
              <IconButton kind="bare" label="Down" disabled={i === uses.length - 1} onClick={() => { const n = [...uses]; [n[i + 1], n[i]] = [n[i], n[i + 1]]; set("uses", n); }}><ArrowDown size={14} /></IconButton>
              <IconButton kind="bare" label={`Take ${about.name} away`} onClick={() => set("uses", uses.filter((_, j) => j !== i))}><Trash2 size={14} /></IconButton>
            </div>
            {table && <div class="picks">{([["find", "Find rows"], ["add", "Add rows"], ["change", "Change rows"], ["remove", "Remove rows"]] as const).map(([m, name]) => <button type="button" key={m} class={`btn ${u.may?.includes(m) ? "on" : ""}`} aria-pressed={!!u.may?.includes(m)} onClick={() => put(i, { may: u.may?.includes(m) ? u.may.filter((x) => x !== m) : [...(u.may ?? []), m] })}>{name}</button>)}</div>}
            {!["person", "over"].includes(kind) && (
              <div class="row wrap small">
                <div style="width:216px"><Select aria-label="Who has to agree" value={u.ask ?? ""} options={ASK} onChange={(ask) => put(i, { ask })} /></div>
                <span class="dim">at most</span><div style="width:72px"><Num aria-label="At most so many times" value={u.most ?? 0} min={0} max={1000} onChange={(most) => put(i, { most })} /></div><span class="dim">times (0: as often as needed)</span>
              </div>
            )}
            {u.ask === "visitor" && <Field label="How the visitor is asked" hint="Empty reads out what is about to be done."><Words rows={1} path={["agents", id, "uses", String(i), "question"]} value={u.question} placeholder="Shall I send the booking now?" /></Field>}
          </div>
        );
      })}
      <div><Button onClick={choose}><Plus size={14} />Add something it may use</Button></div>
    </section>
  );
}

/** Where an agent works: as a step of a flow, or by itself. */
function Employ({ doc, id, a }: { doc: Bot; id: string; a: Agent }) {
  const steps = Object.values(doc.nodes).filter((n) => n.type === "agent" && n.data?.agent === id);
  const routines = Object.entries(doc.routines ?? {}).filter(([, r]) => r.agent === id);
  const step = () => {
    const [mine, lang] = [inFlow(doc, flow.peek()), editing.peek()];
    // Where only one way leads on, that is where it takes over.
    const ends = mine.filter((x) => spare(doc, x, lang));
    const made = addNear(doc, "agent", flow.peek(), { x: Math.max(0, ...mine.map((x) => x.x)) + 330, y: Math.min(...mine.map((x) => x.y)) }, ends.length === 1 ? ends[0] : undefined, lang, { agent: id });
    made.ops[0].value = { ...(made.ops[0].value as object), title: a.name };
    bot.change(...made.ops);
    selected.value = [made.id];
    go(`/bot/${doc.id}/flow`);
    toast(ends.length === 1 ? "It takes over at the end of the flow. Draw the line from somewhere else if you like." : "Added beside the other steps. Draw a line to it from where it should take over.");
  };
  const alone = () => {
    const r = `r${uid()}`;
    bot.change({ path: ["routines", r], value: { name: a.name, on: false, order: Object.keys(doc.routines ?? {}).length, when: "time", at: "09:00", agent: id, task: "" } });
    go(`/bot/${doc.id}/runs/${r}`);
  };
  return (
    <Button onClick={(e) => menuUnder(e.currentTarget, [
      ...steps.map((n) => ({ label: `Works in “${flowName(doc, flowOf(n))}”: show the step`, run: () => { flow.value = flowOf(n); selected.value = [n.id]; go(`/bot/${doc.id}/flow`); } })),
      ...routines.map(([r, x]) => ({ label: `Works by itself: “${x.name}”`, run: () => go(`/bot/${doc.id}/runs/${r}`) })),
      ...(steps.length || routines.length ? [null] : []),
      { label: "Talk to visitors, as a step in a flow", run: step }, { label: "Work by itself, as an automation", run: alone }, { label: "Be used by other programs", run: () => go(`/bot/${doc.id}/publish`) },
    ])}>{steps.length + routines.length ? "Works in…" : "Put to work"}</Button>
  );
}
