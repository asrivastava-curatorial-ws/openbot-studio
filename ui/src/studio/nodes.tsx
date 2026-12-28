import {
  Bot, CalendarClock, CircleStop, ClipboardList, CodeXml, Compass, CornerUpLeft, Database, DatabaseZap, FileCog, Flag, GitFork, Globe, Headset, Hourglass, Layers, ListChecks, ListFilter, Mail, MessageSquare, Play, Repeat,
  Shuffle, Split, Stamp, Table2, Variable, Workflow, Wrench,
} from "lucide-preact";
import type { Bot as BotDoc, Kind, L10n, Node } from "../lib/types";
import { uid } from "../lib/ui";
import { MAIN, tableName } from "./state";

interface KindInfo { name: string; group: string; color: string; icon: any; about: string; also?: string; data: () => any }
export const KINDS: Record<Kind, KindInfo> = {
  start: { name: "Start", group: "", color: "var(--dim)", icon: Play, about: "Where this flow begins.", data: () => ({}) },
  message: { name: "Message", group: "Talk", color: "var(--blue)", icon: MessageSquare, about: "Says something, with a picture, sound, video, file or links.", also: "text send say image video audio file link button", data: () => ({ texts: [{}] }) },
  question: { name: "Question", group: "Talk", color: "var(--green)", icon: ListChecks, about: "Asks, checks the answer and remembers it.", also: "ask input choice button date time rating file email phone", data: () => ({ text: {}, expect: "text", var: "", choices: [], retry: {}, maxRetries: 2, skipKnown: true }) },
  form: { name: "Form", group: "Talk", color: "var(--green)", icon: ClipboardList, about: "Asks several questions, in any order the visitor answers them.", also: "fields booking slots registration survey", data: () => ({ text: {}, fields: [{ id: uid(), label: {}, text: {}, expect: "text", var: "", choices: [] }], confirm: true }) },
  route: { name: "Topics", group: "Talk", color: "var(--purple)", icon: GitFork, about: "Listens and picks a path by what was meant.", also: "intent understand classify listen menu", data: () => ({ text: {}, wait: true, threshold: 0.55, useAi: false, intents: [{ id: uid(), label: "Topic 1", phrases: [] }] }) },
  ai: { name: "AI reply", group: "Talk", color: "var(--pink)", icon: Bot, about: "A language model answers, reads your documents and can run flows.", also: "agent llm gpt model tools generate", data: () => ({ instructions: "", input: "{{last}}", start: "auto", useKnowledge: true, grounded: false, top: 4, history: 8, keepGoing: false, exits: [], var: "", fallback: {} }) },
  agent: { name: "Agent", group: "Talk", color: "var(--pink)", icon: Compass, about: "Puts one of the bot's agents to work: with tools, rules and a job to finish.", also: "ai assistant llm tools mcp autonomous", data: () => ({ agent: "", input: "{{last}}", start: "auto", keepGoing: true, exits: [], say: true, var: "" }) },
  knowledge: { name: "Find in documents", group: "Talk", color: "var(--cyan)", icon: Database, about: "Quotes the best matching sentence. Needs no model.", also: "search knowledge faq rag", data: () => ({ query: "{{last}}", start: "auto", top: 3, minScore: 0.35, say: true, var: "" }) },
  condition: { name: "Condition", group: "Logic", color: "var(--amber)", icon: Split, about: "Takes a path depending on what is known.", also: "if branch choice", data: () => ({ branches: [{ id: uid(), label: "", expr: "" }] }) },
  set: { name: "Set values", group: "Logic", color: "var(--cyan)", icon: Variable, about: "Stores or calculates variables.", also: "variable assign calculate", data: () => ({ items: [{ var: "", value: "" }] }) },
  split: { name: "Split visitors", group: "Logic", color: "var(--amber)", icon: Shuffle, about: "Sends a share of visitors each way, to compare them.", also: "random ab test experiment percent", data: () => ({ ways: [{ id: uid(), label: "A", share: 50 }, { id: uid(), label: "B", share: 50 }] }) },
  loop: { name: "For each", group: "Logic", color: "var(--amber)", icon: Repeat, about: "Goes through a list, one item at a time.", also: "loop repeat iterate list", data: () => ({ list: "", item: "item", index: "" }) },
  data: { name: "Work on a list", group: "Logic", color: "var(--cyan)", icon: ListFilter, about: "Filters, sorts, groups, joins or reshapes rows.", also: "filter sort limit unique aggregate merge transform dedupe data", data: () => ({ list: "", ops: [{ what: "filter", filters: [{ column: "", is: "is", value: "" }] }], var: "rows" }) },
  batch: { name: "Several at once", group: "Flows", color: "var(--purple)", icon: Layers, about: "Runs a flow for every item of a list, or several flows, at the same time.", also: "parallel batch map concurrently merge", data: () => ({ what: "each", flow: "", list: "", item: "item", values: [], atOnce: 4, var: "results" }) },
  pause: { name: "Wait", group: "Logic", color: "var(--dim)", icon: Hourglass, about: "Pauses for a moment, until a time, or until another program calls.", also: "delay sleep typing moment", data: () => ({ seconds: 2, typing: true }) },
  code: { name: "Run code", group: "Logic", color: "var(--orange)", icon: CodeXml, about: "A few lines of JavaScript, in a sandbox on the server.", also: "javascript script function", data: () => ({ code: "", save: [], timeout: 5 }) },
  flow: { name: "Run a flow", group: "Flows", color: "var(--purple)", icon: Workflow, about: "Runs another flow of this bot and comes back.", also: "subflow call jump reuse component", data: () => ({ flow: "", values: [], back: true }) },
  later: { name: "Do it later", group: "Flows", color: "var(--purple)", icon: CalendarClock, about: "Starts a flow for this visitor at a later time.", also: "reminder schedule timer follow up", data: () => ({ flow: "", after: 1, unit: "days", at: "", cancel: false }) },
  end: { name: "End", group: "Flows", color: "var(--dim)", icon: CircleStop, about: "Finishes the conversation, or goes back to the flow that called.", also: "stop finish return", data: () => ({ text: {} }) },
  table: { name: "Table", group: "Data", color: "var(--cyan)", icon: Table2, about: "Finds, adds or changes rows in one of the bot's tables.", also: "database rows record store lookup", data: () => ({ table: "", op: "find", filters: [], values: [], top: 10, var: "rows" }) },
  tool: { name: "Use a tool", group: "Data", color: "var(--orange)", icon: Wrench, about: "Uses one of the bot's tools, such as a service from an OpenAPI description or an MCP server.", also: "mcp openapi service connector integration", data: () => ({ tool: "", values: [], var: "result", save: [] }) },
  sql: { name: "Ask a database", group: "Data", color: "var(--cyan)", icon: DatabaseZap, about: "Runs a query on PostgreSQL, MySQL, MariaDB or SQLite.", also: "sql query postgres mysql mariadb sqlite select", data: () => ({ server: "", query: "", values: [], top: 1000, var: "rows" }) },
  file: { name: "File", group: "Data", color: "var(--green)", icon: FileCog, about: "Reads a file, or makes one: PDF and Word texts, CSV, Excel, JSON.", also: "read write pdf csv excel xlsx json download save folder document", data: () => ({ op: "read", file: "{{file.url}}", form: "", name: "", kind: "csv", data: "", folder: "", var: "content" }) },
  approve: { name: "Ask for approval", group: "Data", color: "var(--red)", icon: Stamp, about: "Waits until a colleague has decided, in the inbox or by email.", also: "human review confirm decision sign off", data: () => ({ title: "", text: "", fields: [], ways: [{ id: "yes", name: "Approve", about: "" }, { id: "no", name: "Decline", about: "" }], wait: 2, unit: "days", team: "", mail: "", say: {}, var: "decision" }) },
  answer: { name: "Answer the caller", group: "Data", color: "var(--orange)", icon: CornerUpLeft, about: "What the program that called this flow gets back.", also: "respond webhook response http reply", data: () => ({ status: 200, headers: [], body: "" }) },
  api: { name: "Call an API", group: "Data", color: "var(--orange)", icon: Globe, about: "Fetches from or sends to another system.", also: "http request webhook rest", data: () => ({ method: "GET", url: "", headers: [], body: "", timeout: 10, save: [] }) },
  email: { name: "Send an email", group: "Data", color: "var(--orange)", icon: Mail, about: "Writes to a visitor or a colleague.", also: "mail smtp message", data: () => ({ to: "", replyTo: "", subject: {}, text: {} }) },
  track: { name: "Count a result", group: "Data", color: "var(--green)", icon: Flag, about: "Marks something worth counting, such as a booking.", also: "goal conversion analytics event", data: () => ({ name: "", values: [] }) },
  handoff: { name: "Ask a person", group: "Data", color: "var(--red)", icon: Headset, about: "Lets your staff take over from the inbox.", also: "human agent operator live chat transfer", data: () => ({ text: {}, note: "", timeout: 120 }) },
};
/** What can be done with a list: its name in the file, what to call it, and in a few words. */
export const WORK: [string, string, string][] = [
  ["filter", "Keep only some rows", "filters"], ["sort", "Put them in order", "sorts"], ["limit", "Take the first ones", "limits"], ["unique", "Remove doubles", "removes doubles"], ["pick", "Choose or work out columns", "picks columns"],
  ["group", "Group and count", "groups"], ["join", "Join with another list", "joins"], ["split", "One row for each entry of a column", "splits"], ["chunk", "Pack into groups of a size", "packs"],
];

export const ADDABLE = (Object.keys(KINDS) as Kind[]).filter((k) => k !== "start");
export const GROUPS = ["Talk", "Logic", "Flows", "Data"];

export const pick = (t: L10n | undefined, lang: string, bot: BotDoc) =>
  t?.[lang]?.trim() || t?.[bot.defaultLanguage]?.trim() || Object.values(t ?? {}).find((x) => x?.trim()) || "";

export const flowOf = (n: { flow?: string }) => n.flow || MAIN;
export const flowName = (doc: BotDoc, id: string) => (id === MAIN ? doc.flows?.[MAIN]?.name?.trim() || "Main flow" : doc.flows?.[id]?.name?.trim() || "Unnamed flow");
/** Every flow in the order they are listed. */
export const flowIds = (doc: BotDoc) => [MAIN, ...Object.entries(doc.flows ?? {}).filter(([id]) => id !== MAIN).sort((a, b) => (a[1].order ?? 0) - (b[1].order ?? 0) || a[1].name.localeCompare(b[1].name)).map((x) => x[0])];

/** The named ways out of a flow, in reading order. The engine lists them the same way. */
export function exits(doc: BotDoc, flow: string): string[] {
  const ends = Object.values(doc.nodes).filter((n) => n.type === "end" && flowOf(n) === flow && n.data?.back && n.data?.exit?.trim());
  const names = ends.sort((a, b) => a.y - b.y || a.x - b.x).map((n) => n.data.exit.trim() as string);
  return [...new Set(names)].filter((x) => x !== "next");
}

export interface Port { id: string; label: string; quiet?: boolean }

/** The exits of a step: an id and what to call it. */
export function ports(n: Node, lang: string, bot: BotDoc): Port[] {
  const d = n.data ?? {};
  const other = (label: string) => ({ id: "else", label, quiet: true });
  switch (n.type) {
    case "start": case "message": case "set": case "pause": case "later": case "track": case "answer": return [{ id: "next", label: "Then" }];
    case "question": {
      const named = (d.choices ?? []).map((c: any) => ({ id: c.id, label: pick(c.label, lang, bot) || "Choice" }));
      if (d.expect === "choice") return [...named, ...(d.list?.trim() ? [{ id: "next", label: "Any from the list" }] : []), other("No match")];
      if (d.expect === "yesno") return [{ id: "yes", label: "Yes" }, { id: "no", label: "No" }, other("Neither")];
      return [{ id: "next", label: d.optional ? "Answered or skipped" : "Answered" }, other("No valid answer")];
    }
    case "form": return [{ id: "next", label: "Everything answered" }, other("Given up")];
    case "route": return [...(d.intents ?? []).map((i: any) => ({ id: i.id, label: i.label || "Topic" })), other("Anything else")];
    case "condition": return [...(d.branches ?? []).map((b: any) => ({ id: b.id, label: b.label || b.expr || "If…" })), other("Otherwise")];
    case "split": {
      const all = (d.ways ?? []).reduce((n: number, w: any) => n + (Number(w.share) || 0), 0) || 1;
      return (d.ways ?? []).map((w: any) => ({ id: w.id, label: `${w.label || "Way"} (${Math.round((w.share / all) * 100)}%)` }));
    }
    case "loop": return [{ id: "each", label: "For each one" }, { id: "next", label: "Afterwards" }];
    case "flow": return d.back === false ? [] : [...exits(bot, d.flow).map((x) => ({ id: x, label: x })), { id: "next", label: "Then" }];
    case "ai": return [{ id: "next", label: d.keepGoing ? "Finished chatting" : "Answered" }, other("Couldn't answer")];
    case "agent": return [...(bot.agents?.[d.agent]?.exits ?? []).map((x) => ({ id: x.id, label: x.name || x.id })), { id: "next", label: d.keepGoing === false ? "Answered" : "Finished" }, other("Couldn't do it")];
    case "approve": return [...(d.ways ?? []).map((w: any) => ({ id: w.id, label: w.name || w.id })), other("Nobody decided")];
    case "data": case "batch": case "file": case "sql": case "tool": return [{ id: "next", label: "Worked" }, other("Failed")];
    case "knowledge": return [{ id: "next", label: "Found" }, other("Not found")];
    case "table": return [{ id: "next", label: d.op === "find" || !d.op ? "Found" : "Done" }, other(d.op === "add" ? "Failed" : "Nothing fits")];
    case "api": case "code": return [{ id: "next", label: "Worked" }, other("Failed")];
    case "email": return [{ id: "next", label: "Sent" }, other("Not sent")];
    case "handoff": return [{ id: "next", label: "Handed back" }, other("Nobody replied")];
    default: return [];
  }
}

const sorted = (list: any[] | undefined, key = "var") => (list ?? []).filter((i) => i[key]);

/** The line under a step's name on the canvas. */
export function preview(n: Node, lang: string, bot: BotDoc): string {
  const d = n.data ?? {};
  switch (n.type) {
    case "start": return d.on === "phrases" ? (d.phrases?.length ? `When someone says “${d.phrases[0]}”` : "Add phrases it listens for") : d.on === "event" ? `When “${d.event || "…"}” happens` : d.on === "idle" ? `After ${d.after ?? 60} s of silence` : "";
    case "message": return pick(d.texts?.[0], lang, bot) || (d.image ? "Picture, sound or file" : d.links?.length ? "Links" : "Write a message");
    case "question": return pick(d.text, lang, bot) || "Write a question";
    case "form": return sorted(d.fields).map((f: any) => pick(f.label, lang, bot) || f.var).join(", ") || pick(d.text, lang, bot) || "Add questions";
    case "route": return pick(d.text, lang, bot) || (d.wait === false ? "Sorts the last message" : "Waits for a message");
    case "set": return sorted(d.items).map((i: any) => `${i.var} = ${String(i.value).replace(/^=/, "")}`).join("; ") || "Choose a variable";
    case "loop": return d.list ? `${d.item || "item"} in ${d.list}` : "Choose a list";
    case "pause": return d.at ? `Until ${d.at.replace(/^=/, "")}` : d.call && !d.seconds ? "Until another program calls" : `${d.seconds ?? 2} ${d.unit ?? "seconds"}${d.call ? ", or until called" : ""}`;
    case "agent": { const a = bot.agents?.[d.agent]; return a ? `${a.icon ?? "🧭"} ${a.name || "Agent"}` : "Choose an agent"; }
    case "data": return (d.ops ?? []).map((o: any) => WORK.find((w) => w[0] === o.what)?.[2] ?? o.what).join(", ") || "Say what to do with the list";
    case "batch": return d.what === "all" ? (d.flows ?? []).map((f: string) => flowName(bot, f)).join(" + ") || "Choose the flows" : d.flow ? `${flowName(bot, d.flow)} for each ${d.item || "item"}` : "Choose a flow";
    case "approve": return d.title || "Say what has to be decided";
    case "answer": return `${d.status ?? 200}${d.body ? `: ${d.body.trim().split("\n")[0]}` : ""}`;
    case "file": return d.op === "make" ? `Makes ${d.name || `a ${d.kind ?? "csv"} file`}` : d.op === "save" ? `Keeps ${d.file || "a file"}` : d.op === "list" ? `Files in ${d.folder || "a folder"}` : d.file ? `Reads ${d.file}` : "Choose a file";
    case "sql": return d.query?.trim().split("\n")[0] || "Write a query";
    case "tool": return bot.tools?.[d.tool]?.name || "Choose a tool";
    case "code": return d.code?.trim().split("\n").find((l: string) => l.trim() && !l.trim().startsWith("//"))?.trim() || "Write some JavaScript";
    case "flow": return d.flow ? flowName(bot, d.flow) : "Choose a flow";
    case "later": return d.cancel ? `Not any more: ${d.flow ? flowName(bot, d.flow) : "…"}` : `${d.flow ? flowName(bot, d.flow) : "Choose a flow"} ${d.at ? `at ${d.at.replace(/^=/, "")}` : `in ${d.after ?? 1} ${d.unit ?? "days"}`}`;
    case "table": return d.table ? `${{ find: "Find in", add: "Add to", change: "Change in", remove: "Remove from", count: "Count in" }[d.op as string] ?? "Find in"} ${tableName(d.table)}` : "Choose a table";
    case "email": return d.to ? `To ${d.to}` : "Say who it goes to";
    case "track": return d.name || "Name the result";
    case "ai": return d.instructions?.trim() || (d.grounded ? "Answers only from documents" : d.useKnowledge !== false ? "Answers with your documents" : "Answers freely");
    case "knowledge": return d.say === false ? "Looks it up quietly" : "Quotes your documents";
    case "api": return d.url ? `${d.method ?? "GET"} ${d.url.replace(/^https?:\/\//, "")}` : "Enter an address";
    case "handoff": return pick(d.text, lang, bot) || (d.team ? `Calls ${d.team}` : "Calls a member of staff");
    case "end": return d.back ? `Goes back${d.exit ? `: ${d.exit}` : ""}` : pick(d.text, lang, bot);
    default: return "";
  }
}

export const W = 236;
export const HEAD = 34;
export const TEXT = 40;
export const PORT = 25;
const plain = new Set<Kind>(["condition", "split"]);
export const hasPreview = (n: Node) =>
  n.type === "start" ? !!n.data?.on : n.type === "end" ? !!n.data?.back || Object.values(n.data?.text ?? {}).some(Boolean) : !plain.has(n.type);
export const height = (n: Node, count: number) => HEAD + (hasPreview(n) ? TEXT : 0) + count * PORT + (count ? 7 : 0);
export const portY = (n: Node, i: number) => HEAD + (hasPreview(n) ? TEXT : 0) + i * PORT + PORT / 2;

/** What every conversation knows by itself. */
export const KNOWN: [string, string][] = [
  ["last", "the visitor's last message"], ["lang", "language code"], ["channel", "where they write from, such as widget or telegram"], ["open", "whether it is opening time"], ["contact.name", "remembered for the next visit"], ["bot", "its name"],
];

/** Every variable the bot can know, for suggestions. */
export function variables(bot: BotDoc): string[] {
  const out = new Set([...KNOWN.map((k) => k[0]), ...Object.keys(bot.variables ?? {})]);
  for (const n of Object.values(bot.nodes)) {
    const d = n.data ?? {};
    if (d.var) out.add(d.var);
    if (n.type === "approve") for (const f of d.fields ?? []) if (f.var) out.add(f.var);
    if (n.type === "batch" && d.what !== "all" && d.item) out.add(d.item);
    if (n.type === "loop") [d.item, d.index].forEach((v) => v && out.add(v));
    for (const i of [...sorted(d.items), ...sorted(d.save), ...sorted(d.fields), ...(n.type === "flow" ? sorted(d.values) : [])]) out.add(i.var);
  }
  for (const e of Object.values(bot.entities ?? {})) if (e.name.trim()) out.add(e.name.trim());
  for (const f of Object.values(bot.flows ?? {})) for (const i of f.inputs ?? []) if (i.name.trim()) out.add(i.name.trim());
  for (const a of Object.values(bot.agents ?? {})) for (const r of a.results ?? []) if (r.name.trim()) out.add(r.name.trim());
  return [...out];
}

/** Every text of a step that people may search for. */
export function words(value: unknown): string {
  if (typeof value === "string") return value;
  if (!value || typeof value !== "object") return "";
  return Object.values(value).map(words).join(" ");
}
