import { signal } from "@preact/signals";
import { X, Check, Copy } from "lucide-preact";
import type { ComponentChildren, JSX } from "preact";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";

// ---- Messages in the corner ----------------------------------------------------------------------

interface Toast { id: number; text: string; bad: boolean }
const toasts = signal<Toast[]>([]);
let serial = 0;

export function toast(text: string, bad = false) {
  const id = ++serial;
  toasts.value = [...toasts.value.filter((t) => t.text !== text), { id, text, bad }];
  setTimeout(() => close(id), bad ? 9000 : 3500);
}
const close = (id: number) => { toasts.value = toasts.value.filter((t) => t.id !== id); };

/** Runs something and says so if it fails. Returns undefined on failure. */
export async function attempt<T>(work: Promise<T> | (() => Promise<T>), done?: string): Promise<T | undefined> {
  try {
    const value = await (typeof work === "function" ? work() : work);
    if (done) toast(done);
    return value;
  } catch (e) {
    toast((e as Error).message, true);
  }
}

export function Toasts() {
  const box = useRef<HTMLDivElement>(null);
  // Showing it again puts it above a dialog that has opened since.
  useEffect(() => {
    const el = box.current as any;
    if (!el?.showPopover) return;
    if (el.matches(":popover-open")) el.hidePopover();
    if (toasts.value.length) el.showPopover();
  }, [toasts.value]);
  return (
    <div class="toasts" role="status" aria-live="polite" ref={box} popover="manual">
      {toasts.value.map((t) => (
        <div key={t.id} class={`toast ${t.bad ? "bad" : ""}`}>
          <span class="grow">{t.text}</span>
          <button class="btn bare icon" style="height:22px;min-height:0;width:22px" aria-label="Dismiss" onClick={() => close(t.id)}><X size={14} /></button>
        </div>
      ))}
    </div>
  );
}

// ---- Controls ------------------------------------------------------------------------------------

type ButtonProps = Omit<JSX.IntrinsicElements["button"], "icon"> & { kind?: "go" | "bad" | "bare"; on?: boolean; busy?: boolean };

export function Button({ kind, on, busy, class: cls, children, disabled, ...rest }: ButtonProps) {
  return (
    <button type="button" {...rest} disabled={disabled || busy} class={`btn ${kind ?? ""} ${on ? "on" : ""} ${cls ?? ""}`}>
      {busy ? "Working…" : children}
    </button>
  );
}

export function IconButton({ label, ...rest }: ButtonProps & { label: string }) {
  return <Button {...rest} class={`icon ${rest.class ?? ""}`} aria-label={label} title={label} />;
}

/** A labelled part of a form. Not a <label>, which would press the first button inside when its text is clicked. */
export function Field({ label, hint, aside, children }: { label?: ComponentChildren; hint?: ComponentChildren; aside?: ComponentChildren; children: ComponentChildren }) {
  const box = useRef<HTMLDivElement>(null);
  const [id] = useState(() => `f${uid()}`);
  const inputs = () => [...(box.current?.querySelectorAll<HTMLElement>("input, textarea, select") ?? [])];
  useEffect(() => {
    if (!label) return;
    // The label names the one box inside, or the whole group when there are several.
    const all = inputs();
    const single = all.length === 1 && !all[0].hasAttribute("aria-label");
    if (single) all[0].setAttribute("aria-labelledby", id);
    for (const [k, v] of [["role", "group"], ["aria-labelledby", id]]) single ? box.current!.removeAttribute(k) : box.current!.setAttribute(k, v);
  });
  return (
    <div class="field" ref={box}>
      {label && <span class="label" onClick={() => inputs()[0]?.focus()}><span id={id}>{label}</span>{aside && <span style="margin-left:auto">{aside}</span>}</span>}
      {children}
      {hint && <span class="hint">{hint}</span>}
    </div>
  );
}

interface TextProps {
  value: string;
  onChange: (v: string) => void;
  placeholder?: string;
  type?: string;
  rows?: number;
  wrong?: boolean;
  disabled?: boolean;
  list?: string;
  autoFocus?: boolean;
  onEnter?: () => void;
  "aria-label"?: string;
  lang?: string;
  dir?: string;
  id?: string;
  spellcheck?: boolean;
}

/** A text box that stays in charge of the caret while other people's edits arrive. */
export function Text({ value, onChange, rows, wrong, onEnter, autoFocus, ...rest }: TextProps) {
  const ref = useRef<any>(null);
  useEffect(() => {
    const el = ref.current;
    if (el && el.value !== value && document.activeElement !== el) el.value = value;
  }, [value]);
  useLayoutEffect(() => { if (autoFocus) ref.current?.focus(); }, []);
  const common: any = {
    ref,
    defaultValue: value,
    onInput: (e: any) => onChange(e.currentTarget.value),
    onBlur: (e: any) => { if (e.currentTarget.value !== value) e.currentTarget.value = value; },
    onKeyDown: (e: KeyboardEvent) => { if (onEnter && e.key === "Enter" && !e.shiftKey) { e.preventDefault(); onEnter(); } },
    spellcheck: false,
    "data-focus": autoFocus || undefined,
    ...rest,
  };
  return rows
    ? <textarea {...common} rows={rows} class={`area ${wrong ? "wrong" : ""}`} />
    : <input {...common} class={`input ${wrong ? "wrong" : ""}`} />;
}

export function Num({ value, onChange, min, max, step, ...rest }: { value: number; onChange: (n: number) => void; min?: number; max?: number; step?: number; "aria-label"?: string }) {
  return (
    <input class="input" type="number" value={value} min={min} max={max} step={step} {...rest}
      onChange={(e) => {
        const n = Number(e.currentTarget.value);
        if (Number.isFinite(n)) onChange(Math.min(max ?? Infinity, Math.max(min ?? -Infinity, n)));
      }} />
  );
}

export function Select({ value, options, onChange, ...rest }: { value: string; options: [string, string][]; onChange: (v: string) => void; "aria-label"?: string; disabled?: boolean }) {
  const known = options.some(([v]) => v === value);
  return (
    <select class="pick" value={value} onChange={(e) => onChange(e.currentTarget.value)} {...rest}>
      {!known && <option value={value}>{value || "Choose…"}</option>}
      {options.map(([v, label]) => <option key={v} value={v}>{label}</option>)}
    </select>
  );
}

export function Toggle({ value, onChange, label, hint, disabled }: { value: boolean; onChange: (v: boolean) => void; label: ComponentChildren; hint?: ComponentChildren; disabled?: boolean }) {
  return (
    <label class="check">
      <input type="checkbox" role="switch" checked={value} disabled={disabled} onChange={(e) => onChange(e.currentTarget.checked)} />
      <span>{label}{hint && <span class="hint">{hint}</span>}</span>
    </label>
  );
}

export function CopyText({ text, label = "Copy" }: { text: string; label?: string }) {
  const [done, setDone] = useState(false);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      // Clipboard access needs a secure page; this older way works everywhere.
      const area = Object.assign(document.createElement("textarea"), { value: text });
      document.body.append(area);
      area.select();
      document.execCommand("copy");
      area.remove();
    }
    setDone(true);
    setTimeout(() => setDone(false), 1500);
  };
  return <Button onClick={copy}>{done ? <Check size={14} /> : <Copy size={14} />}{done ? "Copied" : label}</Button>;
}

export function Snippet({ text }: { text: string }) {
  return (
    <div class="stack tight">
      <pre class="code">{text}</pre>
      <div class="row"><CopyText text={text} /></div>
    </div>
  );
}

export function Dialog({ title, onClose, children, footer, wide }: { title: ComponentChildren; onClose: () => void; children: ComponentChildren; footer?: ComponentChildren; wide?: boolean }) {
  const ref = useRef<HTMLDialogElement>(null);
  // At once, so that no letter typed right away gets lost. What is inside was not visible until now.
  useLayoutEffect(() => {
    ref.current!.showModal();
    (ref.current!.querySelector<HTMLElement>("[data-focus]") ?? ref.current!).focus();
  }, []);
  return (
    <dialog ref={ref} tabIndex={-1} class={wide ? "wide" : ""} onClose={(e) => { if (e.target === ref.current) onClose(); }} onCancel={(e) => { e.preventDefault(); onClose(); }}>
      <header><h2 class="grow">{title}</h2><IconButton kind="bare" label="Close" onClick={onClose}><X size={16} /></IconButton></header>
      <section class="stack">{children}</section>
      {footer && <footer>{footer}</footer>}
    </dialog>
  );
}

/** Asks before something that can't be undone. */
const asking = signal<{ title: string; text: string; action: string; done: (yes: boolean) => void } | null>(null);
export const confirm = (title: string, text: string, action: string) =>
  new Promise<boolean>((done) => { asking.value = { title, text, action, done: (yes) => { asking.value = null; done(yes); } }; });

export function Asking() {
  const a = asking.value;
  if (!a) return null;
  return (
    <Dialog title={a.title} onClose={() => a.done(false)}
      footer={<><Button onClick={() => a.done(false)}>Cancel</Button><Button kind="bad" onClick={() => a.done(true)}>{a.action}</Button></>}>
      <p>{a.text}</p>
    </Dialog>
  );
}

export interface MenuItem { label: string; icon?: ComponentChildren; bad?: boolean; run: () => void }
const menu = signal<{ x: number; y: number; items: (MenuItem | null)[] } | null>(null);
export const openMenu = (x: number, y: number, items: (MenuItem | null)[]) => { menu.value = { x, y, items }; };
export const menuUnder = (el: Element, items: (MenuItem | null)[]) => {
  const r = el.getBoundingClientRect();
  openMenu(r.left, r.bottom + 4, items);
};

export function Menus() {
  const ref = useRef<HTMLDivElement>(null);
  const m = menu.value;
  useEffect(() => {
    if (!m || !ref.current) return;
    const el = ref.current;
    const r = el.getBoundingClientRect();
    el.style.left = `${Math.max(8, Math.min(m.x, innerWidth - r.width - 8))}px`;
    el.style.top = `${Math.max(8, Math.min(m.y, innerHeight - r.height - 8))}px`;
    const back = document.activeElement as HTMLElement | null;
    el.querySelector("button")?.focus();
    const shut = (e: Event) => { if (!el.contains(e.target as globalThis.Node)) menu.value = null; };
    const key = (e: KeyboardEvent) => {
      const all = [...el.querySelectorAll("button")];
      const i = all.indexOf(document.activeElement as HTMLButtonElement);
      if (e.key === "Escape") { menu.value = null; back?.focus(); }
      else if (e.key === "ArrowDown") all[(i + 1) % all.length]?.focus();
      else if (e.key === "ArrowUp") all[(i - 1 + all.length) % all.length]?.focus();
      else return;
      e.preventDefault();
      e.stopPropagation();
    };
    const timer = setTimeout(() => addEventListener("pointerdown", shut, true));
    addEventListener("keydown", key, true);
    return () => { clearTimeout(timer); removeEventListener("pointerdown", shut, true); removeEventListener("keydown", key, true); };
  }, [m]);
  if (!m) return null;
  return (
    <div ref={ref} class="menu" role="menu" style={`left:${m.x}px;top:${m.y}px`}>
      {m.items.map((item, i) => item
        ? <button key={i} type="button" role="menuitem" class={item.bad ? "bad" : ""} onClick={() => { menu.value = null; item.run(); }}>{item.icon}{item.label}</button>
        : <hr key={i} />)}
    </div>
  );
}

// ---- Small helpers -------------------------------------------------------------------------------

export const mb = (n: number) => n >= 2 ** 30 ? `${(n / 2 ** 30).toFixed(1)} GB` : n >= 2 ** 20 ? `${(n / 2 ** 20).toFixed(n < 2 ** 24 ? 1 : 0)} MB` : `${Math.max(1, Math.round(n / 1024))} KB`;

export function ago(unix: number) {
  const s = Date.now() / 1000 - unix;
  if (s < 60) return "just now";
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
  return new Date(unix * 1000).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });
}

/** " by Meera", or nothing for whoever sits at the computer OpenBot runs on. */
export const by = (who?: string) => (who && who !== "This computer" ? ` by ${who}` : "");

export const count = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

export const uid = () => Math.random().toString(36).slice(2, 9);

export function useLoad<T>(load: () => Promise<T>, deps: unknown[] = []): [T | undefined, () => void, string] {
  const [value, set] = useState<T>();
  const [error, setError] = useState("");
  const asked = useRef(0);
  const shown = useRef(0);
  const run = () => {
    const mine = ++asked.current;
    // A slow answer to an earlier question must not replace a newer one.
    const show = (put: () => void) => { if (mine > shown.current) { shown.current = mine; put(); } };
    return load().then((v) => show(() => { set(v); setError(""); }), (e) => show(() => setError(e.message)));
  };
  useEffect(() => { run(); }, deps);
  return [value, run, error];
}

/** Follows a value once it stops changing, so that a search doesn't start at every letter. */
export function useSettled<T>(value: T): T {
  const [settled, set] = useState(value);
  useEffect(() => { const t = setTimeout(() => set(value), 250); return () => clearTimeout(t); }, [value]);
  return settled;
}

export function pickFile(accept: string, multiple = false): Promise<File[]> {
  return new Promise((done) => {
    const input = Object.assign(document.createElement("input"), { type: "file", accept, multiple, hidden: true });
    const finish = () => { input.remove(); done([...(input.files ?? [])]); };
    input.onchange = finish;
    input.oncancel = finish;
    document.body.append(input); // WebKit loses the choice when the input isn't on the page.
    input.click();
  });
}
