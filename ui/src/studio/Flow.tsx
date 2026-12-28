import { signal, useSignal } from "@preact/signals";
import {
  Activity, ClipboardPaste, Copy, CornerDownRight, Map as MapIcon, Maximize, MessageSquareText, Minus, OctagonPause, Pin, Plus, Power, Redo2, Search, StickyNote, Trash2, Undo2, Wand2, Workflow,
} from "lucide-preact";
import { memo } from "preact/compat";
import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import { Rich } from "../chat/said";
import { bot } from "../lib/doc";
import { get } from "../lib/net";
import type { Bot, Kind, Node, Note } from "../lib/types";
import { attempt, IconButton, openMenu, Text, toast, uid } from "../lib/ui";
import { addNear, addStep, bounds, connect, extract, GRID, inFlow, pasteSteps, removeSteps, sizeOf, snap, spare, taken, tidy, wire } from "./flowkit";
import { Flows } from "./Flows";
import { ADDABLE, flowName, flowOf, GROUPS, hasPreview, HEAD, height, KINDS, type Port, ports, portY, preview, W } from "./nodes";
import { beside, editing, flow, held, issues, lit, MAIN, passed, remarks, running, selected, stops, testing, traffic } from "./state";
import "./flow.css";

const COLORS = ["amber", "blue", "green", "red", "purple", "dim"];
/** Where the box for choosing a new step is open. */
export const adding = signal<{ x: number; y: number; at?: { x: number; y: number }; from?: { node: string; port: string } } | null>(null);
const mapOn = signal(localStorage.getItem("openbot-map") !== "off");

const short = (n: number) => (n >= 10_000 ? `${Math.round(n / 1000)}k` : n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n));

const Step = memo(function Step({ n, doc, lang, on, active, stopped, problem, people, wired, visits, notes, stop, went }: {
  n: Node; doc: Bot; lang: string; on: boolean; active: boolean; stopped: boolean; problem: string; people: string; wired: string; visits?: number; notes: number; stop: boolean; went: string;
}) {
  const k = KINDS[n.type];
  const list = ports(n, lang, doc);
  const Icon = k.icon;
  return (
    <div class={`step ${on ? "on" : ""} ${active ? "active" : ""} ${stopped ? "stopped" : ""} ${n.off ? "off" : ""}`} data-node={n.id} tabIndex={0} role="button" title={n.note || undefined} aria-label={`${n.title || k.name}. ${preview(n, lang, doc)}${n.off ? ". Switched off" : ""}`}
      style={`left:${n.x}px;top:${n.y}px;width:${W}px;height:${height(n, list.length)}px;--c:${k.color}`}>
      {n.type !== "start" && <span class="in" style={`top:${HEAD / 2}px`} />}
      {stop && <span class="stop" title="The test stops before this step" />}
      <div class="head"><Icon size={14} color={k.color} /><b class="clip grow">{n.title || k.name}</b>
        {n.pin !== undefined && n.pin !== null && <span title="Gives its example answer while you test"><Pin size={12} color="var(--purple)" /></span>}
        {n.off && <span title="Switched off"><Power size={12} color="var(--dim)" /></span>}
        {went && <span class={`went ${went.startsWith("!") ? "bad" : ""}`} title={went.startsWith("!") ? "Failed the last time" : "Passed the last time"}>{went.replace("!", "")}</span>}
        {visits !== undefined && <span class="visits" title={`${visits} visits`}>{short(visits)}</span>}
        {notes > 0 && <span class="remark" title={`${notes} comment${notes > 1 ? "s" : ""}`}><MessageSquareText size={12} />{notes}</span>}
        {people && <span class="who" title={`${people} is here`}>{people.slice(0, 1).toUpperCase()}</span>}
        {problem && <span class={`flag ${problem}`} title={problem === "bad" ? "Has a problem" : "Has a warning"} />}
      </div>
      {hasPreview(n) && <div class="text" dir="auto">{preview(n, lang, doc)}</div>}
      {list.map((p: Port) => (
        <div class={`port ${p.quiet ? "quiet" : ""}`} key={p.id}>
          <span class="clip" dir="auto">{p.label}</span>
          <i data-port={p.id} class={wired.includes(`|${p.id}|`) ? "used" : ""} title="Drag to the next step" />
        </div>
      ))}
    </div>
  );
});

function Sticker({ id, note, writing, onWrite }: { id: string; note: Note; writing: boolean; onWrite: (id: string) => void }) {
  const box = useRef<HTMLTextAreaElement>(null);
  useEffect(() => { if (writing) box.current?.focus(); }, [writing]);
  return (
    <div class="sticker" data-note={id} style={`left:${note.x}px;top:${note.y}px;width:${note.w}px;height:${note.h}px;--c:var(--${note.color})`} onDblClick={(e) => { e.stopPropagation(); onWrite(id); }}>
      {writing
        ? <textarea ref={box} value={note.text} maxLength={4000} aria-label="Note" onInput={(e) => bot.change({ path: ["notes", id, "text"], value: e.currentTarget.value })} onBlur={() => onWrite("")} onKeyDown={(e) => { if (e.key === "Escape") onWrite(""); }} />
        : <div class="words" dir="auto">{note.text ? <Rich text={note.text} links /> : <span class="dim">Double-click to write</span>}</div>}
      <i data-grip={id} title="Drag to resize" />
    </div>
  );
}

export function Flow({ doc }: { doc: Bot }) {
  const box = useRef<HTMLDivElement>(null);
  const view = useSignal({ x: 40, y: 40, k: 1 });
  const moving = useSignal<{ dx: number; dy: number; ids: string[] } | null>(null);
  const noting = useSignal<{ id: string; dx: number; dy: number; dw: number; dh: number } | null>(null);
  const writing = useSignal("");
  const band = useSignal<{ x: number; y: number; w: number; h: number } | null>(null);
  const cable = useSignal<{ from: string; port: string; x1: number; y1: number; x2: number; y2: number } | null>(null);
  const edge = useSignal("");
  const lang = editing.value;
  const here = flow.value;
  const nodes = useMemo(() => inFlow(doc, here), [doc.nodes, here]);
  const notes = Object.entries(doc.notes ?? {}).filter(([, n]) => flowOf(n) === here);

  const toWorld = (cx: number, cy: number) => {
    const r = box.current!.getBoundingClientRect();
    const v = view.peek();
    return { x: (cx - r.left - v.x) / v.k, y: (cy - r.top - v.y) / v.k };
  };
  const middle = () => {
    const r = box.current!.getBoundingClientRect();
    return toWorld(r.left + r.width / 2 - W / 2, r.top + r.height / 2 - 60);
  };

  /** Shows the whole flow, or from its start when that would make it too small to read. */
  const open = () => {
    const r = box.current?.getBoundingClientRect();
    const d = bot.doc.peek();
    if (!r || !d) return;
    const all = inFlow(d, flow.peek());
    const b = bounds(d, all, lang, Object.values(d.notes ?? {}).filter((n) => flowOf(n) === flow.peek()));
    const least = 0.6;
    if (!b || Math.min((r.width - 80) / b.w, (r.height - 110) / b.h) >= least) return fit();
    const first = all.reduce((a, n) => (n.x < a.x ? n : a), all[0]);
    const across = b.w * least < r.width - 80, down = b.h * least < r.height - 110;
    view.value = {
      k: least,
      x: across ? (r.width - b.w * least) / 2 - b.x * least : 40 - first.x * least,
      y: down ? Math.max(56, (r.height - b.h * least) / 2) - b.y * least : Math.min(56 + (first.y - b.y) * least, r.height / 2 - 40) - first.y * least,
    };
  };
  const fit = (only?: string[]) => {
    const r = box.current?.getBoundingClientRect();
    const d = bot.doc.peek();
    if (!r || !d) return;
    const all = inFlow(d, flow.peek()).filter((n) => !only || only.includes(n.id));
    const extra = only ? [] : Object.values(d.notes ?? {}).filter((n) => flowOf(n) === flow.peek());
    const b = bounds(d, all, lang, extra);
    if (!b) return;
    const k = Math.min(1, Math.max(0.2, Math.min((r.width - 80) / b.w, (r.height - 110) / b.h)));
    view.value = { k, x: (r.width - b.w * k) / 2 - b.x * k, y: Math.max(56, (r.height - b.h * k) / 2) - b.y * k };
  };
  // Opening the test chat takes room away, so show everything again.
  useEffect(() => {
    open();
    const want = selected.peek().length === 1 ? selected.peek()[0] : testing.peek() ? held.peek() || lit.peek().node : "";
    const n = bot.doc.peek()?.nodes[want];
    if (n && flowOf(n) === here) follow(want);
  }, [doc.id, testing.value, running.value, here]);
  // A flow that was deleted by someone else.
  useEffect(() => { if (here !== MAIN && !doc.flows?.[here]) flow.value = MAIN; }, [doc.flows, here]);

  // Bring a step into sight when it was chosen from a list, or when a test reaches it.
  const follow = (id?: string) => {
    const d = bot.doc.peek();
    const n = d?.nodes[id ?? ""];
    if (!n) return;
    if (flowOf(n) !== flow.peek()) {
      flow.value = flowOf(n);
      return;
    }
    const [r, v] = [box.current?.getBoundingClientRect(), view.peek()];
    if (!r) return;
    const [x, y, w, h] = [n.x * v.k + v.x, n.y * v.k + v.y, W * v.k, sizeOf(d!, n, lang).h * v.k];
    if (x + w > 20 && y + h > 60 && x < r.width - 20 && y < r.height - 20) return;
    view.value = { ...v, x: r.width / 2 - (n.x + W / 2) * v.k, y: r.height / 2 - (n.y + 60) * v.k };
  };
  useEffect(() => { if (selected.value.length === 1) follow(selected.value[0]); }, [selected.value]);
  useEffect(() => { follow(lit.value.node); }, [lit.value.at]);
  useEffect(() => { follow(held.value); }, [held.value]);

  const zoom = (factor: number, cx?: number, cy?: number) => {
    const r = box.current!.getBoundingClientRect();
    const v = view.peek();
    const k = Math.min(1.6, Math.max(0.15, v.k * factor));
    const [px, py] = [(cx ?? r.left + r.width / 2) - r.left, (cy ?? r.top + r.height / 2) - r.top];
    view.value = { k, x: px - ((px - v.x) / v.k) * k, y: py - ((py - v.y) / v.k) * k };
  };

  const choose = (ids: string[]) => {
    selected.value = ids;
    edge.value = "";
    bot.at(ids.length === 1 ? ids[0] : "");
  };

  const add = (type: Kind, at?: { x: number; y: number }, from?: { node: string; port: string }) => {
    const d = bot.doc.peek()!;
    // Without a place of its own it goes after the chosen step, or where the flow has its only open end.
    const mine = inFlow(d, here);
    const ends = selected.peek().length === 1 ? mine.filter((n) => n.id === selected.peek()[0]) : mine.filter((n) => spare(d, n, lang));
    const before = ends.length === 1 ? ends[0] : undefined;
    const made = at ? addStep(d, type, here, at.x, at.y - HEAD / 2, from) : addNear(d, type, here, middle(), before, lang);
    bot.change(...made.ops);
    choose([made.id]);
  };
  const openAdd = (cx: number, cy: number, from?: { node: string; port: string }) => { adding.value = { x: cx, y: cy, at: toWorld(cx, cy), from }; };
  const addNote = (x: number, y: number) => {
    const id = `n${uid()}`;
    bot.change({ path: ["notes", id], value: { ...(here === MAIN ? {} : { flow: here }), x: snap(x), y: snap(y), w: 240, h: 120, text: "", color: "amber" } });
    writing.value = id;
  };

  const remove = () => {
    if (edge.peek()) {
      bot.change({ path: ["edges", edge.peek()] });
      edge.value = "";
      return;
    }
    const ops = removeSteps(bot.doc.peek()!, selected.peek());
    if (!ops.length) return;
    bot.change(...ops);
    choose([]);
  };
  const copy = () => { const c = taken(bot.doc.peek()!, selected.peek()); if (c.nodes.length) localStorage.setItem("openbot-clip", JSON.stringify(c)); };
  const paste = (clip = localStorage.getItem("openbot-clip")) => {
    if (!clip) return;
    try {
      const made = pasteSteps(JSON.parse(clip), flow.peek());
      if (made.ops.length) { bot.change(...made.ops); choose(made.ids); }
    } catch { /* not ours */ }
  };
  const duplicate = () => paste(JSON.stringify(taken(bot.doc.peek()!, selected.peek())));
  const makeFlow = () => {
    const made = extract(bot.doc.peek()!, selected.peek(), "New flow", lang);
    if (typeof made === "string") return toast(made, true);
    bot.change(...made.ops);
    choose([made.id]);
  };
  const arrangeAll = () => {
    bot.change(...tidy(bot.doc.peek()!, here, lang));
    requestAnimationFrame(() => fit());
  };
  const toggleStop = (id: string) => { stops.value = stops.peek().includes(id) ? stops.peek().filter((x) => x !== id) : [...stops.peek(), id]; };

  const showTraffic = async () => {
    if (traffic.peek()) { traffic.value = null; return; }
    const r = await attempt(get(`/api/bots/${doc.id}/stats?days=30`));
    if (!r) return;
    if (!Object.keys(r.totals.step ?? {}).length) return toast("Nobody has used the published bot in the last 30 days.");
    traffic.value = { days: 30, wires: r.totals.wire ?? {}, steps: r.totals.step ?? {} };
  };

  // ---- Pointer -----------------------------------------------------------------------------------

  const fingers = useRef(new Map<number, { x: number; y: number }>());
  const letGo = useRef<() => void>(() => {});

  /** Two fingers zoom and move the canvas together. */
  const pinch = () => {
    const [a, b] = [...fingers.current.keys()];
    const spot = () => {
      const [p, q] = [fingers.current.get(a)!, fingers.current.get(b)!];
      return { x: (p.x + q.x) / 2, y: (p.y + q.y) / 2, d: Math.hypot(p.x - q.x, p.y - q.y) || 1 };
    };
    const r = box.current!.getBoundingClientRect();
    const [from, v] = [spot(), view.peek()];
    const move = (m: PointerEvent) => {
      if (!fingers.current.has(m.pointerId)) return;
      fingers.current.set(m.pointerId, { x: m.clientX, y: m.clientY });
      const to = spot();
      const k = Math.min(1.6, Math.max(0.15, (v.k * to.d) / from.d));
      view.value = { k, x: to.x - r.left - ((from.x - r.left - v.x) / v.k) * k, y: to.y - r.top - ((from.y - r.top - v.y) / v.k) * k };
    };
    const end = () => {
      fingers.current.clear();
      removeEventListener("pointermove", move);
      removeEventListener("pointerup", end);
      removeEventListener("pointercancel", end);
    };
    addEventListener("pointermove", move);
    addEventListener("pointerup", end);
    addEventListener("pointercancel", end);
  };

  const down = (e: PointerEvent) => {
    const target = e.target as Element;
    if (target.closest(".tools, .minimap, textarea")) return;
    if (writing.peek()) writing.value = "";
    if (e.pointerType === "touch") {
      fingers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
      if (fingers.current.size === 2) {
        letGo.current();
        return pinch();
      }
    }
    const el = box.current!;
    const start = { x: e.clientX, y: e.clientY };
    const v0 = view.peek();
    const port = target.closest("[data-port]");
    const node = target.closest<HTMLElement>("[data-node]")?.dataset.node;
    const grip = target.closest<HTMLElement>("[data-grip]")?.dataset.grip;
    const note = target.closest<HTMLElement>("[data-note]")?.dataset.note;
    const pan = e.button === 1 || (e.button === 0 && !node && !port && !note && !e.shiftKey);
    if (e.button > 1) return;
    let moved = false;
    let onMove: (m: PointerEvent) => void;
    let onUp: (m: PointerEvent) => void = () => {};

    if (port && node && e.button === 0) {
      const d = bot.doc.peek()!;
      const n = d.nodes[node];
      const id = port.getAttribute("data-port")!;
      const i = ports(n, lang, d).findIndex((p) => p.id === id);
      const from = { x: n.x + W, y: n.y + portY(n, i) };
      onMove = (m) => {
        const w = toWorld(m.clientX, m.clientY);
        cable.value = { from: node, port: id, x1: from.x, y1: from.y, x2: w.x, y2: w.y };
      };
      onUp = (m) => {
        cable.value = null;
        const over = document.elementFromPoint(m.clientX, m.clientY)?.closest<HTMLElement>("[data-node]")?.dataset.node;
        if (over && bot.doc.peek()!.nodes[over].type !== "start") bot.change(...connect(bot.doc.peek()!, node, id, over));
        else if (!over) openAdd(m.clientX, m.clientY, { node, port: id });
      };
    } else if (note && e.button === 0) {
      choose([]);
      onMove = (m) => {
        const [dx, dy] = [snap((m.clientX - start.x) / v0.k), snap((m.clientY - start.y) / v0.k)];
        if (moved) noting.value = grip ? { id: note, dx: 0, dy: 0, dw: dx, dh: dy } : { id: note, dx, dy, dw: 0, dh: 0 };
      };
      onUp = () => {
        const [m, n] = [noting.peek(), bot.doc.peek()!.notes?.[note]];
        noting.value = null;
        if (m && n) bot.change({ path: ["notes", note], value: { ...n, x: n.x + m.dx, y: n.y + m.dy, w: Math.max(100, n.w + m.dw), h: Math.max(60, n.h + m.dh) } });
      };
    } else if (node && e.button === 0) {
      const had = selected.peek().includes(node);
      if (e.shiftKey || e.ctrlKey || e.metaKey) {
        choose(had ? selected.peek().filter((x) => x !== node) : [...selected.peek(), node]);
        return;
      }
      if (!had) choose([node]);
      const ids = selected.peek();
      onMove = (m) => {
        const [dx, dy] = [(m.clientX - start.x) / v0.k, (m.clientY - start.y) / v0.k];
        if (moved) moving.value = { dx: snap(dx), dy: snap(dy), ids };
      };
      onUp = () => {
        const m = moving.peek();
        moving.value = null;
        const d = bot.doc.peek()!;
        if (m && (m.dx || m.dy)) {
          bot.change(...ids.filter((id) => d.nodes[id]).flatMap((id) => [
            { path: ["nodes", id, "x"], value: snap(d.nodes[id].x + m.dx) }, { path: ["nodes", id, "y"], value: snap(d.nodes[id].y + m.dy) },
          ]));
        } else if (!moved && had) {
          choose([node]);
        }
      };
    } else if (pan) {
      if (e.button === 0 && !(target as SVGElement).closest?.("[data-edge]")) choose([]);
      el.classList.add("panning");
      onMove = (m) => { view.value = { ...v0, x: v0.x + m.clientX - start.x, y: v0.y + m.clientY - start.y }; };
      onUp = () => el.classList.remove("panning");
    } else {
      const a = toWorld(start.x, start.y);
      onMove = (m) => {
        const b = toWorld(m.clientX, m.clientY);
        const r = { x: Math.min(a.x, b.x), y: Math.min(a.y, b.y), w: Math.abs(a.x - b.x), h: Math.abs(a.y - b.y) };
        band.value = r;
        const d = bot.doc.peek()!;
        selected.value = inFlow(d, flow.peek())
          .filter((n) => n.x < r.x + r.w && n.x + W > r.x && n.y < r.y + r.h && n.y + sizeOf(d, n, lang).h > r.y).map((n) => n.id);
      };
      onUp = () => { band.value = null; };
    }
    const move = (m: PointerEvent) => {
      moved ||= Math.hypot(m.clientX - start.x, m.clientY - start.y) > 4;
      onMove(m);
    };
    const stop = () => {
      removeEventListener("pointermove", move);
      removeEventListener("pointerup", up);
      removeEventListener("pointercancel", up);
      letGo.current = () => {};
    };
    const up = (m: PointerEvent) => {
      fingers.current.delete(m.pointerId);
      stop();
      onUp(m);
    };
    // A second finger turns this into a pinch, so nothing is moved or connected.
    letGo.current = () => {
      stop();
      moving.value = band.value = cable.value = noting.value = null;
      el.classList.remove("panning");
    };
    addEventListener("pointermove", move);
    addEventListener("pointerup", up);
    addEventListener("pointercancel", up);
  };

  useEffect(() => {
    const el = box.current!;
    const wheel = (e: WheelEvent) => {
      if ((e.target as Element).closest(".tools, .addbox")) return;
      e.preventDefault();
      if (e.ctrlKey || e.metaKey) zoom(Math.exp(-e.deltaY / 240), e.clientX, e.clientY);
      else view.value = { ...view.peek(), x: view.peek().x - (e.shiftKey ? e.deltaY : e.deltaX), y: view.peek().y - (e.shiftKey ? 0 : e.deltaY) };
    };
    el.addEventListener("wheel", wheel, { passive: false });
    const key = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement;
      if (t.matches(".side") || t.closest("input, textarea, select, dialog, .menu, .chat, [contenteditable]")) return;
      const mod = e.ctrlKey || e.metaKey;
      const k = e.key.toLowerCase();
      if (k === "delete" || k === "backspace") remove();
      else if (mod && k === "z") e.shiftKey ? bot.redo() : bot.undo();
      else if (mod && k === "y") bot.redo();
      else if (mod && k === "a") choose(inFlow(bot.doc.peek()!, flow.peek()).map((n) => n.id));
      else if (mod && k === "d") duplicate();
      else if (mod && k === "g") makeFlow();
      else if (mod && k === "c") { if (getSelection()?.toString()) return; copy(); }
      else if (mod && k === "x") { copy(); remove(); }
      else if (mod && k === "v") paste();
      else if (mod) return;
      else if (k === "escape") choose([]);
      else if (k === "enter" && t.dataset?.node) choose([t.dataset.node]);
      else if (k === "a") { const r = el.getBoundingClientRect(); adding.value = { x: r.left + r.width / 2 - 150, y: r.top + 80 }; }
      else if (k === "f") fit(selected.peek().length ? selected.peek() : undefined);
      else if (k === "b" && selected.peek().length === 1) toggleStop(selected.peek()[0]);
      else if (k.startsWith("arrow") && selected.peek().length) {
        const d = bot.doc.peek()!;
        const axis = k === "arrowleft" || k === "arrowright" ? "x" : "y";
        const by = (k === "arrowleft" || k === "arrowup" ? -1 : 1) * GRID;
        bot.change(...selected.peek().filter((id) => d.nodes[id]).map((id) => ({ path: ["nodes", id, axis], value: d.nodes[id][axis] + by })));
      } else return;
      e.preventDefault();
    };
    addEventListener("keydown", key);
    return () => { el.removeEventListener("wheel", wheel); removeEventListener("keydown", key); };
  }, [doc.id]);

  // ---- Drawing -----------------------------------------------------------------------------------

  const m = moving.value;
  const at = (n: Node) => m?.ids.includes(n.id) ? { ...n, x: n.x + m.dx, y: n.y + m.dy } : n;
  const flags = useMemo(() => {
    const out: Record<string, string> = {};
    for (const i of issues.value) if (i.node && out[i.node] !== "bad") out[i.node] = i.error ? "bad" : "warn";
    return out;
  }, [issues.value]);
  const talk = useMemo(() => {
    const out: Record<string, number> = {};
    for (const r of remarks.value) if (!r.done) out[r.node] = (out[r.node] ?? 0) + 1;
    return out;
  }, [remarks.value]);
  const others = bot.people.value.filter((p) => p.id !== bot.me);
  const wired = useMemo(() => {
    const out: Record<string, string> = {};
    for (const e of Object.values(doc.edges)) out[e.from] = `${out[e.from] ?? "|"}${e.port}|`;
    return out;
  }, [doc.edges]);
  // What the last run or test did, on every step and wire it came past.
  const [went, wires] = useMemo(() => {
    const [steps, along]: [Record<string, string>, Set<string>] = [{}, new Set()];
    const count: Record<string, number> = {};
    for (const p of passed.value) {
      count[p.node] = (count[p.node] ?? 0) + 1;
      steps[p.node] = p.error ? "!failed" : count[p.node] > 1 ? `${count[p.node]}×` : p.ms > 999 ? `${(p.ms / 1000).toFixed(1)} s` : "✓";
      if (p.from) along.add(`${p.from}.${p.port}`);
    }
    return [steps, along];
  }, [passed.value]);
  const v = view.value;
  const live = lit.value;
  const flowing = traffic.value;
  const most = flowing ? Math.max(1, ...Object.values(flowing.wires)) : 1;

  const nodeMenu = (e: MouseEvent, node: string) => {
    if (!selected.peek().includes(node)) choose([node]);
    const [n, many] = [bot.doc.peek()!.nodes[node], selected.peek().length > 1];
    const target = n.type === "flow" && doc.flows?.[n.data?.flow] ? n.data.flow : "";
    openMenu(e.clientX, e.clientY, [
      ...(!many && target ? [{ label: `Open ${flowName(doc, target)}`, icon: <CornerDownRight size={15} />, run: () => { choose([]); flow.value = target; } }] : []),
      ...(!many ? [
        { label: stops.peek().includes(node) ? "Don't stop here" : "Stop the test before this", icon: <OctagonPause size={15} />, run: () => toggleStop(node) },
        { label: "Comment", icon: <MessageSquareText size={15} />, run: () => { beside.value = "comments"; } },
        ...(n.type === "start" ? [] : [{ label: n.off ? "Switch on" : "Switch off", icon: <Power size={15} />, run: () => bot.change({ path: ["nodes", node, "off"], value: n.off ? undefined : true }) }]),
      ] : []),
      { label: "Copy", icon: <Copy size={15} />, run: copy },
      { label: "Duplicate", icon: <ClipboardPaste size={15} />, run: duplicate },
      { label: many ? "Move into a flow of their own" : "Move into a flow of its own", icon: <Workflow size={15} />, run: makeFlow },
      null,
      { label: "Delete", icon: <Trash2 size={15} />, bad: true, run: remove },
    ]);
  };
  const noteMenu = (e: MouseEvent, id: string) => openMenu(e.clientX, e.clientY, [
    ...COLORS.map((c) => ({ label: { amber: "Yellow", blue: "Blue", green: "Green", red: "Red", purple: "Purple", dim: "Grey" }[c]!, icon: <i class="swab" style={`background:var(--${c})`} />, run: () => bot.change({ path: ["notes", id, "color"], value: c }) })),
    null,
    { label: "Delete", icon: <Trash2 size={15} />, bad: true, run: () => bot.change({ path: ["notes", id] }) },
  ]);

  return (
    <main class="flow" ref={box} onPointerDown={down} style={`background-position:${v.x}px ${v.y}px;background-size:${GRID * v.k}px ${GRID * v.k}px`}
      onDblClick={(e) => {
        const t = e.target as Element;
        const id = t.closest<HTMLElement>("[data-node]")?.dataset.node;
        const n = id && doc.nodes[id];
        if (n && n.type === "flow" && doc.flows?.[n.data?.flow]) { choose([]); flow.value = n.data.flow; }
        else if (!t.closest("[data-node], [data-edge], [data-note], .tools, .minimap")) openAdd(e.clientX, e.clientY);
      }}
      onContextMenu={(e) => {
        e.preventDefault();
        const t = e.target as Element;
        const [node, note] = [t.closest<HTMLElement>("[data-node]")?.dataset.node, t.closest<HTMLElement>("[data-note]")?.dataset.note];
        if (node) return nodeMenu(e, node);
        if (note) return noteMenu(e, note);
        if (t.closest(".tools, .minimap")) return;
        const w = toWorld(e.clientX, e.clientY);
        const [x, y] = [e.clientX, e.clientY];
        openMenu(x, y, [
          { label: "Add a step", icon: <Plus size={15} />, run: () => openAdd(x, y) },
          { label: "Add a note", icon: <StickyNote size={15} />, run: () => addNote(w.x, w.y) },
          { label: "Paste", icon: <ClipboardPaste size={15} />, run: () => paste() },
        ]);
      }}>
      <h1 class="unseen">{doc.name}: {flowName(doc, here)}</h1>
      <div class="world" style={`transform:translate(${v.x}px,${v.y}px) scale(${v.k})`}>
        {notes.map(([id, n]) => {
          const d = noting.value?.id === id ? noting.value : { dx: 0, dy: 0, dw: 0, dh: 0 };
          return <Sticker key={id} id={id} note={{ ...n, x: n.x + d.dx, y: n.y + d.dy, w: Math.max(100, n.w + d.dw), h: Math.max(60, n.h + d.dh) }} writing={writing.value === id} onWrite={(x) => { writing.value = x; }} />;
        })}
        <svg class="wires">
          {Object.values(doc.edges).map((e) => {
            const [a, b] = [doc.nodes[e.from], doc.nodes[e.to]];
            if (!a || !b || flowOf(a) !== here || flowOf(b) !== here) return null;
            const exits = ports(a, lang, doc);
            const i = exits.findIndex((p) => p.id === e.port);
            if (i < 0) return null;
            const [p, q] = [at(a), at(b)];
            const back = q.x <= p.x + W + 8;
            const [x1, y1, x2, y2] = [p.x + W, p.y + portY(a, i), q.x, q.y + HEAD / 2];
            const d = wire(x1, y1, x2, y2, p.y + height(a, exits.length) + 12 + (exits.length - 1 - i) * 5);
            const hot = live.node === e.to && live.from === e.from;
            const seen = flowing?.wires[`${e.from}.${e.port}`] ?? 0;
            return (
              <g key={e.id} data-edge={e.id} class={`${edge.value === e.id ? "on" : ""} ${hot ? "hot" : ""} ${back ? "back" : ""} ${flowing ? "counted" : ""} ${wires.has(`${e.from}.${e.port}`) ? "went" : ""}`} onPointerDown={(x) => { if (x.button === 0) { x.stopPropagation(); selected.value = []; edge.value = e.id; } }}>
                <path d={d} class="hit" />
                <path d={d} class="line" key={hot ? live.at : 0} style={`--c:${KINDS[a.type].color}${flowing ? `;stroke-width:${1.5 + 7 * Math.sqrt(seen / most)}px;opacity:${seen ? 0.85 : 0.25}` : ""}`} />
                {flowing && seen > 0 && <text x={x1 + 26} y={y1 - 5}>{short(seen)}</text>}
              </g>
            );
          })}
          {cable.value && <path class="line cable" d={wire(cable.value.x1, cable.value.y1, cable.value.x2, cable.value.y2)} />}
        </svg>
        {nodes.map((n) => (
          <Step key={n.id} n={at(n)} doc={doc} lang={lang} on={selected.value.includes(n.id)} active={live.node === n.id} stopped={held.value === n.id} problem={flags[n.id] ?? ""}
            people={others.filter((p) => p.node === n.id).map((p) => p.name).join(", ")} wired={wired[n.id] ?? ""} visits={flowing ? flowing.steps[n.id] ?? 0 : undefined} notes={talk[n.id] ?? 0} stop={stops.value.includes(n.id)} went={went[n.id] ?? ""} />
        ))}
        {band.value && <div class="band" style={`left:${band.value.x}px;top:${band.value.y}px;width:${band.value.w}px;height:${band.value.h}px`} />}
      </div>
      <div class="tools left">
        <Flows doc={doc} />
        <button type="button" class="btn go" title="Add a step (A)" onClick={(e) => { const r = e.currentTarget.getBoundingClientRect(); adding.value = { x: r.left, y: r.bottom + 6 }; }}><Plus size={15} /><span class="hide-s">Add step</span></button>
      </div>
      <div class="tools right">
        <IconButton label="Undo (Ctrl+Z)" disabled={!bot.canUndo.value} onClick={() => bot.undo()}><Undo2 size={15} /></IconButton>
        <IconButton label="Redo (Ctrl+Y)" disabled={!bot.canRedo.value} onClick={() => bot.redo()}><Redo2 size={15} /></IconButton>
        <IconButton label="Add a note" onClick={() => { const w = middle(); addNote(w.x, w.y); }}><StickyNote size={15} /></IconButton>
        <IconButton label="Arrange steps" onClick={arrangeAll}><Wand2 size={15} /></IconButton>
        <IconButton label={flowing ? "Hide where visitors went" : "Show where visitors went in the last 30 days"} on={!!flowing} onClick={showTraffic}><Activity size={15} /></IconButton>
        <IconButton label="Show everything (F)" onClick={() => fit()}><Maximize size={15} /></IconButton>
        <IconButton label="Zoom out" onClick={() => zoom(0.8)}><Minus size={15} /></IconButton>
        <span class="small dim zoom">{Math.round(v.k * 100)}%</span>
        <IconButton label="Zoom in" onClick={() => zoom(1.25)}><Plus size={15} /></IconButton>
      </div>
      <Minimap doc={doc} nodes={nodes} lang={lang} view={v} box={box.current} onMove={(x, y) => { const r = box.current!.getBoundingClientRect(); view.value = { ...view.peek(), x: r.width / 2 - x * v.k, y: r.height / 2 - y * v.k }; }} />
      {adding.value && <AddBox at={adding.value} onClose={() => { adding.value = null; }} onAdd={(kind) => { const a = adding.value!; add(kind, a.at, a.from); adding.value = null; }} />}
    </main>
  );
}

/** The whole flow, small, with the part on screen marked. */
function Minimap({ doc, nodes, lang, view, box, onMove }: { doc: Bot; nodes: Node[]; lang: string; view: { x: number; y: number; k: number }; box: HTMLElement | null; onMove: (x: number, y: number) => void }) {
  const area = useMemo(() => bounds(doc, nodes, lang), [doc.nodes, nodes, lang]);
  const r = box?.getBoundingClientRect();
  if (!r || !area || nodes.length < 8 || r.width < 700) return null;
  if (!mapOn.value) return <div class="tools mapbutton"><IconButton label="Show the map" onClick={() => { mapOn.value = true; localStorage.setItem("openbot-map", "on"); }}><MapIcon size={15} /></IconButton></div>;
  const seen = { x: -view.x / view.k, y: -view.y / view.k, w: r.width / view.k, h: r.height / view.k };
  const x1 = Math.min(area.x, seen.x) - 40;
  const y1 = Math.min(area.y, seen.y) - 40;
  const w = Math.max(area.x + area.w, seen.x + seen.w) + 40 - x1;
  const h = Math.max(area.y + area.h, seen.y + seen.h) + 40 - y1;
  const to = (e: PointerEvent) => {
    const m = (e.currentTarget as Element).getBoundingClientRect();
    const k = Math.min(m.width / w, m.height / h);
    onMove(x1 + (e.clientX - m.left - (m.width - w * k) / 2) / k, y1 + (e.clientY - m.top - (m.height - h * k) / 2) / k);
  };
  return (
    <div class="minimap" onContextMenu={(e) => { e.preventDefault(); e.stopPropagation(); }}>
      <svg viewBox={`${x1} ${y1} ${w} ${h}`} role="img" aria-label="Map of the flow"
        onPointerDown={(e) => { e.stopPropagation(); e.currentTarget.setPointerCapture(e.pointerId); to(e); }} onPointerMove={(e) => { if (e.buttons) to(e); }}>
        {nodes.map((n) => <rect key={n.id} x={n.x} y={n.y} width={W} height={height(n, ports(n, lang, doc).length)} rx="16" fill={KINDS[n.type].color} opacity={selected.value.includes(n.id) ? 1 : 0.55} />)}
        <rect class="seen" x={seen.x} y={seen.y} width={seen.w} height={seen.h} vector-effect="non-scaling-stroke" />
      </svg>
      <IconButton kind="bare" label="Hide the map" onClick={() => { mapOn.value = false; localStorage.setItem("openbot-map", "off"); }}><Minus size={13} /></IconButton>
    </div>
  );
}

/** Finds a kind of step by name or by what it is for. */
function AddBox({ at, onAdd, onClose }: { at: { x: number; y: number }; onAdd: (k: Kind) => void; onClose: () => void }) {
  const [query, setQuery] = useState("");
  const [on, setOn] = useState(0);
  const ref = useRef<HTMLDivElement>(null);
  const q = query.trim().toLowerCase();
  const fits = ADDABLE.filter((k) => !q || `${KINDS[k].name} ${KINDS[k].about} ${KINDS[k].also ?? ""}`.toLowerCase().includes(q)).sort((a, b) => Number(KINDS[b].name.toLowerCase().startsWith(q)) - Number(KINDS[a].name.toLowerCase().startsWith(q)));
  useEffect(() => {
    const el = ref.current!;
    const r = el.getBoundingClientRect();
    el.style.left = `${Math.max(8, Math.min(at.x, innerWidth - r.width - 8))}px`;
    el.style.top = `${Math.max(8, Math.min(at.y, innerHeight - r.height - 8))}px`;
    const shut = (e: Event) => { if (!el.contains(e.target as globalThis.Node)) onClose(); };
    const timer = setTimeout(() => addEventListener("pointerdown", shut, true));
    return () => { clearTimeout(timer); removeEventListener("pointerdown", shut, true); };
  }, [at]);
  const key = (e: KeyboardEvent) => {
    if (e.key === "Escape") onClose();
    else if (e.key === "ArrowDown") setOn(Math.min(on + 1, fits.length - 1));
    else if (e.key === "ArrowUp") setOn(Math.max(on - 1, 0));
    else if (e.key === "Enter" && fits[on]) onAdd(fits[on]);
    else return;
    e.preventDefault();
    e.stopPropagation();
  };
  const row = (k: (typeof ADDABLE)[number]) => {
    const Icon = KINDS[k].icon;
    const i = fits.indexOf(k);
    return <button type="button" key={k} class={q && i === on ? "on" : ""} title={KINDS[k].about} onClick={() => onAdd(k)}><Icon size={15} color={KINDS[k].color} /><span>{KINDS[k].name}</span></button>;
  };
  return (
    <div class="addbox" ref={ref} style={`left:${at.x}px;top:${at.y}px`} role="dialog" aria-label="Add a step" onKeyDown={key} onPointerDown={(e) => e.stopPropagation()} onDblClick={(e) => e.stopPropagation()}>
      <div class="searchbox"><Search size={15} /><Text value={query} onChange={(v) => { setQuery(v); setOn(0); }} placeholder="Find a step" autoFocus aria-label="Find a step" /></div>
      {q ? <div class="kinds one">{fits.map(row)}{!fits.length && <p class="dim small">No step like that.</p>}</div>
        : GROUPS.map((g) => <div key={g}><h3>{g === "Data" ? "Data and people" : g}</h3><div class="kinds">{ADDABLE.filter((k) => KINDS[k].group === g).map(row)}</div></div>)}
    </div>
  );
}

