// Offers values and functions by name while authors write formulas, and shows what comes out of them.
import { render } from "preact";
import { useEffect } from "preact/hooks";
import { bot } from "../lib/doc";
import { get, post } from "../lib/net";
import { KNOWN, variables } from "./nodes";
import { can, known } from "./state";

interface Fn { name: string; form: string; about: string; try?: string; gives?: unknown }
interface Offer { name: string; about?: string; value?: unknown; fn?: Fn }
type Box = HTMLInputElement | HTMLTextAreaElement;
/** Where someone writes: the field, the whole formula, the name before the caret, and whether it stands in `{{…}}`. */
interface Place { el: Box; expr: string; before: string; word: string; braces: boolean }
interface Result { value?: unknown; problem?: string; unknown?: string }

const NAME = /[\p{L}_][\p{L}\p{M}\p{N}_]*(?:\.[\p{L}\p{M}\p{N}_]*)*$/u;
let functions: Fn[] = [];

/** Whether a text ends inside quotes, where nothing is a name. */
function quoted(text: string) {
  let open = "";
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (open && c === "\\") i++;
    else if (open) open = c === open ? "" : open;
    else if (c === '"' || c === "'") open = c;
  }
  return !!open;
}

function placeOf(target: EventTarget | null): Place | null {
  const el = target instanceof HTMLTextAreaElement || (target instanceof HTMLInputElement && target.type === "text") ? target : null;
  const caret = el?.selectionStart ?? null;
  if (!el || caret === null || caret !== el.selectionEnd || el.readOnly) return null;
  const all = el.value.slice(0, caret);
  const open = all.lastIndexOf("{{");
  const braces = open >= 0 && !all.slice(open).includes("}}");
  // In JSON, a formula is a text that starts with an equals sign.
  const inside = !braces && /^\s*[[{]/.test(el.value) ? all.match(/"=(?:[^"\\]|\\.)*$/) : null;
  const from = braces ? open + 2 : inside ? inside.index! + 2 : el.dataset.expr !== undefined ? 0 : /^\s*=/.test(all) ? all.indexOf("=") + 1 : -1;
  if (from < 0) return null;
  const before = all.slice(from);
  const rest = el.value.slice(from);
  const end = braces ? rest.indexOf("}}") : inside ? rest.search(/(?<!\\)"/) : -1;
  const plain = (t: string) => (inside ? t.replace(/\\(["\\])/g, "$1") : t);
  if (before.trimStart().startsWith("js:") || quoted(plain(before))) return null;
  return { el, expr: plain(end >= 0 ? rest.slice(0, end) : rest), before, word: before.match(NAME)?.[0] ?? "", braces };
}

const isMap = (v: unknown): v is Record<string, any> => !!v && typeof v === "object" && !Array.isArray(v);
const dig = (v: unknown, path: string[]) => path.reduce<any>((v, k) => (isMap(v) ? v[k] : undefined), v);

/** Names that only count where the field is, such as the input of a tool. */
function around(el: Element): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (let e = el.closest<HTMLElement>("[data-known]"); e; e = e.parentElement?.closest<HTMLElement>("[data-known]") ?? null) Object.assign(out, { ...JSON.parse(e.dataset.known!), ...out });
  return out;
}

/** What a name in a formula stands for, as far as it is known here. */
function values(p: Place): Record<string, unknown> {
  const all: Record<string, unknown> = { ...known.peek(), ...around(p.el) };
  // Inside `filter(rows, it.` the name `it` is one of the rows.
  const list = [...p.before.matchAll(/\b(?:filter|map|find|any|all|count|sort_by)\(\s*([\p{L}\p{M}\p{N}_.]+)\s*,/gu)].at(-1);
  const rows = list && dig(all, list[1].split("."));
  if (Array.isArray(rows) && rows.length) all.it = rows[0];
  return all;
}

function offers(p: Place): Offer[] {
  // Everything there is, for someone who begins; after that only what fits the letters.
  if (!p.word && p.before.trim()) return [];
  const path = p.word.split(".");
  const last = path.pop()!.toLowerCase();
  const all = values(p);
  const list: Offer[] = [];
  if (path[0] === "secret") list.push(...can.peek().secrets.map((name) => ({ name, about: "kept in Settings" })));
  else if (path.length) list.push(...Object.entries(dig(all, path) ?? {}).filter(() => isMap(dig(all, path))).map(([name, value]) => ({ name, value })));
  else {
    const doc = bot.doc.peek();
    const names = [...new Set([...Object.keys(around(p.el)), ...(all.it !== undefined ? ["it"] : []), ...(doc ? variables(doc) : []), ...Object.keys(known.peek()).filter((k) => !k.startsWith("#"))])];
    list.push(...names.map((name) => ({ name, value: dig(all, name.split(".")), about: KNOWN.find((k) => k[0] === name)?.[1] })));
    if (p.word || !p.braces) list.push(...functions.map((fn) => ({ name: fn.name, about: fn.about, fn })));
  }
  const rank = (o: Offer) => { const n = o.name.toLowerCase(); return n.startsWith(last) ? 0 : n.includes(last) ? 1 : 2; };
  const found = list.filter((o) => rank(o) < 2).sort((a, b) => rank(a) - rank(b)).slice(0, 60);
  return found.length === 1 && found[0].name.toLowerCase() === last ? [] : found;
}

const short = (v: unknown) => {
  const t = typeof v === "string" ? v : JSON.stringify(v) ?? "";
  return t.length > 60 ? `${t.slice(0, 60)}…` : t;
};

function Popup({ list, on, gives, choose }: { list: Offer[]; on: number; gives: Result | null; choose: (o: Offer) => void }) {
  const it = list[on];
  return (
    <>
      {list.length > 0 && (
        <div role="listbox" id="hints" aria-label="Suggestions">
          {list.map((o, i) => (
            <div role="option" id={`hint-${i}`} key={(o.fn ? "f " : "v ") + o.name} aria-selected={i === on} class={i === on ? "on" : ""} onMouseDown={(e) => { e.preventDefault(); choose(o); }}>
              <b>{o.fn ? o.fn.form : o.name}</b><span>{o.value !== undefined && o.value !== null ? short(o.value) : o.fn ? "" : o.about}</span>
            </div>
          ))}
        </div>
      )}
      {it?.fn && <p>{it.fn.about.replaceAll("`", "")}{it.fn.try && it.fn.gives !== undefined && <><br /><code>{it.fn.try}</code> gives <code>{short(it.fn.gives)}</code></>}</p>}
      {!it && gives && <p class={gives.problem ? "err" : "gives"} role="status">{gives.unknown ? <span class="dim">“{gives.unknown}” has no value yet. Try the bot up to here to see what comes out.</span> : gives.problem ?? <>= {short(gives.value)}</>}</p>}
    </>
  );
}

/** Mounted once. It follows whatever field someone writes in. */
export function Suggestions() {
  useEffect(() => {
    const host = document.createElement("div");
    host.className = "hints";
    let at: Place | null = null;
    let list: Offer[] = [];
    let on = 0;
    let moved = false;
    let chosen = false;
    let gives: Result | null = null;
    let timer = 0;

    const draw = () => {
      const el = at?.el;
      if (!el || (!list.length && !gives)) {
        host.remove();
        document.querySelectorAll("[aria-activedescendant^='hint-']").forEach((x) => { x.removeAttribute("aria-activedescendant"); x.removeAttribute("aria-controls"); });
        return;
      }
      render(<Popup list={list} on={on} gives={gives} choose={accept} />, host);
      // Inside a dialog, because nothing outside of it can be used while it is open.
      const into = el.closest("dialog") ?? document.body;
      if (host.parentNode !== into) into.append(host);
      const r = el.getBoundingClientRect();
      const row = parseFloat(getComputedStyle(el).lineHeight) || 20;
      const line = el instanceof HTMLTextAreaElement ? r.top + 8 + el.value.slice(0, el.selectionStart!).split("\n").length * row - el.scrollTop : r.bottom;
      const low = Math.min(line, r.bottom) + 3;
      host.style.left = `${Math.max(8, Math.min(r.left, innerWidth - host.offsetWidth - 8))}px`;
      host.style.top = `${low + host.offsetHeight > innerHeight - 8 ? Math.max(8, r.top - host.offsetHeight - 3) : low}px`;
      host.querySelector(".on")?.scrollIntoView({ block: "nearest" });
      if (list.length) { el.setAttribute("aria-controls", "hints"); el.setAttribute("aria-activedescendant", `hint-${on}`); }
      else { el.removeAttribute("aria-controls"); el.removeAttribute("aria-activedescendant"); }
    };
    const close = () => { clearTimeout(timer); at = null; list = []; gives = null; draw(); };
    const look = (target: EventTarget | null, typing: boolean) => {
      clearTimeout(timer);
      const p = (at = placeOf(target));
      if (!p) return close();
      list = typing && !chosen ? offers(p) : [];
      on = 0;
      moved = chosen = false;
      const seen = values(p);
      if (!p.expr.trim() || !Object.keys(seen).length) gives = null;
      else timer = window.setTimeout(async () => {
        const r = await post("/api/expression", { expr: p.expr, values: seen }).catch(() => null);
        if (at !== p) return;
        gives = r && !r.error && (r.problem || r.unknown || r.value !== undefined) ? r : null;
        draw();
      }, 250);
      draw();
    };
    const accept = (o: Offer) => {
      const { el, word, braces } = at!;
      const caret = el.selectionStart!;
      const call = o.fn && el.value[caret] !== "(";
      const shut = braces && !/^[^{]*}}/.test(el.value.slice(caret)) ? "}}" : "";
      el.setRangeText(o.name + (call ? "()" : "") + shut, caret - word.split(".").at(-1)!.length, caret, "end");
      // Between the brackets of a function, if it takes anything.
      if (call && !o.fn!.form.endsWith("()")) el.setSelectionRange(el.selectionEnd! - shut.length - 1, el.selectionEnd! - shut.length - 1);
      chosen = true;
      el.dispatchEvent(new Event("input", { bubbles: true }));
    };

    const typed = (e: Event) => look(e.target, !(e as InputEvent).isComposing);
    const click = (e: Event) => { if (!host.contains(e.target as Node)) look(e.target, false); };
    const key = (e: KeyboardEvent) => {
      if (!at || e.target !== at.el) return;
      if (!list.length) {
        if (e.key === "Escape" && gives) { gives = null; draw(); }
        else if (["ArrowLeft", "ArrowRight", "Home", "End"].includes(e.key)) requestAnimationFrame(() => look(at?.el ?? null, false));
        return;
      }
      if (e.key === "ArrowDown" || e.key === "ArrowUp") { on = (on + (e.key === "ArrowDown" ? 1 : list.length - 1)) % list.length; moved = true; draw(); }
      else if ((e.key === "Enter" || e.key === "Tab") && !e.shiftKey && (at.word || moved)) accept(list[on]);
      else if (e.key === "Escape") { list = []; draw(); }
      else {
        if (["ArrowLeft", "ArrowRight", "Home", "End"].includes(e.key)) { list = []; draw(); }
        return;
      }
      e.preventDefault();
      e.stopImmediatePropagation();
    };
    const away = (e: FocusEvent) => { if (at && e.target === at.el) close(); };
    // A long formula scrolls inside its own field.
    const scrolled = (e: Event) => { if (at && e.target !== at.el && !host.contains(e.target as Node)) close(); };
    get("/api/functions").then((g: { list: Fn[] }[]) => { functions = g.flatMap((x) => x.list); }, () => {});
    addEventListener("input", typed, true);
    addEventListener("click", click, true);
    addEventListener("keydown", key, true);
    addEventListener("focusout", away, true);
    addEventListener("scroll", scrolled, true);
    addEventListener("resize", close);
    return () => {
      close();
      removeEventListener("input", typed, true);
      removeEventListener("click", click, true);
      removeEventListener("keydown", key, true);
      removeEventListener("focusout", away, true);
      removeEventListener("scroll", scrolled, true);
      removeEventListener("resize", close);
    };
  }, []);
  return null;
}
