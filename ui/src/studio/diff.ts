// What changed between two states of a bot, in words.
import type { Bot } from "../lib/types";
import { flowName, flowOf, KINDS, words } from "./nodes";

export interface Change { kind: "added" | "removed" | "changed"; what: string; node?: string; details: { path: string; before: string; after: string }[] }

const show = (v: unknown) => (v === undefined ? "" : typeof v === "string" ? v : JSON.stringify(v));

/** Every value that differs, by its place. */
function walk(a: any, b: any, path: string[], out: Change["details"]) {
  if (a === b || JSON.stringify(a) === JSON.stringify(b)) return;
  const inner = (x: any) => x && typeof x === "object";
  if (inner(a) && inner(b) && Array.isArray(a) === Array.isArray(b)) {
    for (const k of new Set([...Object.keys(a), ...Object.keys(b)])) walk(a[k], b[k], [...path, k], out);
    return;
  }
  out.push({ path: path.join(" › "), before: show(a), after: show(b) });
}

export function compare(before: Bot, after: Bot): Change[] {
  const out: Change[] = [];
  const name = (d: Bot, id: string) => { const n = d.nodes[id]; return n ? `${n.title || KINDS[n.type]?.name || n.type}${flowOf(n) !== "main" ? ` in ${flowName(d, flowOf(n))}` : ""}` : id; };
  let moved = 0;
  for (const id of new Set([...Object.keys(before.nodes), ...Object.keys(after.nodes)])) {
    const [a, b] = [before.nodes[id], after.nodes[id]];
    if (!a) out.push({ kind: "added", what: name(after, id), node: id, details: words(b.data).trim() ? [{ path: "", before: "", after: words(b.data).trim().slice(0, 300) }] : [] });
    else if (!b) out.push({ kind: "removed", what: name(before, id), details: [] });
    else {
      const details: Change["details"] = [];
      const parts = (n: typeof a) => ({ title: n.title, flow: flowOf(n), off: !!n.off, note: n.note, retry: n.retry, pin: n.pin, data: n.data });
      walk(parts(a), parts(b), [], details);
      if (details.length) out.push({ kind: "changed", what: name(after, id), node: id, details: details.map((d) => ({ ...d, path: d.path.replace(/^data › /, "") })) });
      else if (a.x !== b.x || a.y !== b.y) moved++;
    }
  }
  for (const id of new Set([...Object.keys(before.edges), ...Object.keys(after.edges)])) {
    const [a, b] = [before.edges[id], after.edges[id]];
    if (JSON.stringify(a) === JSON.stringify(b)) continue;
    // Wires of steps that came or went say nothing new.
    const fresh = [a, b].some((e) => e && (!before.nodes[e.from] || !after.nodes[e.from] || !before.nodes[e.to] || !after.nodes[e.to]));
    if (fresh) continue;
    const say = (d: Bot, e: typeof a) => `${name(d, e.from)} → ${name(d, e.to)}`;
    if (!a) out.push({ kind: "added", what: `Connection ${say(after, b)}`, node: b.from, details: [] });
    else if (!b) out.push({ kind: "removed", what: `Connection ${say(before, a)}`, details: [] });
    else out.push({ kind: "changed", what: "Connection", node: b.from, details: [{ path: "", before: say(before, a), after: say(after, b) }] });
  }
  for (const [key, label] of [["agents", "Agent"], ["tools", "Tool"], ["routines", "Automation"]] as const) {
    const [was, is] = [before[key] ?? {}, after[key] ?? {}] as Record<string, any>[];
    for (const id of new Set([...Object.keys(was), ...Object.keys(is)])) {
      if (!was[id]) out.push({ kind: "added", what: `${label} ${is[id].name}`, details: [{ path: "", before: "", after: (is[id].instructions || is[id].about || is[id].url || "").slice(0, 300) }].filter((d) => d.after) });
      else if (!is[id]) out.push({ kind: "removed", what: `${label} ${was[id].name}`, details: [] });
      else {
        const details: Change["details"] = [];
        walk(was[id], is[id], [], details);
        if (details.length) out.push({ kind: "changed", what: `${label} ${is[id].name}`, details });
      }
    }
  }
  for (const [key, label] of [["name", "Name"], ["description", "Description"], ["languages", "Languages"], ["defaultLanguage", "Starting language"], ["translate", "Live translation"], ["variables", "Variables"], ["entities", "Lists"], ["hours", "Opening hours"], ["ai", "AI replies"], ["reading", "How documents are searched"], ["look", "Look"], ["kiosk", "Kiosk"], ["access", "Who may use it"], ["flows", "Flows"], ["tests", "Tests"]] as const) {
    const details: Change["details"] = [];
    walk((before as any)[key], (after as any)[key], [], details);
    if (details.length) out.push({ kind: "changed", what: label, details });
  }
  if (moved) out.push({ kind: "changed", what: `${moved} step${moved > 1 ? "s" : ""} moved on the canvas`, details: [] });
  return out;
}
