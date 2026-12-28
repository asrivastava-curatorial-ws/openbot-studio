import { Bot as BotIcon, Compass, Languages, Play, Search, Settings2, Table2, Timer, Workflow, Wrench, Zap } from "lucide-preact";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import { bot } from "../lib/doc";
import { get } from "../lib/net";
import type { Bot } from "../lib/types";
import { Text } from "../lib/ui";
import { agentIds } from "./Agents";
import { flowIds, flowName, flowOf, KINDS, preview, words } from "./nodes";
import { routineIds } from "./Runs";
import { beside, editing, flow, go, isOwner, languageName, MAIN, palette, publishing, running, selected, tables, testing } from "./state";

interface Hit { icon: any; color?: string; name: string; note?: string; find?: string; run: () => void }

/** Goes anywhere and does anything by typing a few letters. Ctrl+K. */
export function Palette({ doc }: { doc: Bot | null }) {
  const [query, setQuery] = useState("");
  const [on, setOn] = useState(0);
  const [bots, setBots] = useState<any[]>([]);
  const ref = useRef<HTMLDialogElement>(null);
  const list = useRef<HTMLDivElement>(null);
  // At once, or the first letters typed after Ctrl+K would go to the canvas behind it.
  useLayoutEffect(() => { ref.current?.showModal(); }, []);
  useEffect(() => { get("/api/bots").then(setBots, () => {}); }, []);
  const close = () => { palette.value = false; };
  const at = (tab: string) => () => go(`/bot/${doc!.id}/${tab}`);
  const show = (id: string) => () => { const n = doc!.nodes[id]; flow.value = flowOf(n); selected.value = [id]; beside.value = ""; go(`/bot/${doc!.id}/flow`); };

  const actions: Hit[] = doc ? [
    { icon: Play, name: "Test the bot", find: "run try chat", run: () => { testing.value = true; at("flow")(); } },
    ...(flow.value !== MAIN ? [{ icon: Zap, name: "Run this flow", find: "try start execute", run: () => { testing.value = false; running.value = true; at("flow")(); } }] : []),
    { icon: Zap, name: "Publish", find: "live deploy", run: () => { publishing.value = true; } },
    { icon: Zap, name: "Undo", note: "Ctrl+Z", run: () => bot.undo() },
    { icon: Zap, name: "Redo", note: "Ctrl+Shift+Z", run: () => bot.redo() },
    { icon: Zap, name: "Comments", run: () => { beside.value = "comments"; at("flow")(); } },
    { icon: Zap, name: "History", find: "versions restore", run: () => { beside.value = "history"; at("flow")(); } },
    ...([["flow", "Flow", "canvas steps"], ["agents", "Agents", "ai worker assistant"], ["tools", "Tools", "api openapi curl mcp services"], ["runs", "Automate", "automations runs schedule webhook form executions log"], ["texts", "Texts", "translate find replace words"], ["knowledge", "Documents", "pdf website"], ["tables", "Tables and lists", "data entities rows"], ["tests", "Tests", ""], ["improve", "Improve", "misunderstood training topics"], ["results", "Results", "analytics statistics numbers"], ["people", "People", "contacts broadcast"], ["look", "Look", "colour avatar kiosk"], ["publish", "Share", "links website api versions"]] as const).map(([tab, name, find]): Hit => ({ icon: Settings2, name: `Open ${name}`, find, run: at(tab) })),
    ...doc.languages.filter((l) => l !== editing.value && doc.languages.length > 1).map((l): Hit => ({ icon: Languages, name: `Write in ${languageName(l)}`, run: () => { editing.value = l; } })),
    ...flowIds(doc).map((id): Hit => ({ icon: Workflow, color: "var(--purple)", name: flowName(doc, id), note: "Flow", run: () => { flow.value = id; selected.value = []; at("flow")(); } })),
    ...agentIds(doc).map((id): Hit => ({ icon: Compass, color: "var(--pink, var(--purple))", name: doc.agents![id].name, note: "Agent", run: at(`agents/${id}`) })),
    ...routineIds(doc).map((id): Hit => ({ icon: Timer, color: "var(--amber)", name: doc.routines![id].name, note: "Automation", run: at(`runs/${id}`) })),
    ...Object.entries(doc.tools ?? {}).map(([id, t]): Hit => ({ icon: Wrench, color: "var(--cyan)", name: t.name, note: "Tool", run: at(`tools/${id}`) })),
    ...tables.value.map((t): Hit => ({ icon: Table2, color: "var(--cyan)", name: t.name, note: "Table", run: at("tables") })),
  ] : [];
  const places: Hit[] = [
    { icon: BotIcon, name: "All bots", run: () => go("/") }, { icon: BotIcon, name: "Inbox", run: () => go("/inbox") },
    ...(isOwner.value ? ([["ai", "AI model"], ["voice", "Voice and models"], ["channels", "Channels"], ["tools", "Tools and databases"], ["apis", "APIs"], ["languages", "Languages"], ["translation", "Translation"], ["email", "Email"], ["secrets", "Passwords and keys"], ["keys", "API keys"], ["hooks", "Webhooks"], ["people", "Accounts"], ["teams", "Teams and saved replies"], ["network", "Sharing"], ["storage", "Storage"], ["backups", "Backups"], ["safety", "Safety"], ["activity", "Activity"]] as const).map(([p, name]): Hit => ({ icon: Settings2, name: `Settings: ${name}`, run: () => go(`/settings/${p}`) })) : []),
    ...bots.filter((b) => b.id !== doc?.id).map((b): Hit => ({ icon: BotIcon, color: b.accent, name: b.name, note: "Bot", run: () => go(`/bot/${b.id}/flow`) })),
  ];
  const q = query.trim().toLowerCase();
  const fits = (h: Hit) => q.split(/\s+/).every((w) => `${h.name} ${h.note ?? ""} ${h.find ?? ""}`.toLowerCase().includes(w));
  const first = (a: string, b: string) => Number(b.toLowerCase().startsWith(q)) - Number(a.toLowerCase().startsWith(q));
  const steps: Hit[] = doc && q ? Object.values(doc.nodes).map((n) => ({ n, text: `${n.title ?? ""} ${KINDS[n.type].name} ${n.id} ${words(n.data)}` })).filter(({ text }) => text.toLowerCase().includes(q)).sort((a, b) => first(a.n.title ?? "", b.n.title ?? "")).slice(0, 40)
    .map(({ n }): Hit => ({ icon: KINDS[n.type].icon, color: KINDS[n.type].color, name: n.title || KINDS[n.type].name, note: `${preview(n, editing.value, doc)}${flowOf(n) === "main" ? "" : ` (${flowName(doc, flowOf(n))})`}`, run: show(n.id) })) : [];
  const hits = [...actions.filter(fits), ...places.filter(fits)].sort((a, b) => first(a.name, b.name)).slice(0, q ? 12 : 60).concat(steps);
  const run = (h?: Hit) => { if (h) { close(); h.run(); } };
  useEffect(() => { list.current?.querySelector(".on")?.scrollIntoView({ block: "nearest" }); }, [on]);
  const key = (e: KeyboardEvent) => {
    if (e.key === "ArrowDown") setOn(Math.min(on + 1, hits.length - 1));
    else if (e.key === "ArrowUp") setOn(Math.max(on - 1, 0));
    else if (e.key === "Enter") run(hits[on]);
    else return;
    e.preventDefault();
  };
  return (
    <dialog ref={ref} class="palette" aria-label="Go to or do" onClose={close} onClick={(e) => { if (e.target === ref.current) close(); }} onKeyDown={key}>
      <div class="searchbox"><Search size={16} /><Text value={query} onChange={(v) => { setQuery(v); setOn(0); }} autoFocus placeholder={doc ? "A step, a text, a page or an action" : "A bot, a page or an action"} aria-label="Search" /></div>
      <div class="hits" ref={list} role="listbox">
        {hits.map((h, i) => { const Icon = h.icon; return <button type="button" role="option" aria-selected={i === on} key={`${h.name}${h.note}${i}`} class={i === on ? "on" : ""} onPointerMove={() => setOn(i)} onClick={() => run(h)}><Icon size={15} color={h.color ?? "var(--dim)"} /><span class="clip">{h.name}</span>{h.note && <span class="dim small clip grow">{h.note}</span>}</button>; })}
        {!hits.length && <p class="dim" style="padding:14px">Nothing has that.</p>}
      </div>
    </dialog>
  );
}
