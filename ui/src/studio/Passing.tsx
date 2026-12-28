// What went into a step and what came out of it, for authors.
import { Pin } from "lucide-preact";
import { useState } from "preact/hooks";
import { bot } from "../lib/doc";
import type { Bot, Deed, Passed } from "../lib/types";
import { Button, CopyText, count, toast } from "../lib/ui";
import { flowOf, KINDS } from "./nodes";
import { flow, passed, selected } from "./state";
import type { ChatEvent } from "../chat/session";

/** Adds something that happened in a test to the list of what each step did. */
export function follow(e: ChatEvent) {
  const list = passed.peek();
  const last = list.at(-1);
  const change = (node: string, part: (p: Passed) => Partial<Passed>) => {
    // Remarks belong to the latest visit of a step, or begin one.
    const i = list.findLastIndex((p) => p.node === node);
    if (i < 0) passed.value = [...list, { node, at: Date.now(), ms: 0, ...part({ node, at: 0, ms: 0 }) }];
    else passed.value = list.map((p, j) => (j === i ? { ...p, ...part(p) } : p));
  };
  if (e.t === "clear") passed.value = [];
  else if (e.t === "step") passed.value = [...list.slice(-400), { node: e.node, from: e.from, port: e.port, at: Date.now(), ms: 0 }];
  else if (e.t === "trace") change(e.node, (p) => ({ notes: [...(p.notes ?? []), e.note] }));
  else if (e.t === "data") change(e.node, () => ({ sent: e.sent, got: e.got, ms: e.ms, tries: e.tries }));
  else if (e.t === "work") change(e.node, (p) => ({ work: [...(p.work ?? []), e] }));
  else if (e.t === "failed") change(e.node, () => ({ error: e.why }));
  else if (e.t === "log") change(e.node, (p) => ({ notes: [...(p.notes ?? []), `› ${e.text}`] }));
  else if (e.t === "set" && last) change(last.node, (p) => ({ sets: { ...p.sets, [e.var]: e.value } }));
}

const plain = (v: unknown) => v === null || typeof v !== "object";
const flat = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);

/** A value: rows as a table, everything else as text, with JSON always a click away. */
export function Show({ value, rows = 30 }: { value: unknown; rows?: number }) {
  const [raw, setRaw] = useState(false);
  const [all, setAll] = useState(false);
  if (value === undefined || value === null) return <span class="dim">nothing</span>;
  if (plain(value)) return <pre class="shown">{String(value)}</pre>;
  const table = Array.isArray(value) && value.length > 0 && value.every(flat);
  const columns = table ? [...new Set((value as Record<string, unknown>[]).slice(0, 50).flatMap(Object.keys))].slice(0, 14) : [];
  const text = raw || !table ? JSON.stringify(value, null, 2) : "";
  const list = table ? (value as Record<string, unknown>[]).slice(0, all ? 500 : rows) : [];
  return (
    <div class="show">
      {table && !raw ? (
        <div class="tablebox"><table class="values"><thead><tr>{columns.map((c) => <th key={c}>{c}</th>)}</tr></thead>
          <tbody>{list.map((r, i) => <tr key={i}>{columns.map((c) => <td key={c}>{plain(r[c]) ? String(r[c] ?? "") : <code>{JSON.stringify(r[c]).slice(0, 80)}</code>}</td>)}</tr>)}</tbody></table></div>
      ) : <pre class="shown">{all ? text : text.length > 6000 ? `${text.slice(0, 6000)}\n…` : text}</pre>}
      <div class="row small">
        {table && <><span class="dim">{count((value as unknown[]).length, "row")}</span><button type="button" class="linkish" onClick={() => setRaw(!raw)}>{raw ? "Table" : "JSON"}</button></>}
        {!all && (text.length > 6000 || (table && (value as unknown[]).length > rows)) && <button type="button" class="linkish" onClick={() => setAll(true)}>Show all</button>}
        <CopyText text={JSON.stringify(value, null, 2)} />
      </div>
    </div>
  );
}

const took = (ms: number) => (ms < 1000 ? `${Math.round(ms)} ms` : `${(ms / 1000).toFixed(ms < 10_000 ? 1 : 0)} s`);
export { took };

/** What an agent did: each question to its model, and each use of a tool. */
export function Deeds({ work }: { work: Deed[] }) {
  // Where agents ask each other, it says who did what.
  const many = new Set(work.map((d) => d.agent)).size > 1;
  return (
    <ol class="deeds">
      {work.map((d, i) => (
        <li key={i} class={d.ok ? "" : "bad"}>
          <details>
            <summary>{many && d.agent && <span class="tag">{bot.doc.value?.agents?.[d.agent]?.name ?? d.agent}</span>} <b>{d.what === "model" ? "Model" : d.name}</b> <span class="dim small">{d.what === "model" ? [Array.isArray(d.input) && `chose ${d.input.join(", ")}`, d.name, d.tokens?.some(Boolean) && `${d.tokens![0]} + ${d.tokens![1]} tokens`].filter(Boolean).join(", ") : (d.result ?? "").split("\n")[0].slice(0, 90)}{!!d.ms && `, ${took(d.ms)}`}</span></summary>
            <div class="stack tight" style="padding:8px 0 4px">
              {d.what !== "model" && d.input !== undefined && d.input !== null && <Part name="Input" value={d.input} />}
              {d.result && <Part name={d.what === "model" ? "Wrote" : "The model sees"} value={d.result} />}
              {d.detail && <Part name={d.what === "model" ? "Chose" : "In full"} value={d.detail} />}
            </div>
          </details>
        </li>
      ))}
    </ol>
  );
}

const Part = ({ name, value }: { name: string; value: unknown }) => <div><span class="dim small">{name}</span><Show value={value} /></div>;

/** One visit of a step. */
export function PassedStep({ p }: { p: Passed }) {
  const sets = Object.entries(p.sets ?? {});
  return (
    <div class="stack tight">
      {p.error && <p class="note red small">{p.error}</p>}
      {!!p.notes?.length && <ul class="plain small">{p.notes.map((t, i) => <li key={i}>{t}</li>)}</ul>}
      {p.said && <Part name="Said" value={p.said} />}
      {!!p.work?.length && <Deeds work={p.work} />}
      {p.sent !== undefined && p.sent !== null && <Part name="Sent" value={p.sent} />}
      {p.got !== undefined && p.got !== null && <Part name="Came back" value={p.got} />}
      {sets.length > 0 && <div><span class="dim small">Stored</span><table class="values"><tbody>{sets.map(([k, v]) => <tr key={k}><th>{k}</th><td><Show value={v} rows={5} /></td></tr>)}</tbody></table></div>}
      {!!p.tries && p.tries > 1 && <p class="dim small">Tried {p.tries} times.</p>}
    </div>
  );
}

/** In the step's own panel: what happened here the last time it was tried. */
export function LastTime({ doc, id }: { doc: Bot; id: string }) {
  const all = passed.value.filter((p) => p.node === id);
  const [at, setAt] = useState(0);
  if (!all.length) return null;
  const i = Math.min(at, all.length - 1);
  const p = all[all.length - 1 - i];
  const n = doc.nodes[id];
  const keep = () => {
    const got: any = p.got;
    // A web request is pinned with its status; everything else as it came.
    bot.change({ path: ["nodes", id, "pin"], value: n.type === "code" && got?.result !== undefined ? got.result : got });
    toast("Kept. While you try the bot out, this step now gives the same again.");
  };
  const pinned = n?.pin !== undefined && n?.pin !== null;
  return (
    <details class="part last" open>
      <summary class="dim">The last time{all.length > 1 && ` (${all.length - i} of ${all.length})`}{p.ms > 0 && `, ${took(p.ms)}`}</summary>
      <div class="stack tight" style="padding-top:12px">
        {all.length > 1 && <div class="row small"><button type="button" class="linkish" disabled={i >= all.length - 1} onClick={() => setAt(i + 1)}>Before</button><button type="button" class="linkish" disabled={!i} onClick={() => setAt(i - 1)}>After</button></div>}
        <PassedStep p={p} />
        {p.got !== undefined && p.got !== null && !pinned && ["api", "tool", "sql", "file", "table", "code", "ai", "batch"].includes(n?.type) && <div><Button onClick={keep}><Pin size={14} />Use it as the example answer</Button></div>}
        {pinned && <p class="note small">This step gives its example answer. {/* The setting is further down. */}<button type="button" class="linkish" onClick={() => bot.change({ path: ["nodes", id, "pin"], value: undefined })}>Ask for real again</button></p>}
      </div>
    </details>
  );
}

/** Every step of a run, one below the other. */
export function Steps({ doc, steps, onPick }: { doc: Bot; steps: Passed[]; onPick?: (id: string) => void }) {
  return (
    <ol class="passed">
      {steps.filter((p) => p.node || p.error).map((p, i) => {
        const n = doc.nodes[p.node];
        // An agent that is tried by itself has no step of its own in any flow.
        const k = n ? KINDS[n.type] : p.node === "agent" ? KINDS.agent : undefined;
        const used = [...new Set(p.work?.filter((d) => d.what !== "model").map((d) => d.name))];
        const Icon = k?.icon;
        const empty = !p.notes?.length && !p.sets && !p.work?.length && p.sent == null && p.got == null && !p.said && !p.error;
        return (
          <li key={i} class={p.error ? "bad" : ""}>
            <details open={!!p.error}>
              <summary>
                <span class="mark" style={`--c:${k?.color ?? "var(--dim)"}`}>{Icon && <Icon size={14} />}</span>
                <b class="clip">{n?.title || k?.name || (p.node === "agent" ? "Agent" : p.node)}</b>
                <span class="grow dim small clip">{p.error || p.said?.split("\n")[0] || (used.length ? `used ${used.join(", ")}` : p.notes?.at(-1))}</span>
                {p.ms > 0 && <span class="dim small">{took(p.ms)}</span>}
              </summary>
              <div class="inner stack tight">
                {empty ? <p class="dim small">Nothing to show.</p> : <PassedStep p={p} />}
                {n && <div><Button onClick={() => { flow.value = flowOf(n); selected.value = [n.id]; passed.value = steps; onPick?.(n.id); }}>Show it in the flow</Button></div>}
              </div>
            </details>
          </li>
        );
      })}
    </ol>
  );
}
