import { Braces, FileText, ImagePlus, Plus, Trash2, X } from "lucide-preact";
import type { ComponentChildren } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { bot } from "../lib/doc";
import { post } from "../lib/net";
import type { Bot, L10n, Param } from "../lib/types";
import { attempt, Button, Field, IconButton, menuUnder, pickFile, Select, Text, Toggle } from "../lib/ui";
import { flowIds, flowName, KNOWN, pick, variables } from "./nodes";
import { can, editing, isOwner, isRtl, MAIN, nativeName } from "./state";

/** Texts written in the default language but not yet in `lang`. */
export function missing(value: any, doc: Bot, lang: string): number {
  if (!value || typeof value !== "object") return 0;
  if (Array.isArray(value)) return value.reduce((n, v) => n + missing(v, doc, lang), 0);
  const keys = Object.keys(value);
  if (keys.length && keys.every((k) => doc.languages.includes(k) && typeof value[k] === "string")) {
    return value[doc.defaultLanguage]?.trim() && !value[lang]?.trim() ? 1 : 0;
  }
  return keys.reduce((n, k) => n + missing(value[k], doc, lang), 0);
}

/** Chooses which language the texts are shown and written in. */
export function LanguageTabs({ doc, part }: { doc: Bot; part?: unknown }) {
  if (doc.languages.length < 2) return null;
  return (
    <div class="tabs small" role="tablist" aria-label="Language you are writing in">
      {doc.languages.map((l) => {
        const gaps = part === undefined ? 0 : missing(part, doc, l);
        return (
          <button key={l} type="button" role="tab" aria-selected={editing.value === l} class={editing.value === l ? "on" : ""} lang={l}
            title={gaps ? `${gaps} text${gaps > 1 ? "s" : ""} not written yet` : ""} onClick={() => { editing.value = l; }}>
            {nativeName(l)}{gaps > 0 && <i class="dot" />}
          </button>
        );
      })}
    </div>
  );
}

/** A button that puts a variable into the box beside it. `secret` also offers stored passwords and keys. */
export function InsertVariable({ box, secret }: { box: { current: HTMLElement | null }; secret?: boolean }) {
  const open = (e: MouseEvent) => {
    const el = box.current?.querySelector<HTMLTextAreaElement | HTMLInputElement>("textarea, input");
    if (!el) return;
    const [from, to] = [el.selectionStart ?? el.value.length, el.selectionEnd ?? el.value.length];
    const names = [...(secret ? can.peek().secrets.map((s) => `secret.${s}`) : []), ...variables(bot.doc.peek()!)];
    menuUnder(e.currentTarget as Element, names.map((v) => ({
      label: KNOWN.some((k) => k[0] === v) ? `${v} (${KNOWN.find((k) => k[0] === v)![1]})` : v,
      run: () => {
        el.setRangeText(el.closest(".calc") ? v : `{{${v}}}`, from, to, "end");
        el.dispatchEvent(new Event("input", { bubbles: true }));
        el.focus();
      },
    })));
  };
  return <button type="button" class="insert" title="Insert a variable" aria-label="Insert a variable" onClick={open}><Braces size={13} /></button>;
}

/** A text in the language being edited. */
export function Words({ path, value, rows = 3, placeholder = "", label }: { path: string[]; value?: L10n; rows?: number; placeholder?: string; label?: string }) {
  const doc = bot.doc.value!;
  const lang = editing.value;
  const box = useRef<HTMLDivElement>(null);
  return (
    <div class="words" ref={box}>
      <Text key={lang} rows={rows} lang={lang} dir={isRtl(lang) ? "rtl" : undefined} value={value?.[lang] ?? ""} placeholder={(lang !== doc.defaultLanguage && pick(value, doc.defaultLanguage, doc)) || placeholder}
        onChange={(v) => bot.change({ path: [...path, lang], value: v })} aria-label={label} />
      <InsertVariable box={box} />
    </div>
  );
}

/** Text that may contain variables, the same in every language. */
export function Template({ value, onChange, rows, placeholder, secret }: { value: string; onChange: (v: string) => void; rows?: number; placeholder?: string; secret?: boolean }) {
  const box = useRef<HTMLDivElement>(null);
  return <div class="words" ref={box}><Text value={value} onChange={onChange} rows={rows} placeholder={placeholder} /><InsertVariable box={box} secret={secret} /></div>;
}

/** What is wrong with an expression, found out while it is typed. */
function useMistake(expr: string) {
  const [error, setError] = useState("");
  useEffect(() => {
    if (!expr.trim()) return setError("");
    const timer = setTimeout(() => post("/api/expression", { expr }).then((r) => setError(r.error ?? ""), () => {}), 350);
    return () => clearTimeout(timer);
  }, [expr]);
  return error;
}

/** An expression, checked while it is typed. */
export function Expression({ value, onChange, placeholder }: { value: string; onChange: (v: string) => void; placeholder?: string }) {
  const error = useMistake(value);
  return (
    <div class="stack tight" style="gap:4px">
      <Text value={value} onChange={onChange} placeholder={placeholder} wrong={!!error} data-expr="" />
      {error && <span class="small err">{error}</span>}
    </div>
  );
}

export function VariableName({ value, onChange, placeholder = "none" }: { value: string; onChange: (v: string) => void; placeholder?: string }) {
  const id = "variables";
  return (
    <>
      <Text value={value} onChange={(v) => onChange(v.trim())} placeholder={placeholder} list={id} />
      <datalist id={id}>{variables(bot.doc.value!).filter((v) => !["last", "lang", "bot", "open", "channel"].includes(v)).map((v) => <option key={v} value={v} />)}</datalist>
    </>
  );
}

/** A list whose rows can be added and removed. */
export function Rows<T>({ items, onChange, blank, add, children, min = 0 }: {
  items: T[]; onChange: (items: T[]) => void; blank: () => T; add: string; min?: number; children: (item: T, set: (part: Partial<T>) => void, i: number) => ComponentChildren;
}) {
  return (
    <div class="stack tight">
      {items.map((item, i) => (
        <div class="rowbox" key={(item as any).id ?? i}>
          <div class="grow stack tight">{children(item, (part) => onChange(items.map((x, j) => (j === i ? { ...x, ...part } : x))), i)}</div>
          {items.length > min && <IconButton kind="bare" label="Remove" onClick={() => onChange(items.filter((_, j) => j !== i))}><Trash2 size={14} /></IconButton>}
        </div>
      ))}
      <div><Button onClick={() => onChange([...items, blank()])}><Plus size={14} />{add}</Button></div>
    </div>
  );
}

/** One phrase per line, kept as a list. */
export function Lines({ value, onChange, placeholder, rows = 4 }: { value: string[]; onChange: (v: string[]) => void; placeholder?: string; rows?: number }) {
  // Keep what is being typed, blank lines and all, and store only the filled ones.
  const [text, setText] = useState(value.join("\n"));
  const clean = (t: string) => t.split("\n").map((l) => l.trim()).filter(Boolean);
  useEffect(() => { if (clean(text).join("\n") !== value.join("\n")) setText(value.join("\n")); }, [value.join("\n")]);
  return <Text rows={rows} value={text} placeholder={placeholder} onChange={(t) => { setText(t); onChange(clean(t)); }} />;
}

export const mediaUrl = (ref: string) => `/api/v1/bots/${bot.id}/media/${ref.replace(/^(asset|vrm|audio|video|file):/, "")}`;

export async function upload(file: File): Promise<{ id: string; mime: string } | undefined> {
  return attempt(post(`/api/bots/${bot.id}/media?name=${encodeURIComponent(file.name)}`, file));
}

/** A picture, sound, video, file or web address. The prefix says how it is shown. */
export function Media({ value, onChange, kinds = "all" }: { value: string; onChange: (v: string) => void; kinds?: "all" | "image" }) {
  const [address, setAddress] = useState(false);
  const accept = kinds === "image" ? "image/png,image/jpeg,image/webp,image/gif" : "image/*,audio/*,video/*,application/pdf,.doc,.docx,.xls,.xlsx,.ppt,.pptx,.zip,.csv,.txt";
  const choose = async () => {
    const [file] = await pickFile(accept);
    const done = file && (await upload(file));
    if (!done) return;
    const kind = /^image\//.test(done.mime) ? "asset" : /^audio\//.test(done.mime) ? "audio" : /^video\//.test(done.mime) ? "video" : "file";
    if (kinds === "image" && kind !== "asset") return;
    onChange(`${kind}:${done.id}`);
  };
  const [, kind, rest] = /^(asset|audio|video|file):(.*)$/s.exec(value) ?? [null, "", value];
  const url = kind && !/^https?:|\{\{/.test(rest) ? mediaUrl(value) : rest;
  const seen = url && !url.includes("{{");
  if (!value && !address) return <div class="row wrap"><Button onClick={choose}><ImagePlus size={15} />{kinds === "image" ? "Add a picture" : "Add a file"}</Button><Button kind="bare" onClick={() => setAddress(true)}>Use an address</Button></div>;
  return (
    <div class="picture">
      {seen && (kind === "audio" ? <audio controls src={url} /> : kind === "video" ? <video controls src={url} /> : kind === "file" ? <a href={url} target="_blank" class="row"><FileText size={15} />Open the file</a> : <img src={url} alt="" />)}
      {(address || !kind || /^https?:|\{\{/.test(rest)) && (
        <div class="row">
          {kinds === "all" && <div style="width:104px;flex:none"><Select aria-label="Kind" value={kind || "asset"} options={[["asset", "Picture"], ["audio", "Sound"], ["video", "Video"], ["file", "File"]]} onChange={(k) => onChange(k === "asset" ? rest : `${k}:${rest}`)} /></div>}
          <div class="grow"><Text value={rest} placeholder="https://… or {{row.picture}}" aria-label="Address" onChange={(v) => onChange(!v.trim() ? "" : kind && kind !== "asset" ? `${kind}:${v.trim()}` : v.trim())} /></div>
        </div>
      )}
      <div class="row"><Button onClick={choose}>Change</Button><IconButton label="Remove" onClick={() => { setAddress(false); onChange(""); }}><X size={15} /></IconButton></div>
    </div>
  );
}

/** Short texts in the language being edited, such as things a visitor might ask. */
export function TextList({ path, value, add, placeholder }: { path: string[]; value: L10n[]; add: string; placeholder?: string }) {
  return (
    <Rows items={value} blank={() => ({})} add={add} onChange={(v) => bot.change({ path, value: v })}>
      {(t, _, i) => <Words rows={1} path={[...path, String(i)]} value={t} placeholder={placeholder} />}
    </Rows>
  );
}

export function FlowPick({ doc, value, onChange, without }: { doc: Bot; value: string; onChange: (v: string) => void; without?: string }) {
  const all = flowIds(doc).filter((f) => f !== MAIN && f !== without);
  if (!all.length) return <p class="dim small">This bot has only one flow so far. Add another with the flow list at the top left of the canvas.</p>;
  return <Select value={value} options={all.map((f): [string, string] => [f, flowName(doc, f)])} onChange={onChange} />;
}

export function Range({ label, value, onChange, low, high }: { label: string; value: number; onChange: (v: number) => void; low: string; high: string }) {
  return (
    <Field label={label} aside={<span class="dim">{Math.round(value * 100)}%</span>}>
      <input type="range" min="0.1" max="0.95" step="0.05" value={value} onInput={(e) => onChange(Number(e.currentTarget.value))} />
      <span class="row small dim"><span class="grow">{low}</span><span>{high}</span></span>
    </Field>
  );
}

/** A text with variables in it, or a calculation when it starts with `=`. */
export function Value({ value, onChange, placeholder, secret, rows }: { value: string; onChange: (v: string) => void; placeholder?: string; secret?: boolean; rows?: number }) {
  const box = useRef<HTMLDivElement>(null);
  const formula = value.startsWith("=");
  const error = useMistake(formula ? value.slice(1) : "");
  // One and the same field for both, so that it can be typed in while it turns from one into the other.
  return (
    <div class="stack tight" style="gap:4px">
      <div class={`words ${formula ? "calc" : ""}`} ref={box}><Text value={value} onChange={onChange} rows={rows} placeholder={placeholder} wrong={!!error} /><InsertVariable box={box} secret={secret} /></div>
      {error && <span class="small err">{error}</span>}
    </div>
  );
}

/** Variables and what goes into them. */
export function Assign({ items, onChange, placeholder = "=score + 1", names }: { items: any[]; onChange: (v: any[]) => void; placeholder?: string; names?: string[] }) {
  return (
    <Rows items={items} blank={() => ({ var: "", value: "" })} add="Another value" onChange={onChange}>
      {(x: any, put) => <>
        {names ? <Select value={x.var} options={names.map((n): [string, string] => [n, n])} onChange={(v) => put({ var: v })} aria-label="Column" /> : <VariableName value={x.var} onChange={(v) => put({ var: v })} placeholder="Variable" />}
        <Value value={String(x.value)} onChange={(value) => put({ value })} placeholder={placeholder} />
      </>}
    </Rows>
  );
}

const PARAMS: [string, string][] = [
  ["", "Text"], ["long", "Long text"], ["number", "Number"], ["date", "Date"], ["time", "Time"], ["yesno", "Yes or no"], ["email", "Email address"], ["choice", "One of these"], ["file", "File"], ["list", "List"], ["any", "Anything"],
];

/** Things that a flow has to be told, or that an agent has to find out. `path` also asks for what people see in web forms. */
export function Params({ value, onChange, path, add, placeholder = "group_size", about = "How many people are coming" }: { value: Param[]; onChange: (v: Param[]) => void; path?: string[]; add: string; placeholder?: string; about?: string }) {
  return (
    <Rows<Param> items={value} blank={() => ({ name: "", about: "" })} add={add} onChange={onChange}>
      {(p, put, i) => <>
        <div class="row wrap param">
          <div class="name"><Text value={p.name} onChange={(name) => put({ name: name.trim() })} placeholder={placeholder} aria-label="Name" /></div>
          <div class="kind"><Select aria-label="Kind" value={p.kind ?? ""} options={PARAMS} onChange={(kind) => put({ kind, ...(p.options?.length && [kind, p.kind].includes("list") ? { options: [] } : {}) })} /></div>
          <Toggle label="Has to be there" value={!!p.needed} onChange={(needed) => put({ needed })} />
        </div>
        <Text value={p.about ?? ""} onChange={(v) => put({ about: v })} placeholder={about} aria-label="What it is" />
        {p.kind === "choice" && <Choices value={p.options ?? []} onChange={(options) => put({ options })} />}
        {p.kind === "list" && <Field label="Each entry has" hint="Optional: its parts, with commas between them. Otherwise an entry can be anything."><Choices value={p.options ?? []} onChange={(options) => put({ options })} placeholder="item, count, price" /></Field>}
        {path && <details><summary class="small dim">In web forms</summary>
          <div class="stack tight" style="padding-top:8px">
            <Words rows={1} path={[...path, String(i), "label"]} value={p.label} placeholder={p.about || p.name || "What people see"} label="Question in web forms" />
            {p.kind === "choice" && (p.options ?? []).map((o, j) => <div class="pairrow" key={j}><span class="key clip">{o}</span><Words rows={1} path={[...path, String(i), "names", String(j)]} value={p.names?.[j]} placeholder={o} label={`What people see for ${o}`} /></div>)}
          </div>
        </details>}
      </>}
    </Rows>
  );
}

/** A few short values with commas between them. */
export function Choices({ value, onChange, placeholder = "adult, child, student" }: { value: string[]; onChange: (v: string[]) => void; placeholder?: string }) {
  const [text, setText] = useState(value.join(", "));
  const clean = (t: string) => t.split(",").map((x) => x.trim()).filter(Boolean);
  useEffect(() => { if (clean(text).join() !== value.join()) setText(value.join(", ")); }, [value.join()]);
  return <Text value={text} onChange={(t) => { setText(t); onChange(clean(t)); }} placeholder={placeholder} aria-label="Values, with commas between them" />;
}

/** One of the connections made in Settings: a model server, a database, a mailbox. */
export function ConnectionPick({ kind, value, onChange, none }: { kind: string; value: string; onChange: (v: string) => void; none?: string }) {
  const all = can.value.connections.filter((c) => c.kind === kind);
  const [what, page] = { chat: ["model server", "ai"], mcp: ["MCP server", "tools"], database: ["database", "tools"], mailbox: ["mailbox", "email"] }[kind] ?? [kind, "ai"];
  const missing = !!value && !all.some((c) => c.id === value);
  return (
    <>
      {(all.length > 0 || none !== undefined || missing) && <Select value={value} options={[...(none !== undefined ? [["", none] as [string, string]] : []), ...(missing ? [[value, `A ${what} that isn't here`] as [string, string]] : []), ...all.map((c): [string, string] => [c.id, c.enabled ? c.name : `${c.name} (off)`])]} onChange={onChange} />}
      {(!all.length && none === undefined) && <span class="hint">No {what} is connected yet. {isOwner.value ? <a href={`#/settings/${page}`}>Connect one</a> : "The person who runs OpenBot can connect one under Settings."}</span>}
    </>
  );
}

/** A JSON value edited as text. Changes count only while the text is valid. */
export function Json({ value, onChange, rows = 6, placeholder, empty }: { value: unknown; onChange: (v: any) => void; rows?: number; placeholder?: string; empty?: unknown }) {
  const pretty = (v: unknown) => (v === undefined || v === null || (empty !== undefined && JSON.stringify(v) === JSON.stringify(empty)) ? "" : typeof v === "string" ? v : JSON.stringify(v, null, 2));
  const [text, setText] = useState(() => pretty(value));
  const [error, setError] = useState("");
  const last = useRef(JSON.stringify(value));
  // Someone else changed it, or something else on the page did.
  useEffect(() => { const now = JSON.stringify(value); if (now !== last.current) { last.current = now; setText(pretty(value)); setError(""); } }, [JSON.stringify(value)]);
  return (
    <div class="stack tight" style="gap:4px">
      <Text rows={rows} value={text} placeholder={placeholder} wrong={!!error} onChange={(t) => {
        setText(t);
        try {
          // A template such as {{rows}} stands for a value of its own.
          const v = !t.trim() ? empty ?? null : /^\s*(\{\{|=)/.test(t) ? t.trim() : JSON.parse(t);
          last.current = JSON.stringify(v);
          onChange(v);
          setError("");
        } catch (e) {
          setError((e as Error).message);
        }
      }} />
      {error && <span class="small err">{error}</span>}
    </div>
  );
}

/** Marks that documents carry, to choose which ones a step reads. */
export function Labels({ value, onChange }: { value: string[]; onChange: (v: string[]) => void }) {
  return <Text value={value.join(", ")} onChange={(v) => onChange(v.split(",").map((x) => x.trim()).filter(Boolean))} placeholder="all documents" />;
}
