import { CircleCheck, CircleX, FlaskConical, Play, Plus, Trash2 } from "lucide-preact";
import { useState } from "preact/hooks";
import { bot } from "../lib/doc";
import { get, post } from "../lib/net";
import type { Bot, Expect, Test, TestStep } from "../lib/types";
import { attempt, Button, confirm, count, Field, IconButton, Select, Snippet, Text, uid, useLoad } from "../lib/ui";
import { agentIds } from "./Agents";
import { parse } from "./BotPanel";
import { Json, Rows, VariableName } from "./fields";
import { flowIds, flowName, flowOf, KINDS } from "./nodes";
import { routineIds } from "./Runs";
import { go, languageName, MAIN, selected, tables } from "./state";

interface Played { said: string; got: string[]; choices: string[]; failed: string[] }
interface Report { id: string; name: string; ok: boolean; steps: Played[]; ms: number }

const CHECKS: [string, string][] = [["says", "it says"], ["not", "it doesn't say"], ["offers", "it offers the choice"], ["step", "it passes the step"], ["var", "a variable is"], ["lang", "the language is"], ["ended", "it ends"], ["handoff", "it calls a person"],
  ["tool", "an agent uses the tool"], ["notool", "no agent uses the tool"], ["result", "the result has"], ["failed", "it fails with"], ["judge", "a model finds that"]];

/** Conversations that are played again to make sure the bot still answers as it should. */
export function Tests({ doc }: { doc: Bot }) {
  const tests = Object.entries(doc.tests ?? {});
  const [open, setOpen] = useState("");
  const [busy, setBusy] = useState("");
  const [reports, setReports] = useState<Record<string, Report>>({});
  const [missed, setMissed] = useState<string[]>();
  const id = tests.some(([t]) => t === open) ? open : tests[0]?.[0] ?? "";
  const test = doc.tests?.[id];
  const put = (part: Partial<Test>) => bot.change({ path: ["tests", id], value: { ...test, ...part } });
  const add = () => {
    const t = `t${uid()}`;
    bot.change({ path: ["tests", t], value: { name: `Test ${tests.length + 1}`, steps: [{ say: "", expect: [{ kind: "says", value: "" }] }, { say: "Hello", expect: [{ kind: "says", value: "" }] }] } });
    setOpen(t);
  };
  const run = async (only?: string) => {
    setBusy(only ?? "all");
    const r = await attempt(bot.settled(() => post(`/api/bots/${doc.id}/tests/${only ? `${only}/run` : "run"}`)));
    setBusy("");
    if (!r) return;
    if (only) setReports({ ...reports, [only]: r });
    else { setReports(Object.fromEntries(r.tests.map((t: Report) => [t.id, t]))); setMissed(r.missed); }
  };
  const done = Object.values(reports);
  // Whose tools the test may have to answer for: the agent it talks to, or all that its flows put to work.
  const crew = test?.agent ? [test.agent] : [...new Set(Object.values(doc.nodes).filter((n) => n.type === "agent" && n.data?.agent).map((n) => n.data.agent as string))];
  const [kit] = useLoad<{ name: string; label: string }[]>(() => bot.settled(async () => (await Promise.all(crew.filter((a) => doc.agents?.[a]).map((a) => get(`/api/bots/${doc.id}/agents/${a}/tools`).catch(() => [])))).flat()), [crew.join(), doc.agents, doc.tools]);
  const plays = test?.agent ? `agent:${test.agent}` : test?.flow ? `flow:${test.flow}` : test?.routine ? `routine:${test.routine}` : "";
  // Whether it runs by itself, without anyone to talk to.
  const alone = !!test && (!!test.flow || !!test.routine);
  const what = (v: string) => {
    const [kind, id] = [v.split(":")[0], v.slice(v.indexOf(":") + 1)];
    put({ agent: kind === "agent" ? id : "", flow: kind === "flow" ? id : "", routine: kind === "routine" ? id : "", ...(["flow", "routine"].includes(kind) ? { steps: (test?.steps ?? []).slice(0, 1).map((s) => ({ ...s, say: "", choose: "" })) } : {}) });
  };
  const outside = ["api", "email", "ai", "tool", "sql", "file"];
  return (
    <div class="settings">
      <nav aria-label="Tests">
        {tests.map(([t, x]) => <button type="button" key={t} class={t === id ? "on" : ""} onClick={() => setOpen(t)}>{reports[t] ? (reports[t].ok ? <CircleCheck size={15} color="var(--green)" /> : <CircleX size={15} color="var(--red)" />) : <FlaskConical size={15} />}<span class="clip grow">{x.name || "Unnamed"}</span></button>)}
        <button type="button" onClick={add}><Plus size={15} />New test</button>
      </nav>
      <main class="page">
        <div class="row wrap">
          <h1 class="grow">Tests</h1>
          {tests.length > 0 && <Button kind="go" busy={busy === "all"} onClick={() => run()}><Play size={15} />Run all {tests.length}</Button>}
        </div>
        {!tests.length && <>
          <p>A test is a conversation the bot is known to get right. Run all of them after a change, and you know at once whether something else broke.</p>
          <p class="dim">The quickest way to make one: talk to the bot under Test, then press “Save as a test”.</p>
          <div><Button kind="go" onClick={add}><Plus size={15} />New test</Button></div>
        </>}
        {done.length > 1 && <p class={`note ${done.every((r) => r.ok) ? "green" : "red"}`}>{done.every((r) => r.ok) ? `All ${done.length} tests pass.` : `${count(done.filter((r) => !r.ok).length, "test")} of ${done.length} failed: ${done.filter((r) => !r.ok).map((r) => r.name).join(", ")}.`}</p>}
        {test && (
          <section class="stack" key={id}>
            <div class="row wrap">
              <div class="grow"><Text value={test.name} onChange={(name) => put({ name })} aria-label="Name of the test" /></div>
              <div style="width:170px"><Select aria-label="Language" value={test.lang ?? ""} options={[["", languageName(doc.defaultLanguage)], ...doc.languages.filter((l) => l !== doc.defaultLanguage).map((l): [string, string] => [l, languageName(l)])]} onChange={(lang) => put({ lang })} /></div>
              <Button busy={busy === id} onClick={() => run(id)}><Play size={15} />Run</Button>
              <IconButton kind="bare" label="Delete this test" onClick={async () => { if (await confirm(`Delete ${test.name}?`, "Undo brings it back.", "Delete")) bot.change({ path: ["tests", id] }); }}><Trash2 size={15} /></IconButton>
            </div>
            {(flowIds(doc).length > 1 || agentIds(doc).length > 0) && <Field label="Plays"><Select value={plays} options={[["", "A conversation with the whole bot"], ...agentIds(doc).map((a): [string, string] => [`agent:${a}`, `A conversation with the agent “${doc.agents![a].name}”`]), ...routineIds(doc).map((r): [string, string] => [`routine:${r}`, `The automation “${doc.routines![r].name}”`]), ...flowIds(doc).filter((f) => f !== MAIN).map((f): [string, string] => [`flow:${f}`, `The flow “${flowName(doc, f)}” by itself`])]} onChange={what} /></Field>}
            {alone && <Field label="What happened (event)" hint={<>JSON. Its parts go into what the flow needs to know; the variables below do as well.{test.routine && " Empty takes the automation's own example."}</>}><Json rows={4} value={test.event} onChange={(event) => put({ event: event ?? undefined })} placeholder={'{ "text": "The lift is broken!" }'} /></Field>}
            <ol class="play">
              {(test.steps ?? []).map((s, i) => <Turn key={i} doc={doc} flow={alone} step={s} first={i === 0} played={reports[id]?.steps[i + (test.steps?.[0]?.say || test.steps?.[0]?.choose ? 1 : 0)]}
                onChange={(part) => put({ steps: test.steps!.map((x, j) => (i === j ? { ...x, ...part } : x)) })} onRemove={() => put({ steps: test.steps!.filter((_, j) => j !== i) })} />)}
            </ol>
            <div><Button onClick={() => put({ steps: [...(test.steps ?? []), alone ? { choose: "Approve", expect: [{ kind: "says", value: "" }] } : { say: "…", expect: [{ kind: "says", value: "" }] }] })}><Plus size={14} />{alone ? "Then a colleague decides…" : "Then the visitor says…"}</Button></div>
            <details><summary class="dim">What it starts with, and replies from other systems</summary>
              <div class="stack" style="padding-top:12px">
                {tables.value.length > 0 && <Field label="Tables that begin empty" hint="Tests work on a copy of your tables. The others begin with the rows they have now.">
                  <div class="picks">{tables.value.map((t) => { const on = test.empty?.includes(t.id); return <Button key={t.id} on={on} aria-pressed={!!on} onClick={() => put({ empty: on ? test.empty!.filter((x) => x !== t.id) : [...(test.empty ?? []), t.id] })}>{t.name}</Button>; })}</div>
                </Field>}
                <Field label="Variables at the start"><Rows items={Object.entries(test.vars ?? {}).map(([name, v]) => ({ name, value: typeof v === "string" ? v : JSON.stringify(v) }))} blank={() => ({ name: "", value: "" })} add="Add a value" onChange={(l: any[]) => put({ vars: Object.fromEntries(l.map((v) => [v.name, parse(v.value)])) })}>{(v: any, set) => <div class="row"><VariableName value={v.name} onChange={(name) => set({ name })} placeholder="Name" /><Text value={v.value} onChange={(value) => set({ value })} placeholder="Value" /></div>}</Rows></Field>
                {(crew.length > 0 || test.replies?.model !== undefined) && <Field label="What the model says" hint={<>Optional. A list of its answers, one after the other: texts, or <code>{'{"calls": [{"name": "find_shows", "input": {}}]}'}</code> to use a tool. The test then needs no model, and always goes the same way. “Save as a test” fills it in for you.</>}><Json rows={6} value={test.replies?.model} onChange={(v) => { const { model: _, ...rest } = test.replies ?? {}; put({ replies: v === null || v === undefined ? rest : { ...rest, model: v } }); }} placeholder={'[\n  { "calls": [{ "name": "find_shows", "input": { "day": "2027-01-26" } }] },\n  "There are two shows on Republic Day."\n]'} /></Field>}
                {[...new Map((kit ?? []).map((k) => [k.name, k])).values()].map((k) => (
                  <Field key={k.name} label={`The tool “${k.label}” answers`} hint={<>Known to the model as <code>{k.name}</code>. Tables and flows of the bot really work in tests; services don't, unless they only read.</>}><Text rows={2} value={shown(test.replies?.[`tool:${k.name}`])} onChange={(v) => put({ replies: { ...test.replies, [`tool:${k.name}`]: reply(v, "tool") } })} /></Field>
                ))}
                {Object.values(doc.nodes).filter((n) => outside.includes(n.type)).map((n) => (
                  <Field key={n.id} label={`${n.title || KINDS[n.type].name}${flowOf(n) === "main" ? "" : ` in ${flowName(doc, flowOf(n))}`} answers`} hint={n.type === "ai" ? "A fixed reply, so that the test doesn't depend on the model." : 'JSON such as {"price": 95}, or {"status": 404, "body": {}}'}>
                    <Text rows={2} value={shown(test.replies?.[n.id])} onChange={(v) => put({ replies: { ...test.replies, [n.id]: reply(v, n.type) } })} placeholder={n.type === "api" && (n.data?.method ?? "GET") === "GET" ? "Really asked when empty" : ""} />
                  </Field>
                ))}
              </div>
            </details>
          </section>
        )}
        {missed && missed.length > 0 && (
          <section class="part stack tight">
            <h2>{count(missed.length, "step")} no test reaches</h2>
            <div class="picks">{missed.slice(0, 60).map((m) => { const n = doc.nodes[m]; return n && <Button key={m} onClick={() => { selected.value = [m]; go(`/bot/${doc.id}/flow`); }}>{n.title || KINDS[n.type].name}</Button>; })}</div>
          </section>
        )}
        {tests.length > 0 && <details><summary class="dim">Run them by themselves, for example on GitHub</summary><div style="padding-top:10px"><Snippet text={`# Save the bot as a file from the bot list, then:\nopenbot-server test ${doc.id}.openbot --junit report.xml`} /></div></details>}
      </main>
    </div>
  );
}

const shown = (r: any) => (r === undefined || r === null || r === "" ? "" : typeof r === "string" ? r : JSON.stringify(r?.status === 200 && "body" in r ? r.body : r));
/** What was typed as a reply: JSON when it is JSON, otherwise text. */
function reply(text: string, kind: string): unknown {
  if (!text.trim()) return undefined;
  if (kind === "ai") return text;
  try {
    const v = JSON.parse(text);
    return v && typeof v === "object" && "status" in v ? v : { status: 200, body: v };
  } catch {
    return { status: 200, body: text };
  }
}

function Turn({ doc, step, first, played, onChange, onRemove, flow }: { flow?: boolean; doc: Bot; step: TestStep; first: boolean; played?: Played; onChange: (p: Partial<TestStep>) => void; onRemove: () => void }) {
  const greeting = first && !step.say && !step.choose;
  const steps = Object.values(doc.nodes).filter((n) => n.title).map((n): [string, string] => [n.id, n.title!]);
  return (
    <li>
      <div class="row">
        {greeting ? <b class="grow">{flow ? "It runs" : "The conversation begins"}</b> : <>
          <div style="width:120px;flex:none"><Select aria-label="What the visitor does" value={step.choose ? "choose" : "say"} options={[["say", "Says"], ["choose", "Presses"]]} onChange={(k) => onChange(k === "say" ? { say: step.choose || step.say, choose: "" } : { choose: step.say || "…", say: "" })} /></div>
          <div class="grow"><Text value={step.choose || step.say || ""} onChange={(v) => onChange(step.choose ? { choose: v } : { say: v })} placeholder={step.choose ? "The button's text" : "When are you open?"} aria-label="Words" /></div>
        </>}
        <IconButton kind="bare" label="Remove this turn" onClick={onRemove}><Trash2 size={14} /></IconButton>
      </div>
      <div class="checks">
        <Rows items={step.expect ?? []} blank={(): Expect => ({ kind: "says", value: "" })} add="And check that…" onChange={(expect) => onChange({ expect })}>
          {(e, set) => (
            <div class="row wrap">
              <div style="width:216px"><Select aria-label="Check" value={e.kind} options={CHECKS} onChange={(kind) => set({ kind })} /></div>
              {e.kind === "var" && <div style="width:140px"><VariableName value={e.var ?? ""} onChange={(v) => set({ var: v })} placeholder="variable" /></div>}
              {e.kind === "step" ? <div class="grow"><Select aria-label="Step" value={e.value} options={steps} onChange={(value) => set({ value })} /></div> : !["ended", "handoff"].includes(e.kind) && <div class="grow"><Text value={e.value} onChange={(value) => set({ value })} aria-label="Value" placeholder={e.kind === "says" ? "Part of the reply" : ""} /></div>}
            </div>
          )}
        </Rows>
      </div>
      {played && (
        <div class={`outcome ${played.failed.length ? "bad" : ""}`}>
          {played.failed.map((f) => <p class="err" key={f}>{f}</p>)}
          {played.got.map((g, i) => <p dir="auto" key={i}>{g}</p>)}
          {!!played.choices.length && <p class="dim small">Offers: {played.choices.join(", ")}</p>}
        </div>
      )}
    </li>
  );
}
