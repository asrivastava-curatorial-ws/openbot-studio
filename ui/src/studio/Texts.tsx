import { Download, FileUp, Languages, Replace, Search } from "lucide-preact";
import { useMemo, useState } from "preact/hooks";
import { bot, type Op } from "../lib/doc";
import { get, post, put } from "../lib/net";
import type { Bot } from "../lib/types";
import { ago, attempt, Button, count, Dialog, Field, IconButton, menuUnder, pickFile, Select, Text, toast, Toggle, useLoad, useSettled } from "../lib/ui";
import { variables } from "./nodes";
import { can, editing, go, isRtl, languageName, nativeName, saveText, selected } from "./state";
import { find, readTranslations, renameVariable, replace, texts, toCsv, toXliff } from "./wording";

const STEP = 80;

/** All the bot's texts side by side in two languages. */
export function Texts({ doc }: { doc: Bot }) {
  const main = doc.defaultLanguage;
  const others = doc.languages.filter((l) => l !== main);
  const lang = others.includes(editing.value) ? editing.value : others[0] ?? "";
  const [query, setQuery] = useState("");
  const [only, setOnly] = useState("");
  const [shown, setShown] = useState(STEP);
  const [box, open] = useState<"" | "replace" | "translate" | "memory">("");
  const all = useMemo(() => texts(doc), [doc]);
  const empty = all.filter((t) => t.value[main]?.trim() && !t.value[lang]?.trim());
  const q = query.trim().toLowerCase();
  const list = all.filter((t) => (only !== "missing" || empty.includes(t)) && (!q || [t.where, t.value[main], t.value[lang]].some((x) => x?.toLowerCase().includes(q))));
  const bring = async () => {
    const [file] = await pickFile(".csv,.xlf,.xliff,.xml,text/csv");
    if (!file) return;
    const ops = readTranslations(bot.doc.peek()!, file.name, await file.text());
    if (typeof ops === "string") return toast(ops, true);
    if (!ops.length) return toast("Nothing in that file is new.");
    bot.change(...ops);
    toast(`${count(ops.length, "text")} updated. Undo takes them back.`);
  };
  return (
    <main class="page wide">
      <div class="row wrap">
        <h1 class="grow">Texts</h1>
        <Button onClick={() => open("replace")}><Replace size={15} />Find and replace</Button>
        <Button onClick={(e) => menuUnder(e.currentTarget, [
          { label: "CSV, for a spreadsheet", run: () => saveText(`${doc.id}-texts.csv`, toCsv(doc), "text/csv") },
          ...others.map((l) => ({ label: `XLIFF, ${languageName(l)}`, run: () => saveText(`${doc.id}-${l}.xlf`, toXliff(doc, l), "application/xml") })),
        ])}><Download size={15} />Save</Button>
        <Button onClick={bring}><FileUp size={15} />Open</Button>
      </div>
      {!others.length ? <p class="dim">The bot speaks only {languageName(main)}. Add a language under “About this bot” on the flow page to translate its texts here.</p> : (
        <div class="row wrap">
          <div style="width:220px"><Select aria-label="Language to translate into" value={lang} options={others.map((l): [string, string] => [l, languageName(l)])} onChange={(l) => { editing.value = l; setShown(STEP); }} /></div>
          <div style="width:220px"><Select aria-label="Show" value={only} options={[["", `All ${all.length} texts`], ["missing", `${empty.length} not translated`]]} onChange={(v) => { setOnly(v); setShown(STEP); }} /></div>
          <span class="grow" />
          <Button onClick={() => open("memory")}>Earlier translations</Button>
          <Button kind="go" disabled={!empty.length} onClick={() => (can.value.translator ? open("translate") : toast("Translating needs an AI model or a translation service. Set one up in Settings.", true))}><Languages size={15} />Translate {empty.length || ""} missing</Button>
        </div>
      )}
      <div class="searchbox"><Search size={16} /><Text value={query} onChange={(v) => { setQuery(v); setShown(STEP); }} placeholder="Search in texts" aria-label="Search in texts" /></div>
      <div class="texts" style={`--cols:${lang ? 2 : 1}`}>
        <div class="head"><span>Where</span><span>{nativeName(main)}</span>{lang && <span lang={lang} dir="auto">{nativeName(lang)}</span>}</div>
        {list.slice(0, shown).map((t) => (
          <div class="line" key={t.id}>
            {t.node ? <button type="button" class="linkish small" onClick={() => { selected.value = [t.node!]; go(`/bot/${doc.id}/flow`); }}>{t.where}</button> : <span class="dim small">{t.where}</span>}
            <Text rows={rowsFor(t.value[main])} lang={main} dir={isRtl(main) ? "rtl" : undefined} value={t.value[main] ?? ""} onChange={(v) => bot.change({ path: [...t.path, main], value: v })} aria-label={languageName(main)} />
            {lang && <Text key={lang} rows={rowsFor(t.value[lang] || t.value[main])} lang={lang} dir={isRtl(lang) ? "rtl" : undefined} value={t.value[lang] ?? ""} wrong={!t.value[lang]?.trim() && !!t.value[main]?.trim()} onChange={(v) => bot.change({ path: [...t.path, lang], value: v })} aria-label={languageName(lang)} />}
          </div>
        ))}
      </div>
      {list.length > shown && <div><Button onClick={() => setShown(shown + STEP * 2)}>Show {Math.min(STEP * 2, list.length - shown)} more</Button></div>}
      {!list.length && <p class="dim">{all.length ? "Nothing fits that." : "The bot says nothing yet."}</p>}
      {box === "replace" && <ReplaceBox doc={doc} onClose={() => open("")} />}
      {box === "translate" && <Translate doc={doc} lang={lang} onClose={() => open("")} />}
      {box === "memory" && <Memory onClose={() => open("")} />}
    </main>
  );
}

const rowsFor = (t = "") => Math.min(8, Math.max(1, t.split("\n").length, Math.ceil(t.length / 44)));

function ReplaceBox({ doc, onClose }: { doc: Bot; onClose: () => void }) {
  const [what, setWhat] = useState<"text" | "variable">("text");
  const [query, setQuery] = useState("");
  const [by, setBy] = useState("");
  const [lang, setLang] = useState("");
  const [exact, setExact] = useState(false);
  const found = useMemo(() => (what === "text" ? find(doc, query, lang, exact) : []), [doc, query, lang, exact, what]);
  const renames = useMemo(() => (what === "variable" && query && by ? renameVariable(doc, query, by) : []), [doc, query, by, what]);
  const n = what === "text" ? found.length : renames.length;
  const run = () => {
    bot.change(...(what === "text" ? replace(doc, found, query, by, exact) : renames));
    toast(`${count(n, "place")} changed. Undo takes it back.`);
    onClose();
  };
  return (
    <Dialog wide title="Find and replace" onClose={onClose} footer={<><Button onClick={onClose}>Close</Button><Button kind="go" disabled={!n || (what === "variable" && !/^[\p{L}_][\p{L}\p{N}_.]*$/u.test(by))} onClick={run}>{n ? `Replace in ${count(n, "place")}` : "Replace"}</Button></>}>
      <div class="tabs small" role="tablist">{([["text", "Texts"], ["variable", "A variable's name"]] as const).map(([id, name]) => <button key={id} type="button" role="tab" aria-selected={what === id} class={what === id ? "on" : ""} onClick={() => { setWhat(id); setQuery(""); setBy(""); }}>{name}</button>)}</div>
      <div class="two">
        <Field label="Find">{what === "text" ? <Text value={query} onChange={setQuery} autoFocus /> : <Select value={query} options={variables(doc).filter((v) => !["last", "lang", "bot", "open", "channel", "contact.name"].includes(v)).map((v): [string, string] => [v, v])} onChange={setQuery} />}</Field>
        <Field label="Replace with"><Text value={by} onChange={(v) => setBy(what === "variable" ? v.trim() : v)} /></Field>
      </div>
      {what === "text" && <div class="row wrap"><div style="width:220px"><Select aria-label="Language" value={lang} options={[["", "In every language"], ...doc.languages.map((l): [string, string] => [l, `Only ${languageName(l)}`])]} onChange={setLang} /></div><Toggle label="Same capitals" value={exact} onChange={setExact} /></div>}
      {what === "variable" && renames.length > 0 && <p class="dim">Changes it wherever steps store it, show it or calculate with it, also inside code as <code>vars.{query}</code>.</p>}
      {found.slice(0, 60).map((f) => <div class="hit small" key={f.path.join("/")}><button type="button" class="linkish" disabled={!f.node} onClick={() => { selected.value = [f.node!]; go(`/bot/${doc.id}/flow`); onClose(); }}>{f.where}</button><p dir="auto"><Marked text={f.text} query={query} /></p></div>)}
      {found.length > 60 && <p class="dim small">and {found.length - 60} more</p>}
      {what === "text" && query && !found.length && <p class="dim">Nothing found.</p>}
    </Dialog>
  );
}

function Marked({ text, query }: { text: string; query: string }) {
  const at = text.toLowerCase().indexOf(query.toLowerCase());
  if (at < 0) return <>{text}</>;
  const from = Math.max(0, at - 60);
  return <>{from > 0 && "…"}{text.slice(from, at)}<mark>{text.slice(at, at + query.length)}</mark>{text.slice(at + query.length, at + 160)}{text.length > at + 160 && "…"}</>;
}

/** Shows machine translations for the author to correct before they go in. */
function Translate({ doc, lang, onClose }: { doc: Bot; lang: string; onClose: () => void }) {
  const [reply, , error] = useLoad<{ ops: Op[]; failed: number }>(() => bot.settled(() => post(`/api/bots/${doc.id}/translate`, { lang })), [lang]);
  const [edited, setEdited] = useState<Record<number, string>>({});
  const source = (op: Op) => op.path.slice(0, -1).reduce((v: any, k) => v?.[k], doc)?.[doc.defaultLanguage] ?? "";
  const ops = reply?.ops ?? [];
  return (
    <Dialog wide title={`Translate into ${languageName(lang)}`} onClose={onClose}
      footer={<><Button onClick={onClose}>Cancel</Button><Button kind="go" disabled={!ops.length} onClick={() => { bot.change(...ops.map((op, i) => ({ path: op.path, value: edited[i] ?? op.value }))); onClose(); toast(`Added ${count(ops.length, "translation")}.`); }}>Use these</Button></>}>
      {error ? <p class="err">{error}</p> : !reply ? <p class="dim">Translating. This can take a few minutes for a large bot.</p> : <>
        <p class="note amber">A machine wrote these. Have someone who speaks {languageName(lang)} read them before visitors do.{reply.failed > 0 && ` ${count(reply.failed, "text")} came back unusable and ${reply.failed === 1 ? "was" : "were"} left out.`}</p>
        {ops.map((op, i) => (
          <div class="pair" key={i}><p dir="auto">{source(op)}</p><Text rows={2} lang={lang} dir={isRtl(lang) ? "rtl" : undefined} value={edited[i] ?? String(op.value)} onChange={(v) => setEdited({ ...edited, [i]: v })} /></div>
        ))}
      </>}
    </Dialog>
  );
}

/** What has been translated live or here, to correct once and for all. */
function Memory({ onClose }: { onClose: () => void }) {
  const [query, setQuery] = useState("");
  const words = useSettled(query);
  const [list, reload] = useLoad<any[]>(() => get(`/api/memory?q=${encodeURIComponent(words)}`), [words]);
  const [edits, setEdits] = useState<Record<string, string>>({});
  const fix = async (m: any, result: string) => { if (await attempt(put("/api/memory", { from: m.from, to: m.to, id: m.id, result }), result ? "Corrected. It is used from now on." : "Forgotten.")) reload(); };
  return (
    <Dialog wide title="Earlier translations" onClose={onClose}>
      <p class="dim">Texts are translated once and then remembered. Correct one here, and it stays correct in live conversations too.</p>
      <Text value={query} onChange={setQuery} placeholder="Search" aria-label="Search" autoFocus />
      {list?.map((m) => {
        const key = `${m.from}${m.to}${m.id}`;
        const text = edits[key] ?? m.result;
        return (
          <div class="hit" key={key}>
            <div class="row small dim"><span class="grow">{languageName(m.from)} to {languageName(m.to)}, {ago(m.at)}</span>{m.fixed && <span class="tag green">Corrected</span>}</div>
            <p dir="auto">{m.text}</p>
            <div class="row" style="margin-top:6px"><div class="grow"><Text rows={rowsFor(text)} lang={m.to} dir={isRtl(m.to) ? "rtl" : undefined} value={text} onChange={(v) => setEdits({ ...edits, [key]: v })} /></div><Button disabled={text === m.result || !text.trim()} onClick={() => fix(m, text)}>Save</Button><IconButton kind="bare" label="Forget this translation" onClick={() => fix(m, "")}>×</IconButton></div>
          </div>
        );
      })}
      {list && !list.length && <p class="dim">Nothing yet.</p>}
    </Dialog>
  );
}
