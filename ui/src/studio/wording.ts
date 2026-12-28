// Every text of a bot in one list, for translating, searching and replacing.
import type { Op } from "../lib/doc";
import { getPath } from "../lib/doc";
import type { Bot, L10n } from "../lib/types";
import { flowName, flowOf, KINDS } from "./nodes";

export interface Item { id: string; path: string[]; where: string; node?: string; value: L10n }

const PARTS: Record<string, string> = {
  texts: "says", text: "says", retry: "when it doesn't fit", fallback: "without an answer", label: "button or name", note: "small print", alt: "description of the picture", subject: "subject", suggest: "suggestion",
  title: "title", subtitle: "line under the title", launcher: "chat button", invite: "invitation", greeting: "says first", question: "asks for permission", button: "button", done: "says afterwards", names: "name of an option", say: "says meanwhile",
};

export function texts(doc: Bot): Item[] {
  const out: Item[] = [];
  const walk = (v: any, path: string[], where: string, node?: string) => {
    if (!v || typeof v !== "object") return;
    const keys = Object.keys(v);
    if (keys.length && !Array.isArray(v) && keys.every((k) => doc.languages.includes(k) && typeof v[k] === "string")) {
      if (keys.some((k) => v[k].trim())) out.push({ id: path.join("/"), path, node, value: v, where: `${where}${PARTS[path.filter((p) => !/^\d+$/.test(p)).at(-1)!] ? `, ${PARTS[path.filter((p) => !/^\d+$/.test(p)).at(-1)!]}` : ""}` });
      return;
    }
    for (const k of keys) walk(v[k], [...path, k], where, node);
  };
  const nodes = Object.values(doc.nodes).sort((a, b) => (flowOf(a) === flowOf(b) ? a.x - b.x || a.y - b.y : flowName(doc, flowOf(a)).localeCompare(flowName(doc, flowOf(b)))));
  // What colleagues decide is written in one language only.
  for (const n of nodes) walk(n.type === "approve" ? { say: n.data?.say } : n.data, ["nodes", n.id, "data"], `${n.title || KINDS[n.type].name}${flowOf(n) === "main" ? "" : ` (${flowName(doc, flowOf(n))})`}`, n.id);
  walk(doc.look, ["look"], "Look");
  for (const [id, e] of Object.entries(doc.entities ?? {})) walk(e, ["entities", id], `List ${e.name}`);
  for (const [id, a] of Object.entries(doc.agents ?? {})) walk(a, ["agents", id], `Agent ${a.name}`);
  for (const [id, r] of Object.entries(doc.routines ?? {})) {
    for (const key of ["title", "text", "button", "done"] as const) walk(r[key], ["routines", id, key], `Form ${r.name}`);
  }
  // What a flow needs to know is asked for in web forms.
  for (const [id, f] of Object.entries(doc.flows ?? {})) f.inputs?.forEach((p, i) => {
    walk(p.label, ["flows", id, "inputs", String(i), "label"], `${f.name}, ${p.name}`);
    walk(p.names, ["flows", id, "inputs", String(i), "names"], `${f.name}, ${p.name}`);
  });
  return out;
}

export interface Found { path: string[]; where: string; node?: string; text: string }

/** Every piece of text that visitors read or say, in one language or in all. */
export function find(doc: Bot, query: string, lang: string, exact: boolean): Found[] {
  if (!query) return [];
  const has = (t: string) => (exact ? t.includes(query) : t.toLowerCase().includes(query.toLowerCase()));
  const out: Found[] = [];
  for (const t of texts(doc)) for (const l of lang ? [lang] : doc.languages) if (t.value[l] && has(t.value[l])) out.push({ path: [...t.path, l], where: `${t.where}, ${l}`, node: t.node, text: t.value[l] });
  for (const n of Object.values(doc.nodes)) {
    const where = n.title || KINDS[n.type].name;
    const list = (words: string[] | undefined, path: string[], what: string) => words?.forEach((w, i) => { if (has(w)) out.push({ path: [...path, String(i)], where: `${where}, ${what}`, node: n.id, text: w }); });
    (n.data?.intents ?? []).forEach((t: any, i: number) => list(t.phrases, ["nodes", n.id, "data", "intents", String(i), "phrases"], `phrases of ${t.label}`));
    list(n.data?.phrases, ["nodes", n.id, "data", "phrases"], "phrases");
    for (const key of ["instructions", "note", "body", "url", "code", "to", "query", "input", "list", "data", "file"]) if (typeof n.data?.[key] === "string" && has(n.data[key])) out.push({ path: ["nodes", n.id, "data", key], where: `${where}, ${key}`, node: n.id, text: n.data[key] });
  }
  const inside = (all: Record<string, any> | undefined, group: string, what: string, keys: string[]) => Object.entries(all ?? {}).forEach(([id, v]) => {
    for (const key of keys) if (typeof v[key] === "string" && has(v[key])) out.push({ path: [group, id, key], where: `${what} ${v.name}, ${key}`, text: v[key] });
    if (Array.isArray(v.rules)) v.rules.forEach((r: string, i: number) => { if (has(r)) out.push({ path: [group, id, "rules", String(i)], where: `${what} ${v.name}, rules`, text: r }); });
  });
  inside(doc.agents, "agents", "Agent", ["about", "instructions"]);
  inside(doc.tools, "tools", "Tool", ["about", "url", "read", "code"]);
  inside(doc.routines, "routines", "Automation", ["task", "source"]);
  return out;
}

export function replace(doc: Bot, found: Found[], query: string, by: string, exact: boolean): Op[] {
  const pattern = new RegExp(query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), exact ? "g" : "gi");
  return found.map((f) => ({ path: f.path, value: String(getPath(doc, f.path)).replace(pattern, () => by) }));
}

/** Gives a variable another name wherever steps store, show or calculate with it. */
export function renameVariable(doc: Bot, from: string, to: string): Op[] {
  const ops: Op[] = [];
  const word = new RegExp(`(?<![\\w."'])${from.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}(?![\\w"'])`, "g");
  const inBraces = (t: string) => t.replace(/\{\{([\s\S]*?)\}\}/g, (_, x) => `{{${x.replace(word, to)}}}`);
  const NAMES = ["var", "item", "index", "output"];
  const RULES = ["expr", "when", "list", "pictures", "files"];
  const walk = (v: any, path: string[]) => {
    if (typeof v === "string") {
      const key = path.at(-1)!;
      const next = NAMES.includes(key) ? (v === from || v.startsWith(`${from}.`) ? to + v.slice(from.length) : v) : key === "code" ? v.replace(new RegExp(`\\bvars\\.${from}\\b`, "g"), `vars.${to}`) : RULES.includes(key) || v.startsWith("=") ? v.replace(word, to) : inBraces(v);
      if (next !== v) ops.push({ path, value: next });
    } else if (v && typeof v === "object") for (const k of Object.keys(v)) walk(v[k], [...path, k]);
  };
  for (const n of Object.values(doc.nodes)) walk(n.data, ["nodes", n.id, "data"]);
  walk(doc.flows, ["flows"]);
  for (const [id, f] of Object.entries(doc.flows ?? {})) f.inputs?.forEach((p, i) => { if (p.name === from) ops.push({ path: ["flows", id, "inputs", String(i), "name"], value: to }); });
  for (const [id, a] of Object.entries(doc.agents ?? {})) {
    walk(a, ["agents", id]);
    a.results?.forEach((p, i) => { if (p.name === from) ops.push({ path: ["agents", id, "results", String(i), "name"], value: to }); });
  }
  for (const [id, r] of Object.entries(doc.routines ?? {})) for (const key of ["task", "values", "title", "text", "done", "mail"] as const) walk(r[key], ["routines", id, key]);
  if (doc.variables && from in doc.variables) ops.push({ path: ["variables"], value: Object.fromEntries(Object.entries(doc.variables).map(([k, v]) => [k === from ? to : k, v])) });
  return ops;
}

// ---- Files for translators ----------------------------------------------------------------------

const cell = (t: string) => (/[",\n\r]/.test(t) ? `"${t.replaceAll('"', '""')}"` : t);
export function toCsv(doc: Bot): string {
  const langs = [doc.defaultLanguage, ...doc.languages.filter((l) => l !== doc.defaultLanguage)];
  return `\ufeff${[["id", "where", ...langs], ...texts(doc).map((t) => [t.id, t.where, ...langs.map((l) => t.value[l] ?? "")])].map((r) => r.map(cell).join(",")).join("\r\n")}\r\n`;
}

export function readCsv(text: string): string[][] {
  const rows: string[][] = [[]];
  let field = "";
  let quoted = false;
  const s = text.replace(/^\ufeff/, "");
  const sep = (s.split("\n")[0].match(/;/g)?.length ?? 0) > (s.split("\n")[0].match(/,/g)?.length ?? 0) ? ";" : ",";
  for (let i = 0; i < s.length; i++) {
    const c = s[i];
    if (quoted) {
      if (c === '"' && s[i + 1] === '"') { field += '"'; i++; } else if (c === '"') quoted = false;
      else field += c;
    } else if (c === '"' && !field) quoted = true;
    else if (c === sep) { rows.at(-1)!.push(field); field = ""; } else if (c === "\n") { rows.at(-1)!.push(field.replace(/\r$/, "")); field = ""; rows.push([]); } else field += c;
  }
  rows.at(-1)!.push(field);
  return rows.filter((r) => r.some((c) => c.trim()));
}

const xml = (t: string) => t.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;").replaceAll('"', "&quot;");
/** XLIFF 1.2, which translation programs such as OmegaT and Weblate read. */
export function toXliff(doc: Bot, lang: string): string {
  const units = texts(doc).filter((t) => t.value[doc.defaultLanguage]?.trim()).map((t) => `      <trans-unit id="${xml(t.id)}">\n        <source>${xml(t.value[doc.defaultLanguage])}</source>\n        <target>${xml(t.value[lang] ?? "")}</target>\n        <note>${xml(t.where)}</note>\n      </trans-unit>`);
  return `<?xml version="1.0" encoding="UTF-8"?>\n<xliff version="1.2" xmlns="urn:oasis:names:tc:xliff:document:1.2">\n  <file original="${xml(doc.id)}" source-language="${doc.defaultLanguage}" target-language="${lang}" datatype="plaintext">\n    <body>\n${units.join("\n")}\n    </body>\n  </file>\n</xliff>\n`;
}

/** Reads a file made by either of the two, and returns what is new in it. */
export function readTranslations(doc: Bot, name: string, text: string): Op[] | string {
  const known = new Map(texts(doc).map((t) => [t.id, t]));
  const ops: Op[] = [];
  const put = (id: string, lang: string, value: string) => {
    const t = known.get(id);
    if (t && doc.languages.includes(lang) && value.trim() && value !== t.value[lang]) ops.push({ path: [...t.path, lang], value });
  };
  if (/\.xlf{1,2}$|\.xliff$/i.test(name) || text.trimStart().startsWith("<?xml")) {
    const x = new DOMParser().parseFromString(text, "application/xml");
    if (x.querySelector("parsererror")) return "That file isn't valid XLIFF.";
    for (const f of x.querySelectorAll("file")) for (const u of f.querySelectorAll("trans-unit")) put(u.getAttribute("id") ?? "", f.getAttribute("target-language") ?? "", u.querySelector("target")?.textContent ?? "");
    return ops;
  }
  const [head, ...rows] = readCsv(text);
  if (!head || head[0] !== "id") return "The first column of the file has to be “id”, as in the file you saved from here.";
  for (const r of rows) head.forEach((lang, i) => { if (i > 1) put(r[0], lang, r[i] ?? ""); });
  return ops;
}
