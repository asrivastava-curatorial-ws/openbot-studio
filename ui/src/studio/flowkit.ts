// What can be done to steps and wires, worked out as changes to the document.
import type { Op } from "../lib/doc";
import type { Bot, Edge, Node } from "../lib/types";
import { uid } from "../lib/ui";
import { flowOf, height, KINDS, ports, W } from "./nodes";
import { MAIN } from "./state";

export const GRID = 20;
export const snap = (n: number) => Math.round(n / GRID) * GRID;

/** A line through points, with rounded corners. */
function rounded(points: [number, number][]) {
  let d = `M${points[0].join(" ")}`;
  for (let i = 1; i < points.length - 1; i++) {
    const [[ax, ay], [bx, by], [cx, cy]] = [points[i - 1], points[i], points[i + 1]];
    const [p, q] = [Math.hypot(bx - ax, by - ay), Math.hypot(cx - bx, cy - by)];
    const r = Math.min(9, p / 2, q / 2);
    d += `L${bx - ((bx - ax) / (p || 1)) * r} ${by - ((by - ay) / (p || 1)) * r}Q${bx} ${by} ${bx + ((cx - bx) / (q || 1)) * r} ${by + ((cy - by) / (q || 1)) * r}`;
  }
  return `${d}L${points.at(-1)!.join(" ")}`;
}

/** Forward wires curve. Wires that go back run under their step and join up beside the one they return to. */
export function wire(x1: number, y1: number, x2: number, y2: number, under = Math.max(y1, y2) + 40) {
  const dx = x2 - x1;
  if (dx > 8) {
    const pull = Math.max(24, Math.min(dx / 2, 160));
    return `M${x1} ${y1}C${x1 + pull} ${y1} ${x2 - pull} ${y2} ${x2} ${y2}`;
  }
  return rounded([[x1, y1], [x1 + 18, y1], [x1 + 18, under], [x2 - 26, under], [x2 - 26, y2], [x2, y2]]);
}

export const inFlow = (doc: Bot, flow: string) => Object.values(doc.nodes).filter((n) => flowOf(n) === flow);
export const sizeOf = (doc: Bot, n: Node, lang: string) => ({ w: W, h: height(n, ports(n, lang, doc).length) });

export function bounds(doc: Bot, nodes: Node[], lang: string, more: { x: number; y: number; w: number; h: number }[] = []) {
  const all = [...nodes.map((n) => ({ x: n.x, y: n.y, ...sizeOf(doc, n, lang) })), ...more];
  if (!all.length) return null;
  const [x, y] = [Math.min(...all.map((b) => b.x)), Math.min(...all.map((b) => b.y))];
  return { x, y, w: Math.max(...all.map((b) => b.x + b.w)) - x, h: Math.max(...all.map((b) => b.y + b.h)) - y };
}

/** One wire per exit: a new one replaces the old. */
export function connect(doc: Bot, from: string, port: string, to: string): Op[] {
  const old = Object.values(doc.edges).filter((e) => e.from === from && e.port === port);
  if (old.some((e) => e.to === to) || (from === to && doc.nodes[from].type === "start")) return [];
  const id = `e${uid()}`;
  return [...old.map((e) => ({ path: ["edges", e.id] })), { path: ["edges", id], value: { id, from, port, to } }];
}

export function addStep(doc: Bot, type: keyof typeof KINDS, flow: string, x: number, y: number, from?: { node: string; port: string }, data?: any): { id: string; ops: Op[] } {
  const id = `${type}-${uid()}`;
  const node = { id, type, title: "", ...(flow === MAIN ? {} : { flow }), x: snap(x), y: snap(y), data: { ...KINDS[type].data(), ...data } };
  const ops: Op[] = [{ path: ["nodes", id], value: node }];
  if (from) {
    const e = `e${uid()}`;
    ops.push(...Object.values(doc.edges).filter((w) => w.from === from.node && w.port === from.port).map((w) => ({ path: ["edges", w.id] })), { path: ["edges", e], value: { id: e, from: from.node, port: from.port, to: id } });
  }
  return { id, ops };
}

/** How far down a step has to go to cover nothing. */
function clear(doc: Bot, n: Node, lang: string) {
  const others = inFlow(doc, flowOf(n)).map((o) => ({ x: o.x, y: o.y, ...sizeOf(doc, o, lang) }));
  const { w, h } = sizeOf(doc, n, lang);
  let y = n.y;
  for (let i = 0; i <= others.length; i++) {
    const hit = others.find((o) => n.x < o.x + o.w + GRID && o.x < n.x + w + GRID && y < o.y + o.h + GRID && o.y < y + h + GRID);
    if (!hit) break;
    y = Math.ceil((hit.y + hit.h) / GRID) * GRID + GRID * 2;
  }
  return y;
}

/** An exit that nothing hangs on yet. Exits for what goes wrong don't count. */
export const spare = (doc: Bot, n: Node, lang: string) => ports(n, lang, doc).find((p) => !p.quiet && !Object.values(doc.edges).some((e) => e.from === n.id && e.port === p.id));

/** Adds a step without saying where: after the one before it, if that has an exit to spare, or near a point. */
export function addNear(doc: Bot, type: keyof typeof KINDS, flow: string, near: { x: number; y: number }, before: Node | undefined, lang: string, data?: any) {
  const port = before && spare(doc, before, lang);
  const made = port ? addStep(doc, type, flow, before!.x + W + 90, before!.y, { node: before!.id, port: port.id }, data) : addStep(doc, type, flow, near.x, near.y, undefined, data);
  const node = made.ops[0].value as Node;
  node.y = clear(doc, node, lang);
  return made;
}

export function removeSteps(doc: Bot, chosen: string[]): Op[] {
  const ids = chosen.filter((id) => doc.nodes[id] && doc.nodes[id].type !== "start");
  if (!ids.length) return [];
  const gone = Object.values(doc.edges).filter((e) => ids.includes(e.from) || ids.includes(e.to));
  // Close the gap when a single step in a chain goes.
  const extra: Op[] = [];
  if (ids.length === 1) {
    const after = gone.find((e) => e.from === ids[0] && e.port === "next" && e.to !== ids[0]);
    if (after) gone.filter((e) => e.to === ids[0] && e.from !== ids[0]).forEach((e) => extra.push({ path: ["edges", e.id], value: { ...e, to: after.to } }));
  }
  const kept = extra.map((o) => o.path[1]);
  return [...gone.filter((e) => !kept.includes(e.id)).map((e) => ({ path: ["edges", e.id] })), ...extra, ...ids.map((id) => ({ path: ["nodes", id] }))];
}

export interface Clip { nodes: Node[]; edges: Edge[] }
export const taken = (doc: Bot, ids: string[]): Clip => ({
  nodes: ids.map((id) => doc.nodes[id]).filter(Boolean), edges: Object.values(doc.edges).filter((e) => ids.includes(e.from) && ids.includes(e.to)),
});

export function pasteSteps(clip: Clip, flow: string, dx = 40, dy = 40): { ids: string[]; ops: Op[] } {
  const map = new Map(clip.nodes.filter((n) => n.type !== "start").map((n) => [n.id, `${n.type}-${uid()}`]));
  const ops: Op[] = clip.nodes.filter((n) => map.has(n.id)).map((n) => {
    const id = map.get(n.id)!;
    const { flow: _, ...rest } = structuredClone(n);
    return { path: ["nodes", id], value: { ...rest, id, ...(flow === MAIN ? {} : { flow }), x: n.x + dx, y: n.y + dy } };
  });
  for (const e of clip.edges) {
    if (!map.has(e.from) || !map.has(e.to)) continue;
    const id = `e${uid()}`;
    ops.push({ path: ["edges", id], value: { id, from: map.get(e.from), port: e.port, to: map.get(e.to) } });
  }
  return { ids: [...map.values()], ops };
}

/** Lays a flow out in columns by distance from its start. */
export function tidy(doc: Bot, flow: string, lang: string): Op[] {
  const nodes = inFlow(doc, flow);
  const start = nodes.find((n) => n.type === "start");
  if (!start) return [];
  const depth = new Map([[start.id, 0]]);
  const queue = [start.id];
  while (queue.length) {
    const id = queue.shift()!;
    const order = ports(doc.nodes[id], lang, doc).map((p) => p.id);
    const outs = Object.values(doc.edges).filter((e) => e.from === id).sort((a, b) => order.indexOf(a.port) - order.indexOf(b.port));
    for (const e of outs) if (doc.nodes[e.to] && !depth.has(e.to)) { depth.set(e.to, depth.get(id)! + 1); queue.push(e.to); }
  }
  const last = Math.max(...depth.values());
  nodes.forEach((n) => { if (!depth.has(n.id)) depth.set(n.id, last + 1); });
  const columns: string[][] = [];
  depth.forEach((c, id) => (columns[c] ??= []).push(id));
  const tallness = (id: string) => sizeOf(doc, doc.nodes[id], lang).h + 40;
  const tall = columns.map((ids) => ids.reduce((h, id) => h + tallness(id), -40));
  const ops: Op[] = [];
  columns.forEach((ids, c) => {
    let y = (Math.max(...tall) - tall[c]) / 2;
    for (const id of ids) {
      ops.push({ path: ["nodes", id, "x"], value: snap(c * (W + 90)) }, { path: ["nodes", id, "y"], value: snap(y) });
      y += tallness(id);
    }
  });
  return ops;
}

export type Way = "left" | "center" | "right" | "top" | "middle" | "bottom" | "across" | "down";
/** Lines steps up, or spreads them evenly. */
export function arrange(doc: Bot, ids: string[], way: Way, lang: string): Op[] {
  const list = ids.map((id) => doc.nodes[id]).filter(Boolean).map((n) => ({ n, ...sizeOf(doc, n, lang) }));
  if (list.length < 2) return [];
  const [x1, y1] = [Math.min(...list.map((b) => b.n.x)), Math.min(...list.map((b) => b.n.y))];
  const [x2, y2] = [Math.max(...list.map((b) => b.n.x + b.w)), Math.max(...list.map((b) => b.n.y + b.h))];
  const to = (axis: "x" | "y", at: (b: (typeof list)[0]) => number): Op[] => list.map((b) => ({ path: ["nodes", b.n.id, axis], value: Math.round(at(b)) }));
  switch (way) {
    case "left": return to("x", () => x1);
    case "center": return to("x", (b) => (x1 + x2 - b.w) / 2);
    case "right": return to("x", (b) => x2 - b.w);
    case "top": return to("y", () => y1);
    case "middle": return to("y", (b) => (y1 + y2 - b.h) / 2);
    case "bottom": return to("y", (b) => y2 - b.h);
    default: {
      const [axis, side] = way === "across" ? (["x", "w"] as const) : (["y", "h"] as const);
      const order = [...list].sort((a, b) => a.n[axis] - b.n[axis]);
      const room = (way === "across" ? x2 - x1 : y2 - y1) - order.reduce((s, b) => s + b[side], 0);
      let at = way === "across" ? x1 : y1;
      return order.map((b) => {
        const op = { path: ["nodes", b.n.id, axis], value: Math.round(at) };
        at += b[side] + room / (order.length - 1);
        return op;
      });
    }
  }
}

export function newFlow(doc: Bot, name: string): { id: string; ops: Op[] } {
  const id = `f${uid()}`;
  const start = `start-${uid()}`;
  const order = Math.max(0, ...Object.values(doc.flows ?? {}).map((f) => f.order ?? 0)) + 1;
  return { id, ops: [{ path: ["flows", id], value: { name, order } }, { path: ["nodes", start], value: { id: start, type: "start", flow: id, x: 0, y: 0, data: { on: "" } } }] };
}

export function removeFlow(doc: Bot, flow: string): Op[] {
  const ids = inFlow(doc, flow).map((n) => n.id);
  return [
    ...Object.values(doc.edges).filter((e) => ids.includes(e.from) || ids.includes(e.to)).map((e) => ({ path: ["edges", e.id] })),
    ...ids.map((id) => ({ path: ["nodes", id] })),
    ...Object.entries(doc.notes ?? {}).filter(([, n]) => flowOf(n) === flow).map(([id]) => ({ path: ["notes", id] })),
    { path: ["flows", flow] },
  ];
}

export function copyFlow(doc: Bot, flow: string, name: string): { id: string; ops: Op[] } {
  const made = newFlow(doc, name);
  const nodes = inFlow(doc, flow);
  const start = nodes.find((n) => n.type === "start")!;
  const own = made.ops[1].path[1];
  const info = doc.flows?.[flow];
  const map = new Map(nodes.map((n) => [n.id, n.id === start.id ? own : `${n.type}-${uid()}`]));
  const ops: Op[] = [{ path: ["flows", made.id], value: { ...info, name, order: (made.ops[0].value as any).order } }];
  for (const n of nodes) ops.push({ path: ["nodes", map.get(n.id)!], value: { ...structuredClone(n), id: map.get(n.id), flow: made.id, ...(n.id === start.id ? { data: { on: "" } } : {}) } });
  for (const e of Object.values(doc.edges)) {
    if (!map.has(e.from) || !map.has(e.to)) continue;
    const id = `e${uid()}`;
    ops.push({ path: ["edges", id], value: { ...e, id, from: map.get(e.from), to: map.get(e.to) } });
  }
  return { id: made.id, ops };
}

/** Moves steps into a flow of their own and runs that flow in their place. */
export function extract(doc: Bot, chosen: string[], name: string, lang: string): { id: string; ops: Op[] } | string {
  const ids = chosen.filter((id) => doc.nodes[id] && doc.nodes[id].type !== "start");
  if (!ids.length) return "Choose at least one step besides Start.";
  const home = flowOf(doc.nodes[ids[0]]);
  const edges = Object.values(doc.edges);
  const ins = edges.filter((e) => ids.includes(e.to) && !ids.includes(e.from));
  const outs = edges.filter((e) => ids.includes(e.from) && !ids.includes(e.to));
  const doors = [...new Set(ins.map((e) => e.to))];
  if (doors.length > 1) return "These steps are entered in more than one place. Choose steps with a single way in.";
  const box = bounds(doc, ids.map((id) => doc.nodes[id]), lang)!;
  const made = newFlow(doc, name);
  const start = made.ops[1].path[1];
  const entry = doors[0] ?? [...ids].sort((a, b) => doc.nodes[a].x - doc.nodes[b].x)[0];
  const ops: Op[] = [{ ...made.ops[0] }, { path: ["nodes", start], value: { ...(made.ops[1].value as any), x: snap(box.x - W - 90), y: doc.nodes[entry].y } }];
  const first = `e${uid()}`;
  ops.push({ path: ["edges", first], value: { id: first, from: start, port: "next", to: entry } });
  for (const id of ids) ops.push({ path: ["nodes", id, "flow"], value: made.id });
  // Every place outside that they lead to becomes a way out of the new flow.
  const places = [...new Set(outs.map((e) => e.to))];
  const step = `flow-${uid()}`;
  ops.push({ path: ["nodes", step], value: { id: step, type: "flow", title: "", ...(home === MAIN ? {} : { flow: home }), x: snap(box.x + box.w / 2 - W / 2), y: snap(box.y), data: { flow: made.id, values: [], back: true } } });
  places.forEach((to, i) => {
    const end = `end-${uid()}`;
    const exit = i === 0 ? "" : doc.nodes[to].title?.trim() || `Way ${i + 1}`;
    ops.push({ path: ["nodes", end], value: { id: end, type: "end", flow: made.id, title: "", x: snap(box.x + box.w + 90), y: snap(box.y + i * 100), data: { text: {}, back: true, exit } } });
    outs.filter((e) => e.to === to).forEach((e) => ops.push({ path: ["edges", e.id], value: { ...e, to: end } }));
    const e = `e${uid()}`;
    ops.push({ path: ["edges", e], value: { id: e, from: step, port: exit || "next", to } });
  });
  ins.forEach((e) => ops.push({ path: ["edges", e.id], value: { ...e, to: step } }));
  return { id: step, ops };
}
