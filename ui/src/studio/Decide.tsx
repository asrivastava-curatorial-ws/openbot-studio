// What waits for a colleague: a step that asks for approval, or an agent that wants to do something.
import { useState } from "preact/hooks";
import { Rich } from "../chat/said";
import { post } from "../lib/net";
import { attempt, Button, Field, Num, Select, Text, Toggle } from "../lib/ui";
import { Choices } from "./fields";
import { Show } from "./Passing";

export interface Asks {
  /** An agent wants to use a tool. */
  agent?: string; tool?: string; input?: any;
  title?: string; text?: string; ways?: { id: string; name: string }[]; team?: string;
  fields?: { var: string; label: string; about: string; expect: string; optional: boolean; choices: { value: any; label: string }[]; min: string; max: string; value: any }[];
}

/** `id` is the conversation or run that waits. */
export function Decide({ id, asks, onDone }: { id: string; asks: Asks; onDone: () => void }) {
  const [values, setValues] = useState<Record<string, any>>(() => Object.fromEntries((asks.fields ?? []).map((f) => [f.var, f.value ?? null])));
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState("");
  const ways = asks.tool ? [{ id: "yes", name: "Allow" }, { id: "no", name: "Don't allow" }] : asks.ways ?? [];
  const decide = async (way: string) => {
    setBusy(way);
    const ok = await attempt(post(`/api/conversations/${id}`, { do: "decide", way, note, values }));
    setBusy("");
    if (ok) onDone();
  };
  const put = (name: string, v: unknown) => setValues({ ...values, [name]: v });
  return (
    <section class="decide stack" aria-label="To decide">
      <h3>{asks.tool ? <>{asks.agent || "The agent"} wants to use “{asks.tool}”</> : asks.title || "Something to decide"}</h3>
      {asks.tool ? <Show value={asks.input} /> : asks.text && <div class="said-text" dir="auto"><Rich text={asks.text} links /></div>}
      {asks.fields?.map((f) => {
        const v = values[f.var];
        const options = f.choices.map((c): [string, string] => [String(c.value), c.label]);
        return (
          <Field key={f.var} label={<>{f.label}{!f.optional && <span class="err"> *</span>}</>} hint={f.about}>
            {f.expect === "yesno" ? <Toggle label={f.label} value={v === true} onChange={(x) => put(f.var, x)} />
              : options.length && f.expect !== "choices" ? <Select value={v === null || v === undefined ? "" : String(v)} options={[["", ""], ...options]} onChange={(x) => put(f.var, x)} />
              : f.expect === "choices" ? <Choices value={(v ?? []) as string[]} onChange={(x) => put(f.var, x)} placeholder={options.map((o) => o[1]).join(", ")} />
              : ["number", "rating"].includes(f.expect) ? <Num value={v ?? 0} min={f.min && !f.min.startsWith("=") ? Number(f.min) : undefined} max={f.max && !f.max.startsWith("=") ? Number(f.max) : undefined} onChange={(x) => put(f.var, x)} />
              : ["date", "time"].includes(f.expect) ? <input class="input" type={f.expect as "date"} value={v ?? ""} onInput={(e) => put(f.var, e.currentTarget.value)} />
              : <Text rows={f.expect === "text" ? 2 : undefined} value={v ?? ""} onChange={(x) => put(f.var, x)} />}
          </Field>
        );
      })}
      <Field label="Remark"><Text rows={2} value={note} onChange={setNote} placeholder={asks.tool ? "Optional. The agent reads it." : "Optional"} /></Field>
      <div class="row wrap">{ways.map((w, i) => <Button key={w.id} kind={i ? undefined : "go"} busy={busy === w.id} disabled={!!busy} onClick={() => decide(w.id)}>{w.name || w.id}</Button>)}</div>
    </section>
  );
}
