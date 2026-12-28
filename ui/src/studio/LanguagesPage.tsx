import { ArrowUpRight, Download, FileUp, Pencil, Plus, RotateCcw, Search, Sparkles, Trash2 } from "lucide-preact";
import { useMemo, useState } from "preact/hooks";
import { del, get, post } from "../lib/net";
import type { Language } from "../lib/types";
import { attempt, Button, confirm, count, Dialog, Field, IconButton, pickFile, Select, Text, toast, Toggle, useLoad } from "../lib/ui";
import { fitsLanguage } from "./BotPanel";
import { Lines } from "./fields";
import type { PageProps } from "./Settings";
import { can, loadLanguages, saveJson } from "./state";

interface Known { code: string; name: string; native?: string; script: string }
const blank = (l: Partial<Known> = {}) => ({ code: l.code ?? "", name: l.name ?? "", native: l.native ?? l.name ?? "", script: l.script ?? "", rtl: ["Arab", "Hebr", "Syrc", "Thaa", "Nkoo", "Adlm"].includes(l.script ?? ""), strings: {}, yes: [], no: [], exit: [], greet: [], thank: [], filler: [] });

export function LanguagesPage({ data, reload }: PageProps) {
  const [query, setQuery] = useState("");
  const [show, setShow] = useState("");
  const [editing, edit] = useState<any>();
  const [adding, add] = useState(false);
  const [bots] = useLoad<any[]>(() => get("/api/bots"));
  const list = data.languages as Language[];
  const used = new Set((bots ?? []).flatMap((b) => b.languages ?? []));
  const seen = list.filter((l) => fitsLanguage(l, query.trim()) && (!show || (show === "used" ? used.has(l.code) : show === "speak" ? l.speak : show === "listen" ? l.listen : show === "draft" ? l.draft : l.changed || !l.builtin)))
    .sort((a, b) => Number(used.has(b.code)) - Number(used.has(a.code)) || a.name.localeCompare(b.name));
  const done = () => { reload(); loadLanguages(); };
  const open = async (code: string) => { const r = await attempt(get(`/api/languages/${code}`)); if (r) edit(r.pack); };
  const bring = async () => {
    const [file] = await pickFile(".json,application/json");
    if (!file) return;
    const pack = await file.text().then(JSON.parse).catch(() => null);
    if (!pack?.code) return toast("That isn't a language file.", true);
    if (await attempt(post("/api/languages", pack), `${pack.name} added.`)) done();
  };
  return (
    <>
      <div class="row wrap"><h1 class="grow">Languages</h1><Button onClick={bring}><FileUp size={15} />Import a file</Button><Button kind="go" onClick={() => add(true)}><Plus size={15} />Add a language</Button></div>
      <p class="dim">A language here is the bot's own small phrases, how dates and numbers are said, and the words it listens for. {list.length} are ready; another 1,500 that the speech recogniser was trained on can be added. What a bot says itself you write under Texts, or let a model translate.</p>
      <div class="row wrap">
        <div class="searchbox grow"><Search size={16} /><Text value={query} onChange={setQuery} placeholder="Tamil, தமிழ் or ta" aria-label="Find a language" /></div>
        <div style="width:220px"><Select aria-label="Show" value={show} options={[["", "All"], ["used", "Used by your bots"], ["listen", "It can listen to"], ["speak", "It can speak"], ["draft", "Not checked by a person yet"], ["own", "Changed or added by you"]]} onChange={setShow} /></div>
      </div>
      <div class="panel list">
        {seen.map((l) => (
          <div class="row" key={l.code}>
            <button type="button" class="linkish" lang={l.code} dir="auto" onClick={() => open(l.code)}>{l.native}</button><span class="grow dim clip">{l.name === l.native ? "" : l.name}{l.missing > 0 && `, ${count(l.missing, "phrase")} missing`}</span>
            {used.has(l.code) && <span class="tag green">In use</span>}
            {l.changed ? <span class="tag amber">Edited</span> : !l.builtin ? <span class="tag">Yours</span> : l.draft && <span class="tag" title="Written with care, but not by a native speaker. Read it through before visitors do.">Unchecked</span>}
            <span class="dim small hide-s" style="width:150px;text-align:right">{[l.listen && "listens", l.speak && "speaks"].filter(Boolean).join(", ") || "text only"}</span>
            <IconButton kind="bare" label={`Edit ${l.name}`} onClick={() => open(l.code)}><Pencil size={15} /></IconButton>
            {l.changed || !l.builtin ? <IconButton kind="bare" label={l.builtin ? `Undo your changes to ${l.name}` : `Remove ${l.name}`} onClick={async () => {
              if (await confirm(l.builtin ? `Go back to the built-in ${l.name}?` : `Remove ${l.name}?`, l.builtin ? "Your changes to it are thrown away." : "Bots that use it fall back to English for their own phrases.", l.builtin ? "Go back" : "Remove")) { await attempt(del(`/api/languages/${l.code}`)); done(); }
            }}>{l.builtin ? <RotateCcw size={15} /> : <Trash2 size={15} />}</IconButton> : <span style="width:32px" />}
          </div>
        ))}
        {!seen.length && <p class="dim" style="padding:12px">No language fits. {query && <button type="button" class="linkish" onClick={() => add(true)}>Look among 1,500 more</button>}</p>}
      </div>
      {adding && <AddLanguage have={list} start={query} onClose={() => add(false)} onPick={(l) => { add(false); edit(blank(l)); }} />}
      {editing && <LanguageDialog key={editing.code} pack={editing} isNew={!list.some((l) => l.code === editing.code)} onClose={(saved) => { edit(undefined); if (saved) done(); }} />}
    </>
  );
}

function AddLanguage({ have, start, onPick, onClose }: { have: Language[]; start: string; onPick: (l?: Known) => void; onClose: () => void }) {
  const [query, setQuery] = useState(start);
  const [known] = useLoad<Known[]>(() => get("/api/languages/known"));
  const q = query.trim();
  const list = useMemo(() => (known ?? []).filter((l) => !have.some((h) => h.code === l.code) && fitsLanguage(l, q)).slice(0, 120), [known, q]);
  const ready = q ? have.filter((l) => fitsLanguage(l, q)) : [];
  return (
    <Dialog title="Add a language" onClose={onClose} footer={<><Button onClick={() => onPick()}>It isn't in the list</Button><span class="grow" /><Button onClick={onClose}>Cancel</Button></>}>
      <p class="dim">The speech recogniser was trained on all of these. How well it understands each one differs a lot, so try it with real people first.</p>
      <Text value={query} onChange={setQuery} autoFocus placeholder="Garhwali, Khasi, Gondi…" aria-label="Find a language" />
      {ready.length > 0 && <p class="note small">Already there: {ready.slice(0, 6).map((l) => l.name).join(", ")}.</p>}
      <div class="langpick">
        {list.map((l) => <button type="button" key={l.code} onClick={() => onPick(l)}><b dir="auto">{l.native ?? l.name}</b><span class="dim">{l.native ? l.name : ""}</span><span class="grow" /><span class="dim small">{l.code}</span></button>)}
        {known && !list.length && <p class="dim">Nothing like that.</p>}
      </div>
    </Dialog>
  );
}

const LISTS: [string, string, string][] = [["yes", "Yes", "Words that mean yes"], ["no", "No", "Words that mean no"], ["exit", "Goodbye", "Words that end a chat"], ["greet", "Hello", "Greetings"], ["thank", "Thanks", "Words of thanks"], ["filler", "Ignore", "Small words that don't matter when matching questions"]];

function LanguageDialog({ pack, isNew, onClose }: { pack: any; isNew: boolean; onClose: (saved?: boolean) => void }) {
  const [p, set] = useState(pack);
  const [busy, setBusy] = useState(false);
  const [english] = useLoad<any>(() => get("/api/languages/en").then((r) => r.pack));
  if (!english) return null;
  const put = (part: any) => set({ ...p, ...part });
  const dates = p.dates ?? { months: [], short: [], days: [], near: [], units: [], order: "dmy", long: "{d} {month} {y}", am: [], pm: [], clock: [] };
  const date = (part: any) => put({ dates: { ...dates, ...part } });
  const empty = Object.keys(english.strings).filter((k) => !p.strings[k]?.trim()).length;
  const fill = async () => {
    if (!p.code.trim() || !p.name.trim()) return toast("Give it a code and a name first.");
    setBusy(true);
    const r = await attempt(post(`/api/languages/${p.code}/fill`, p));
    setBusy(false);
    if (r) { set(r.pack); toast("Filled in by machine. Have someone who speaks it read it through."); }
  };
  const lines = (v: string[]) => v.map((x) => x.trim());
  return (
    <Dialog wide title={isNew ? (p.name ? `Add ${p.name}` : "Add a language") : p.name} onClose={() => onClose()}
      footer={<>{!isNew && <Button onClick={() => saveJson(`${p.code}.json`, p)}><Download size={15} />Save as a file</Button>}<span class="grow" /><Button onClick={() => onClose()}>Cancel</Button><Button kind="go" onClick={async () => { if (await attempt(post("/api/languages", p), "Saved.")) onClose(true); }}>Save</Button></>}>
      <div class="three">
        <Field label="Code" hint="As in ISO 639, such as ta or kok."><Text value={p.code} disabled={!isNew} onChange={(code) => put({ code: code.trim() })} /></Field>
        <Field label="English name"><Text value={p.name} onChange={(name) => put({ name })} placeholder="Tamil" /></Field>
        <Field label="Its own name"><Text value={p.native} onChange={(native) => put({ native })} placeholder="தமிழ்" /></Field>
      </div>
      <Toggle label="Written from right to left" value={!!p.rtl} onChange={(rtl) => put({ rtl })} />
      {p.draft && <div class="note row wrap"><span class="grow">No native speaker has checked these phrases yet.</span><Button onClick={() => put({ draft: false })}>I have checked them</Button></div>}
      <div class="row wrap"><h3 class="grow">Phrases</h3>{empty > 0 && can.value.translator && <Button busy={busy} onClick={fill}><Sparkles size={14} />Fill in {empty} by machine</Button>}</div>
      <p class="dim small">Empty ones are said in English.{empty > 0 && !can.value.translator && <> <a href="#/settings/translation">Set up translation</a> to have them filled in.</>}</p>
      {Object.entries(english.strings as Record<string, string>).map(([key, text]) => (
        <div class="pair" key={key}><p>{text}</p><Text rows={1} lang={p.code} dir="auto" value={p.strings[key] ?? ""} onChange={(v) => put({ strings: { ...p.strings, [key]: v } })} /></div>
      ))}
      <h3>Words it listens for</h3>
      <div class="two">{LISTS.map(([key, label, hint]) => <Field key={key} label={label} hint={`${hint}, one per line.`}><Lines rows={5} value={p[key] ?? []} onChange={(v) => put({ [key]: v })} placeholder={(english[key] ?? []).slice(0, 4).join("\n")} /></Field>)}</div>
      <details><summary class="dim">Dates and times</summary>
        <div class="stack" style="padding-top:12px">
          <p class="dim small">With these the bot understands “next Friday at 3”, and says dates the right way. Put <code>|</code> between two words for the same thing.</p>
          <div class="two">
            <Field label="Months" hint="January to December, one per line."><Text rows={12} value={dates.months.join("\n")} onChange={(v) => date({ months: lines(v.split("\n")) })} placeholder={english.dates.months.join("\n")} /></Field>
            <div class="stack">
              <Field label="Days" hint="Monday to Sunday."><Text rows={7} value={dates.days.join("\n")} onChange={(v) => date({ days: lines(v.split("\n")) })} placeholder={english.dates.days.join("\n")} /></Field>
              <Field label="Yesterday, today, tomorrow, the day after"><Text rows={4} value={dates.near.join("\n")} onChange={(v) => date({ near: lines(v.split("\n")) })} placeholder={english.dates.near.join("\n")} /></Field>
            </div>
            <Field label="Day, week, month, year"><Text rows={4} value={dates.units.join("\n")} onChange={(v) => date({ units: lines(v.split("\n")) })} placeholder={english.dates.units.join("\n")} /></Field>
            <div class="stack">
              <Field label="Before noon"><Lines rows={2} value={dates.am} onChange={(am) => date({ am })} placeholder={english.dates.am.join("\n")} /></Field>
              <Field label="After noon"><Lines rows={3} value={dates.pm} onChange={(pm) => date({ pm })} placeholder={english.dates.pm.join("\n")} /></Field>
            </div>
            <Field label="25/12/2026 is written"><Select value={dates.order || "dmy"} options={[["dmy", "Day first"], ["mdy", "Month first"], ["ymd", "Year first"]]} onChange={(order) => date({ order })} /></Field>
            <Field label="A date is read out as" hint="{d}, {month} and {y} are filled in."><Text value={dates.long} onChange={(long) => date({ long })} /></Field>
          </div>
        </div>
      </details>
      <details><summary class="dim">Numbers</summary>
        <div style="padding-top:12px"><Field label="0 to 99" hint="One per line. Voices that can't read digits need them, and the bot understands them when people say them. With only 0 to 9, numbers are read digit by digit."><Text rows={10} value={(p.numbers?.words ?? []).join("\n")} onChange={(v) => { const words = lines(v.trimEnd().split("\n")).filter((_, i, all) => i < 100 && all.some(Boolean)); put({ numbers: words.length ? { ...p.numbers, words } : undefined }); }} placeholder={"zero\none\ntwo"} /></Field></div>
      </details>
      <p class="small dim">Better phrases for a built-in language? Save it as a file and send it to the project, so that everyone gets them. <a href="https://github.com/asrivastava-curatorial-ws/openbot-studio" target="_blank" rel="noopener noreferrer">GitHub <ArrowUpRight size={12} /></a></p>
    </Dialog>
  );
}
