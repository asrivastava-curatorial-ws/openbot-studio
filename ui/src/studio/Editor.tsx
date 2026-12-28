import { ChartColumn, Compass, FileText, FlaskConical, GraduationCap, Languages, Palette as PaletteIcon, Share2, Table2, Timer, Users, Workflow, Wrench } from "lucide-preact";
import { useEffect, useState } from "preact/hooks";
import { bot } from "../lib/doc";
import type { Bot } from "../lib/types";
import { Agents } from "./Agents";
import { loadRemarks } from "./Comments";
import { Flow } from "./Flow";
import { Improve } from "./Improve";
import { check, Inspector } from "./Inspector";
import { Knowledge } from "./Knowledge";
import { LookPage } from "./LookPage";
import { flowOf, KINDS } from "./nodes";
import { People } from "./People";
import { PublishDialog, PublishPage } from "./PublishPage";
import { Results } from "./Results";
import { Runs, RunPanel } from "./Runs";
import { beside, editing, flow, go, held, issues, known, MAIN, passed, publishing, remarks, running, selected, stops, tables, testing, traffic } from "./state";
import { loadTables, Tables } from "./Tables";
import { TestPanel } from "./Test";
import { Tests } from "./Tests";
import { Texts } from "./Texts";
import { Tools } from "./Tools";

const TABS: [string, string, any][] = [
  ["flow", "Flow", Workflow], ["agents", "Agents", Compass], ["tools", "Tools", Wrench], ["runs", "Automate", Timer], ["texts", "Texts", Languages], ["knowledge", "Documents", FileText], ["tables", "Tables", Table2], ["look", "Look", PaletteIcon], ["tests", "Tests", FlaskConical],
  ["improve", "Improve", GraduationCap], ["results", "Results", ChartColumn], ["people", "People", Users], ["publish", "Share", Share2],
];

export function Editor({ id, tab, sub }: { id: string; tab: string; sub?: string }) {
  const doc = bot.doc.value;
  const [gone, setGone] = useState("");
  useEffect(() => {
    selected.value = stops.value = issues.value = remarks.value = tables.value = passed.value = [];
    known.value = {};
    running.value = false;
    traffic.value = null;
    flow.value = MAIN;
    beside.value = held.value = "";
    setGone("");
    bot.open(id);
    loadTables(id);
    loadRemarks(id);
    const f = (m: any) => {
      if (m.t === "gone") setGone(m.error);
      if (m.t === "comments" && m.bot === id) loadRemarks(id);
      if (m.t === "rows" && m.bot === id) loadTables(id);
      if (m.t !== "doc") return;
      if (!m.doc.languages.includes(editing.peek())) editing.value = m.doc.defaultLanguage;
      if (flow.peek() !== MAIN && !m.doc.flows?.[flow.peek()]) flow.value = MAIN;
    };
    bot.heard.add(f);
    return () => { bot.heard.delete(f); bot.close(); testing.value = false; };
  }, [id]);
  // Look for problems a moment after each saved change.
  useEffect(() => {
    if (!doc || !bot.saved.value) return;
    const timer = setTimeout(() => check(id), 500);
    return () => clearTimeout(timer);
  }, [doc, bot.saved.value]);

  // An address can lead straight to one flow.
  const ready = doc?.id === id;
  useEffect(() => { if (ready && tab === "flow" && sub && (sub === MAIN || doc!.flows?.[sub])) flow.value = sub; }, [ready, tab, sub]);

  if (gone) return <main class="page"><h1>{gone}</h1><p><a href="#/">All bots</a></p></main>;
  if (!doc || doc.id !== id) return null;
  return (
    <div class="editor">
      <nav class="rail" aria-label="Parts of the bot">
        {TABS.map(([t, name, Icon]) => <a key={t} href={`#/bot/${id}/${t}`} class={tab === t ? "on" : ""} aria-current={tab === t ? "page" : undefined}><Icon size={18} aria-hidden="true" /><span>{name}</span></a>)}
      </nav>
      {tab === "agents" ? <Agents doc={doc} id={sub} /> : tab === "tools" ? <Tools doc={doc} id={sub} /> : tab === "runs" ? <Runs doc={doc} id={sub} /> : tab === "knowledge" ? <Knowledge doc={doc} /> : tab === "look" ? <LookPage doc={doc} /> : tab === "publish" ? <PublishPage doc={doc} /> : tab === "texts" ? <Texts doc={doc} />
        : tab === "tables" ? <Tables doc={doc} /> : tab === "tests" ? <Tests doc={doc} /> : tab === "improve" ? <Improve doc={doc} /> : tab === "results" ? <Results doc={doc} /> : tab === "people" ? <People doc={doc} /> : <>
          <Flow doc={doc} />
          <Inspector doc={doc} />
        </>}
      {testing.value && tab === "flow" && <TestPanel doc={doc} onClose={() => { testing.value = false; }} />}
      {running.value && tab === "flow" && <RunPanel doc={doc} onClose={() => { running.value = false; }} />}
      {publishing.value && <PublishDialog doc={doc} onClose={() => { publishing.value = false; }} />}
    </div>
  );
}

/** What stands in the way of publishing, and what may be worth a look. */
export function Problems({ doc, onClose }: { doc: Bot; onClose: () => void }) {
  useEffect(() => {
    const shut = (e: Event) => { if (!(e.target as Element).closest(".pop, .popper")) onClose(); };
    addEventListener("pointerdown", shut, true);
    return () => removeEventListener("pointerdown", shut, true);
  }, []);
  const list = [...issues.value].sort((a, b) => Number(b.error) - Number(a.error));
  return (
    <div class="pop" role="dialog" aria-label="Problems">
      {!list.length && <p class="dim">No problems found.</p>}
      {list.map((i) => {
        const n = doc.nodes[i.node ?? ""];
        const [kind, ref] = (i.about ?? "").split(":");
        const about = kind === "agent" ? doc.agents?.[ref]?.name : kind === "tool" ? doc.tools?.[ref]?.name : kind === "routine" ? doc.routines?.[ref]?.name : "";
        const page = { agent: "agents", tool: "tools", routine: "runs" }[kind];
        const show = () => { if (n) { flow.value = flowOf(n); selected.value = [n.id]; } go(`/bot/${doc.id}/${page ? `${page}/${ref}` : "flow"}`); onClose(); };
        return <button type="button" class="problem" key={`${i.node}${i.about}${i.text}`} onClick={show}><i class={`dot ${i.error ? "red" : ""}`} /><span>{(n || about) && <b>{n ? n.title || KINDS[n.type].name : about}: </b>}{i.text}</span></button>;
      })}
    </div>
  );
}
