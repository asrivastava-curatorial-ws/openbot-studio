import { Languages as LanguagesIcon, Plus, X } from "lucide-preact";
import { useState } from "preact/hooks";
import { bot } from "../lib/doc";
import type { Bot, Hours, Language } from "../lib/types";
import { Button, Dialog, Field, IconButton, Num, Select, Text, toast, Toggle } from "../lib/ui";
import { LanguageTabs, Lines, missing, Rows } from "./fields";
import { can, editing, isOwner, languageName, languages, nativeName } from "./state";

const bare = (s: string) => s.normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase();
export const fitsLanguage = (l: { code: string; name: string; native?: string }, q: string) => !q || [l.code, l.name, l.native ?? ""].some((x) => bare(x).includes(bare(q)));

/** Finds a language by its English name, its own name or its code. */
export function LanguagePicker({ title, without, onPick, onClose }: { title: string; without: string[]; onPick: (l: Language) => void; onClose: () => void }) {
  const [query, setQuery] = useState("");
  const list = languages.value.filter((l) => !without.includes(l.code) && fitsLanguage(l, query.trim())).sort((a, b) => a.name.localeCompare(b.name));
  return (
    <Dialog title={title} onClose={onClose}>
      <Text value={query} onChange={setQuery} autoFocus placeholder="Tamil, தமிழ் or ta" aria-label="Find a language" onEnter={() => { if (list[0]) onPick(list[0]); }} />
      <div class="langpick">
        {list.map((l) => <button type="button" key={l.code} onClick={() => onPick(l)}><b lang={l.code} dir="auto">{l.native}</b><span class="dim">{l.name === l.native ? "" : l.name}</span><span class="grow" />{l.listen && <span class="tag">listens</span>}{l.speak && <span class="tag">speaks</span>}</button>)}
        {!list.length && <p class="dim">No language file for that yet. {isOwner.value ? <>Over 1,500 more can be added under <a href="#/settings/languages">Settings, Languages</a>.</> : "The person who runs OpenBot can add more under Settings."}</p>}
      </div>
    </Dialog>
  );
}

export function BotPanel({ doc }: { doc: Bot }) {
  const set = (key: string, value: unknown) => bot.change({ path: [key], value });
  const ai = (key: string, value: unknown) => bot.change({ path: ["ai", key], value });
  const [adding, add] = useState<"" | "own" | "live">("");
  const vars = Object.entries(doc.variables ?? {}).map(([name, value]) => ({ name, value: typeof value === "string" ? value : JSON.stringify(value) }));
  const gaps = (l: string) => missing(doc.nodes, doc, l) + missing(doc.look, doc, l) + missing(doc.entities, doc, l);
  const others = doc.languages.filter((l) => l !== doc.defaultLanguage && gaps(l) > 0);
  const live = doc.translate ?? [];
  const drop = (code: string) => {
    if (code === doc.defaultLanguage) return toast(`The bot starts in ${languageName(code)}. Choose another starting language to remove it.`);
    set("languages", doc.languages.filter((x) => x !== code));
    if (editing.value === code) editing.value = doc.defaultLanguage;
  };
  return (
    <aside class="side about" aria-label="Bot">
      <header><h2 class="grow">About this bot</h2></header>
      <LanguageTabs doc={doc} />
      <div class="body stack">
        <Field label="Name"><Text value={doc.name} onChange={(v) => set("name", v)} /></Field>
        <Field label="Description"><Text rows={2} value={doc.description ?? ""} onChange={(v) => set("description", v)} placeholder="What it helps people with" /></Field>

        <Field label="Languages it is written in">
          <div class="picks">
            {doc.languages.map((l) => <span class="chip" key={l} title={languageName(l)}><span lang={l} dir="auto">{nativeName(l)}</span><button type="button" aria-label={`Remove ${languageName(l)}`} title={`Remove ${languageName(l)}`} onClick={() => drop(l)}><X size={12} /></button></span>)}
            <Button onClick={() => add("own")}><Plus size={14} />Add</Button>
          </div>
        </Field>
        {doc.languages.length > 1 && <Field label="Starts in"><Select value={doc.defaultLanguage} options={doc.languages.map((l): [string, string] => [l, languageName(l)])} onChange={(v) => set("defaultLanguage", v)} /></Field>}
        {(doc.languages.length > 1 || live.length > 0) && <Toggle label="Follow the visitor's language" hint="Switches when someone writes in another language the bot knows." value={doc.autoLanguage !== false} onChange={(v) => set("autoLanguage", v)} />}
        <Toggle label="Answer greetings and thanks" hint="“Hello”, “thank you” and “goodbye” get a short reply, unless a topic is about them." value={doc.smallTalk !== false} onChange={(v) => set("smallTalk", v)} />
        {others.length > 0 && <Field label="Not translated yet"><div class="picks">{others.map((l) => <a class="btn" key={l} href={`#/bot/${doc.id}/texts`} onClick={() => { editing.value = l; }}><LanguagesIcon size={14} />{languageName(l)} ({gaps(l)})</a>)}</div></Field>}
        <Field label="Also answers in, translated live" hint={can.value.translator ? "Messages are translated both ways while people chat. Corrections you make under Texts are used again." : <>Needs an AI model or a translation service. {isOwner.value && <a href="#/settings/translation">Set one up</a>}</>}>
          <div class="picks">
            {live.includes("*") ? <span class="chip">Any language<button type="button" aria-label="Remove" onClick={() => set("translate", [])}><X size={12} /></button></span> : <>
              {live.map((l) => <span class="chip" key={l}>{nativeName(l)}<button type="button" aria-label={`Remove ${languageName(l)}`} onClick={() => set("translate", live.filter((x) => x !== l))}><X size={12} /></button></span>)}
              <Button onClick={() => add("live")}><Plus size={14} />Add</Button>
              <Button onClick={() => set("translate", ["*"])}>Any language</Button>
            </>}
          </div>
        </Field>

        <h3>Opening hours</h3>
        <OpenHours value={doc.hours ?? {}} onChange={(v) => set("hours", v)} />

        <h3>Variables</h3>
        <Field hint="Values every conversation begins with. Answers to questions are added by themselves.">
          <Rows items={vars} blank={() => ({ name: "", value: "" })} add="Add a variable"
            onChange={(list: { name: string; value: string }[]) => set("variables", Object.fromEntries(list.map((v) => [v.name, parse(v.value)])))}>
            {(v, put) => <div class="row"><Text value={v.name} onChange={(name) => put({ name: name.trim() })} placeholder="Name" /><Text value={v.value} onChange={(value) => put({ value })} placeholder="Value" /></div>}
          </Rows>
        </Field>

        <h3>AI replies</h3>
        <Field label="Character and rules" hint="Applies to every AI step in this bot."><Text rows={4} value={doc.ai?.system ?? ""} onChange={(v) => ai("system", v)} placeholder="You are the guide of a science museum. Be warm and brief." /></Field>
        <details><summary class="dim">More</summary>
          <div class="stack" style="padding-top:12px">
            <Field label="Model" hint="Empty uses the model chosen in Settings."><Text value={doc.ai?.model ?? ""} onChange={(v) => ai("model", v.trim())} /></Field>
            <Field label="Creativity" hint="0 is strict, 1 is free."><Num value={round(doc.ai?.temperature ?? 0.3)} min={0} max={2} step={0.1} onChange={(v) => ai("temperature", v)} /></Field>
            <Field label="Longest reply to visitors (tokens)" hint="A step can have a limit of its own."><Num value={doc.ai?.maxTokens ?? 400} min={20} max={8000} onChange={(v) => ai("maxTokens", v)} /></Field>
          </div>
        </details>
      </div>
      {adding && <LanguagePicker title={adding === "own" ? "Write the bot in another language" : "Answer in another language"} without={[...doc.languages, ...(adding === "live" ? live : [])]} onClose={() => add("")} onPick={(l) => {
        if (adding === "own") { set("languages", [...doc.languages, l.code]); if (live.includes(l.code)) set("translate", live.filter((x) => x !== l.code)); editing.value = l.code; } else set("translate", [...live, l.code]);
        add("");
      }} />}
    </aside>
  );
}

const DAYS = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/** When the place is open. Flows ask with the word `open`, and staff can be asked for only then. */
function OpenHours({ value, onChange }: { value: Hours; onChange: (v: Hours) => void }) {
  const days = value.days?.length === 7 ? value.days : null;
  const put = (i: number, spans: [string, string][]) => onChange({ ...value, days: days!.map((d, j) => (i === j ? spans : d)) });
  const zones = (Intl as any).supportedValuesOf?.("timeZone") as string[] | undefined;
  if (!days) return <div class="row wrap"><span class="dim small grow">Always open. Conditions can use the word <code>open</code>.</span><Button onClick={() => onChange({ ...value, zone: Intl.DateTimeFormat().resolvedOptions().timeZone, days: DAYS.map((_, i): [string, string][] => (i === 6 ? [] : [["10:00", "17:30"]])) })}>Set hours</Button></div>;
  return (
    <div class="stack tight">
      {DAYS.map((name, i) => (
        <div class="hours" key={name}>
          <span>{name.slice(0, 3)}</span>
          <div class="stack tight">
            {days[i].map((s, j) => (
              <div class="row" key={j}>
                <input class="input" type="time" value={s[0]} aria-label={`${name} opens`} onChange={(e) => put(i, days[i].map((x, k) => (k === j ? [e.currentTarget.value, x[1]] : x)))} />
                <input class="input" type="time" value={s[1]} aria-label={`${name} closes`} onChange={(e) => put(i, days[i].map((x, k) => (k === j ? [x[0], e.currentTarget.value] : x)))} />
                <IconButton kind="bare" label="Remove these hours" onClick={() => put(i, days[i].filter((_, k) => k !== j))}><X size={13} /></IconButton>
              </div>
            ))}
            {days[i].length < 3 && <button type="button" class="linkish small" onClick={() => put(i, [...days[i], days[i].length ? ["18:00", "20:00"] : ["10:00", "17:30"]])}>{days[i].length ? "Add more hours" : "Closed. Add hours"}</button>}
          </div>
        </div>
      ))}
      <Field label="Closed on" hint="One date per line, such as 2027-01-26, or 01-26 for every year."><Lines rows={3} value={value.closed ?? []} onChange={(closed) => onChange({ ...value, closed })} /></Field>
      <Field label="Time zone">{zones ? <Select value={value.zone ?? ""} options={[["", "This computer's"], ...zones.map((z): [string, string] => [z, z.replaceAll("_", " ")])]} onChange={(zone) => onChange({ ...value, zone })} /> : <Text value={value.zone ?? ""} onChange={(zone) => onChange({ ...value, zone })} placeholder="Asia/Kolkata" />}</Field>
      <div><Button onClick={() => onChange({ closed: value.closed, zone: value.zone, days: [] })}>Always open</Button></div>
    </div>
  );
}

// The server stores this as a 32-bit number, which comes back as 0.30000001192092896.
const round = (n: number) => Math.round(n * 100) / 100;

/** Numbers and true/false keep their type; everything else is text. */
export function parse(text: string): unknown {
  if (/^-?\d+(\.\d+)?$/.test(text) || text === "true" || text === "false") return JSON.parse(text);
  return text;
}
