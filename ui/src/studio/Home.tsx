import { ChartColumn, Copy, Download, ExternalLink, FileUp, MoreHorizontal, Plus, Search, Trash2 } from "lucide-preact";
import { useEffect, useState } from "preact/hooks";
import { bot } from "../lib/doc";
import { del, get, post } from "../lib/net";
import { ago, attempt, Button, by, confirm, count, Dialog, Field, IconButton, menuUnder, pickFile, Text, useLoad } from "../lib/ui";
import { LanguagePicker } from "./BotPanel";
import { go, isOwner, languageName, languages, nativeName, save } from "./state";

interface Example { id: string; name: string; about: string; kind: string; needs: string[]; avatar?: string }
const BLANK: Example = { id: "", name: "Blank", about: "A start and nothing else.", kind: "chat", needs: [], avatar: "📄" };
const GROUPS: [string, string][] = [["chat", "Chatbots"], ["agent", "Agents"], ["automation", "Automations"]];
const NEEDS: Record<string, string> = { model: "Needs a model", "model?": "Better with a model", internet: "Needs the internet", mail: "Needs a mail server" };

/** Everything a new bot can begin as. */
function Gallery({ chosen, onPick }: { chosen?: string; onPick: (id: string) => void }) {
  const [all] = useLoad<Example[]>(() => get("/api/templates"));
  const [group, setGroup] = useState("");
  const list = [BLANK, ...(all ?? [])];
  // What was picked before this opened is there to see.
  useEffect(() => { const kind = chosen && all?.find((e) => e.id === chosen)?.kind; if (kind) setGroup(kind); }, [all]);
  return (
    <>
      <div class="tabs" role="tablist" aria-label="Kind">{[["", "All"] as [string, string], ...GROUPS].map(([id, name]) => <button type="button" role="tab" key={id} aria-selected={group === id} class={group === id ? "on" : ""} onClick={() => setGroup(id)}>{name}</button>)}</div>
      {GROUPS.filter(([id]) => !group || group === id).map(([id, name]) => (
        <div class="stack tight" key={id} role="radiogroup" aria-label={name}>
          {!group && <h3>{name}</h3>}
          <div class="starts examples">
            {list.filter((e) => e.kind === id).map((e) => (
              <button type="button" role="radio" aria-checked={chosen === e.id} key={e.id} class={chosen === e.id ? "on" : ""} onClick={() => onPick(e.id)}>
                <b><span aria-hidden="true">{e.avatar === "face" ? "🙂" : e.avatar || "🤖"}</span> {e.name}</b><span class="dim">{e.about}</span>
                {e.needs.some((n) => NEEDS[n]) && <span class="row wrap">{e.needs.filter((n) => NEEDS[n]).map((n) => <span class="tag" key={n}>{NEEDS[n]}</span>)}</span>}
              </button>
            ))}
          </div>
        </div>
      ))}
    </>
  );
}

export function Home() {
  const [bots, reload] = useLoad<any[]>(() => get("/api/bots"));
  const [making, make] = useState<string | null>(null);
  const [bringing, bring] = useState(false);
  const [query, setQuery] = useState("");
  useEffect(() => {
    const f = (m: any) => { if (m.t === "bots") reload(); };
    bot.heard.add(f);
    return () => { bot.heard.delete(f); };
  }, []);

  const more = (e: MouseEvent, b: any) => {
    e.stopPropagation();
    menuUnder(e.currentTarget as Element, [
      b.live > 0 ? { label: "Open the live page", icon: <ExternalLink size={15} />, run: () => open(`/b/${b.id}`, "_blank") } : { label: "Open the test page", icon: <ExternalLink size={15} />, run: () => open(`/test/${b.id}`, "_blank") },
      { label: "Duplicate", icon: <Copy size={15} />, run: () => attempt(post("/api/bots", { copy: b.id }), "Copied.") },
      { label: "Results", icon: <ChartColumn size={15} />, run: () => go(`/bot/${b.id}/results`) },
      { label: "Save as a file", icon: <Download size={15} />, run: () => save(`/api/bots/${b.id}/export`) },
      null,
      { label: "Delete", bad: true, icon: <Trash2 size={15} />, run: async () => {
        if (await confirm(`Delete ${b.name}?`, "The flow, its documents, versions and conversations are deleted for everyone. Save it as a file first if you may need it again.", "Delete")) await attempt(del(`/api/bots/${b.id}`), "Deleted.");
      } },
    ]);
  };

  if (!bots) return null;
  const q = query.trim().toLowerCase();
  const shown = bots.filter((b) => !q || `${b.name} ${b.description} ${(b.languages ?? []).map(languageName).join(" ")}`.toLowerCase().includes(q));
  return (
    <main class="page">
      <div class="row wrap"><h1 class="grow">Bots</h1><Button onClick={() => bring(true)}><FileUp size={15} />Import</Button><Button kind="go" onClick={() => make("")}><Plus size={15} />New bot</Button></div>
      {isOwner.value && languages.value.length > 0 && !languages.value.some((l) => l.listen) && (
        <div class="note row wrap"><span class="grow">Bots can't hear yet. Download speech recognition and voices once, and they work offline from then on.</span><a class="btn" href="#/settings/voice">Set up voice</a></div>
      )}
      {bots.length > 8 && <div class="searchbox"><Search size={16} /><Text value={query} onChange={setQuery} placeholder="Search" aria-label="Search bots" /></div>}
      {bots.length ? (
        <div class="panel list">
          {shown.map((b) => (
            <div key={b.id} class="botrow" onClick={() => go(`/bot/${b.id}/flow`)}>
              <span class="badge" style={`--c:${b.accent ?? "var(--blue)"}`}>{/^(asset|vrm):|^face$/.test(b.avatar ?? "") ? (b.avatar === "face" ? "🙂" : "🖼️") : b.avatar || "🤖"}</span>
              <div class="grow">
                <a href={`#/bot/${b.id}/flow`} class="name">{b.name}</a>
                <div class="dim small clip">{b.description || `${b.steps} steps`}</div>
              </div>
              <span class="dim small hide-s">{(b.languages ?? []).slice(0, 4).map(languageName).join(", ")}{b.languages?.length > 4 && ` and ${b.languages.length - 4} more`}</span>
              {b.live > 0 ? <span class={`tag ${b.changed ? "amber" : "green"}`}>{b.changed ? `Version ${b.live} live, changes waiting` : `Version ${b.live} live`}</span> : <span class="tag">Draft</span>}
              <span class="dim small edited hide-s">{ago(b.updated)}{by(b.editor)}</span>
              <IconButton kind="bare" label={`More for ${b.name}`} onClick={(e) => more(e as unknown as MouseEvent, b)}><MoreHorizontal size={16} /></IconButton>
            </div>
          ))}
        </div>
      ) : (
        <>
          <p class="dim">Pick something to start from. Every example works as it is, with its own sample data, and everything in it can be changed.</p>
          <Gallery onPick={make} />
        </>
      )}
      {making !== null && <NewBot start={making} onClose={() => make(null)} />}
      {bringing && <Import onClose={() => bring(false)} />}
    </main>
  );
}

function NewBot({ start, onClose }: { start: string; onClose: () => void }) {
  const [name, setName] = useState("");
  const [template, setTemplate] = useState(start);
  const [language, setLanguage] = useState("en");
  const [picking, pick] = useState(false);
  const [busy, setBusy] = useState(false);
  const make = async () => {
    setBusy(true);
    const done = await attempt(post("/api/bots", { name, template, language }));
    setBusy(false);
    if (done) go(`/bot/${done.id}/${done.open || "flow"}`);
  };
  return (
    <Dialog wide title="New bot" onClose={onClose} footer={<><Button onClick={onClose}>Cancel</Button><Button kind="go" busy={busy} onClick={make}>Create bot</Button></>}>
      <Field label="Name"><Text value={name} onChange={setName} autoFocus onEnter={make} placeholder={template ? "Empty takes the example's name" : "Gallery guide"} /></Field>
      <Gallery chosen={template} onPick={setTemplate} />
      {!template && <Field label="First language" hint="You can add more at any time."><div class="row"><span class="grow">{nativeName(language)}{nativeName(language) !== languageName(language) && <span class="dim"> {languageName(language)}</span>}</span><Button onClick={() => pick(true)}>Change</Button></div></Field>}
      {picking && <LanguagePicker title="First language" without={[]} onClose={() => pick(false)} onPick={(l) => { setLanguage(l.code); pick(false); }} />}
    </Dialog>
  );
}

const FROM: [string, string][] = [
  ["OpenBot Studio", ".openbot, saved from the bot list here or on another computer"], ["Dialogflow ES", ".zip, from Settings, Export and Import, Export as ZIP"], ["Botpress 12", ".tgz, from the bot list, Export"],
  ["Rasa", ".zip with domain.yml and the data folder, or a single nlu.yml"], ["Typebot", ".json, from Export flow"],
  ["Dify", ".yml, from the app's menu, Export DSL"], ["n8n", ".json, from the workflow's menu, Download"], ["Questions and answers", ".csv or .xlsx: a question, its answer, and other wordings in further columns"],
];

/** Opens a bot from a file, also from other bot makers. */
function Import({ onClose }: { onClose: () => void }) {
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState<{ id: string; notes: string[]; open: string }>();
  const run = async () => {
    const [file] = await pickFile(".openbot,.json,.zip,.tgz,.tar.gz,.gz,.yml,.yaml,.csv,.tsv,.xlsx");
    if (!file) return;
    setBusy(true);
    const r = await attempt(post(`/api/bots/import?name=${encodeURIComponent(file.name)}`, file));
    setBusy(false);
    if (r?.notes?.length) setDone(r);
    else if (r) go(`/bot/${r.id}/${r.open}`);
  };
  if (done) return (
    <Dialog title="Imported" onClose={onClose} footer={<Button kind="go" onClick={() => go(`/bot/${done.id}/${done.open}`)}>Open the bot</Button>}>
      <p>{count(done.notes.length, "thing")} couldn't be carried over as {done.notes.length === 1 ? "it was" : "they were"}. Look at {done.notes.length === 1 ? "it" : "them"} before you publish. The list is on the canvas as well:</p>
      <ul class="plain">{done.notes.map((n) => <li key={n}>{n}</li>)}</ul>
    </Dialog>
  );
  return (
    <Dialog title="Import a bot or a workflow" onClose={onClose} footer={<><Button onClick={onClose}>Cancel</Button><Button kind="go" busy={busy} onClick={run}><FileUp size={15} />Choose a file</Button></>}>
      <p class="dim">The kind of file is found out by itself. A new bot is made from it; nothing you have is changed.</p>
      <table class="values"><tbody>{FROM.map(([name, about]) => <tr key={name}><th>{name}</th><td class="dim">{about}</td></tr>)}</tbody></table>
    </Dialog>
  );
}
