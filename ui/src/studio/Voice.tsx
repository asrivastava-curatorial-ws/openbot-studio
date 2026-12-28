import { Download, FolderInput, Mic, Play, Plus, Search, Square, Trash2, X } from "lucide-preact";
import { useEffect, useMemo, useState } from "preact/hooks";
import { audioContext, Ear } from "../chat/audio";
import { blob, del, get, post } from "../lib/net";
import type { Job, Language } from "../lib/types";
import { attempt, Button, confirm, CopyText, Dialog, Field, IconButton, mb, pickFile, Select, Text, toast, Toggle, useLoad } from "../lib/ui";
import { LanguagePicker } from "./BotPanel";
import { Connections } from "./Connections";
import { Group, type PageProps } from "./Settings";
import { desktop, jobs, loadLanguages } from "./state";

const KIND: Record<string, string> = { stt: "Listens", tts: "Speaks", denoise: "Cleans up sound", meaning: "Understands" };

export function VoicePage(p: PageProps) {
  const { data, save, reload } = p;
  const [bringing, bring] = useState<{ model?: any } | null>(null);
  const [query, setQuery] = useState("");
  const [more, setMore] = useState(false);
  const [extra, setExtra] = useState<string[]>([]);
  const [picking, pick] = useState(false);
  const [bots] = useLoad<any[]>(() => get("/api/bots"));
  const { catalog, own, installed } = data.models;
  const list = data.languages as Language[];
  useEffect(() => { loadLanguages(); }, [data]);
  const used = new Set<string>((bots ?? []).flatMap((b) => [...(b.languages ?? [])]));
  const all = [...catalog, ...own.map((m) => ({ ...m, installed: true }))];
  const name = (code: string) => list.find((l) => l.code === code)?.name ?? code;
  const q = query.trim().toLowerCase();
  const voices = all.filter((m) => m.kind === "tts").filter((m) => !q || `${m.name} ${m.about} ${[...m.languages, ...(m.standsIn ?? [])].map((c: string) => { const l = list.find((x) => x.code === c); return `${c} ${l?.name ?? ""} ${l?.native ?? ""}`; }).join(" ")}`.toLowerCase().includes(q))
    .sort((a, b) => Number(b.installed) - Number(a.installed) || Number(b.languages.some((l: string) => used.has(l))) - Number(a.languages.some((l: string) => used.has(l))) || name(a.languages[0]).localeCompare(name(b.languages[0])));
  const first = voices.filter((m) => m.installed || m.languages.some((l: string) => used.has(l)) || m.languages.length > 5);
  const shown = q || more ? voices : first.length ? first : voices.slice(0, 6);
  const chosen = Object.keys(data.settings.voices);
  const rows = list.filter((l) => used.has(l.code) || chosen.includes(l.code) || extra.includes(l.code));
  const row = (m: any) => <ModelRow key={m.id} m={m} name={name} job={jobs.value[`model-${m.id}`]} onImport={() => bring({ model: m })} onDone={reload} />;
  return (
    <>
      <div class="row wrap"><h1 class="grow">Voice and models</h1><Button onClick={() => bring({})}><FolderInput size={15} />Import a file</Button></div>
      <p class="dim">Everything here runs on this computer's processor and nothing leaves it. Download what you need once; it works offline afterwards.</p>

      <Group title="Listening and understanding">
        <div class="panel list">{all.filter((m) => m.kind !== "tts").map(row)}</div>
        <Toggle label="Match questions by meaning" hint="With the Meaning model, “When do you close?” also finds “opening hours”, in other languages too." value={data.settings.meaning} disabled={!installed.some((m) => m.kind === "meaning")} onChange={(meaning) => save({ meaning })} />
        <Toggle label="Reduce background noise before listening" hint="For busy halls. Needs the noise reduction model." value={data.settings.denoise} disabled={!installed.some((m) => m.kind === "denoise")} onChange={(denoise) => save({ denoise })} />
      </Group>

      <Group title="Voices">
        <p class="dim">Voices for {new Set(all.filter((m) => m.kind === "tts").flatMap((m) => m.languages)).size} languages. Look at each licence: some don't allow commercial use, and for some the author states none.</p>
        <div class="searchbox"><Search size={16} /><Text value={query} onChange={setQuery} placeholder="A language, such as Tamil or fr" aria-label="Find a voice" /></div>
        <div class="panel list">{shown.map(row)}{!shown.length && <p class="dim" style="padding:12px">No voice in the list. {data.programs.espeak ? "eSpeak NG may still speak it, in a simple voice." : <>eSpeak NG speaks about 100 languages in a simple voice: <code>sudo apt install espeak-ng</code></>}</p>}</div>
        {!q && voices.length > shown.length && <div><Button onClick={() => setMore(true)}>Show all {voices.length} voices</Button></div>}
        <p class="dim small">Any Piper, VITS, MMS or Kokoro voice <a href="https://github.com/k2-fsa/sherpa-onnx/releases/tag/tts-models" target="_blank" rel="noopener noreferrer">packaged for sherpa-onnx</a> can be imported as well, for any language.</p>
      </Group>

      <Group title="Who listens and speaks" aside={<Button onClick={() => pick(true)}><Plus size={14} />Another language</Button>}>
        {rows.length ? <div class="stack">{rows.map((l) => <LanguageRow key={l.code} l={l} {...p} />)}</div> : <p class="dim">Languages of your bots appear here, to choose a voice and try it.</p>}
      </Group>

      <Group title="Other speech engines">
        <p class="dim">Use whisper.cpp, a Kokoro or Piper server, or any program that turns sound into text or text into sound.</p>
        <h3>Listening</h3>
        <Connections kind="stt" {...p} />
        <h3>Speaking</h3>
        <Connections kind="tts" {...p} />
        {!data.programs.espeak && <p class="dim small">Installing eSpeak NG gives a basic voice for about 100 languages: <code>sudo apt install espeak-ng</code></p>}
      </Group>
      {bringing && <ImportDialog model={bringing.model} languages={list} onClose={() => { bring(null); reload(); }} />}
      {picking && <LanguagePicker title="Choose a voice for" without={rows.map((l) => l.code)} onClose={() => pick(false)} onPick={(l) => { setExtra([...extra, l.code]); pick(false); }} />}
    </>
  );
}

function ModelRow({ m, name, job, onImport, onDone }: { m: any; name: (code: string) => string; job?: Job; onImport: () => void; onDone: () => void }) {
  const running = job?.state === "running";
  const langs: string[] = (m.languages ?? []).filter((l: string) => l !== "*");
  return (
    <div class="model">
      <div class="grow">
        <div class="row wrap"><b>{m.name}</b><span class="tag">{m.kind === "tts" && langs.length ? (langs.length > 3 ? `${langs.length} languages` : langs.map(name).join(", ")) : KIND[m.kind] ?? m.kind}</span>{m.license && <span class={`tag ${/NC|not stated|non-commercial/i.test(m.license) ? "amber" : ""}`} title="Licence">{m.license}</span>}</div>
        {m.about && <p class="dim small">{m.about}{m.standsIn?.length > 0 && ` Also reads ${m.standsIn.map(name).join(", ")}, with an accent.`}</p>}
        {running && <div class="row" style="margin-top:8px"><div class="bar grow"><i style={`width:${job.total ? (job.done / job.total) * 100 : 4}%`} /></div><span class="small dim">{mb(job.done)} of {job.total ? mb(job.total) : "?"}</span></div>}
        {job?.state === "failed" && !m.installed && <p class="small err">{job.error}</p>}
      </div>
      <span class="dim small">{mb(m.size)}</span>
      {running ? <IconButton label="Cancel the download" onClick={() => attempt(del(`/api/jobs/${job.id}`))}><X size={15} /></IconButton>
        : m.installed ? <><span class="tag green">Installed</span><IconButton kind="bare" label={`Remove ${m.name}`} onClick={async () => { if (await confirm(`Remove ${m.name}?`, "Its files are deleted from the models folder. You can download it again.", "Remove")) { await attempt(del(`/api/models/${m.id}`)); onDone(); } }}><Trash2 size={15} /></IconButton></>
        : <><Button kind="go" onClick={() => attempt(post(`/api/models/${m.id}`, {}))}><Download size={15} />Download</Button><Button onClick={onImport}>Other ways</Button></>}
    </div>
  );
}

function ImportDialog({ model, languages, onClose }: { model?: any; languages: Language[]; onClose: () => void }) {
  const [file, setFile] = useState("");
  const [url, setUrl] = useState("");
  const [lang, setLang] = useState("");
  const [busy, setBusy] = useState(false);
  const choose = async () => {
    const files = await pickFile(".bz2,.zip,.onnx", true);
    setBusy(true);
    let all = files.length > 0;
    for (const f of files) {
      const done = await attempt(post(`/api/models/upload?name=${encodeURIComponent(f.name)}&language=${lang}`, f));
      if (done) toast(`${done.name} installed.`);
      else all = false;
    }
    setBusy(false);
    if (all) onClose();
  };
  const take = async () => {
    setBusy(true);
    const done = url.trim() && model ? await attempt(post(`/api/models/${model.id}`, { url }), "Downloading.") : await attempt(post("/api/models/import", { path: file.trim(), language: lang }));
    setBusy(false);
    if (done) { if (done.name) toast(`${done.name} installed.`); onClose(); }
  };
  return (
    <Dialog title={model ? `Get ${model.name}` : "Import a model"} onClose={onClose} footer={<><Button onClick={onClose}>Cancel</Button><Button kind="go" busy={busy} disabled={!file.trim() && !url.trim()} onClick={take}>{url.trim() ? "Download" : "Import"}</Button></>}>
      {model && <Field label="Download it yourself"><pre class="code">{`wget -c "${model.url}"`}</pre><div><CopyText text={`wget -c "${model.url}"`} /></div></Field>}
      {!model && <Field label="A voice for" hint="Only needed when the file doesn't say, as with most MMS voices."><Select value={lang} options={[["", "Find out by itself"], ...[...languages].sort((a, b) => a.name.localeCompare(b.name)).map((l): [string, string] => [l.code, l.name])]} onChange={setLang} /></Field>}
      <div class="row wrap"><Button kind="go" busy={busy} onClick={choose}><FolderInput size={15} />Choose files</Button><span class="dim small">.tar.bz2 or .zip packages, or .onnx files</span></div>
      <Field label={`Or a path on ${desktop.value ? "this computer" : "the computer running OpenBot"}`}><Text value={file} onChange={setFile} placeholder={`/home/me/Downloads/${model ? model.url.split("/").pop() : "vits-piper-en_US-kristin-medium.tar.bz2"}`} onEnter={take} /></Field>
      {model && <Field label="Or another download address" hint="A copy on your own server, for example."><Text value={url} onChange={setUrl} /></Field>}
    </Dialog>
  );
}

function LanguageRow({ l, data, save }: PageProps & { l: Language }) {
  const code = l.code;
  const voice = { stt: "", tts: "", voice: "", speed: 1, ...data.settings.voices[code] };
  const put = (part: any) => save({ voices: { ...data.settings.voices, [code]: { ...voice, ...part } } });
  const fits = (kind: string, m: any) => m.kind === kind && (m.languages.includes(code) || m.languages.includes("*") || m.standsIn?.includes(code));
  const now = { stt: l.listen, tts: l.speak };
  const choices = (kind: "stt" | "tts"): [string, string][] => [
    ["", now[kind] && !voice[kind] ? `Best available: ${now[kind]}` : "Best available"],
    ...data.models.installed.filter((m) => fits(kind, m)).map((m): [string, string] => [`model:${m.id}`, m.name]),
    ...data.settings.connections.filter((c: any) => c.enabled && data.apis.find((a) => a.def.id === c.api)?.def.kind === kind).map((c: any): [string, string] => [c.id, c.name]),
  ];
  const model = voice.tts ? data.models.installed.find((m) => `model:${m.id}` === voice.tts) : data.models.installed.find((m) => fits("tts", m) && m.name === l.speak);
  const speakers = Object.entries(model?.speakers ?? {}).sort((a, b) => Number(a[0]) - Number(b[0])) as [string, string][];
  return (
    <div class="langrow">
      <b lang={code} dir="auto">{l.native}{l.native !== l.name && <span class="dim small"> {l.name}</span>}</b>
      <Field label="Listens with">{choices("stt").length > 1 || l.listen ? <Select value={voice.stt} options={choices("stt")} onChange={(stt) => put({ stt })} /> : <span class="dim small">Nothing installed</span>}</Field>
      <Field label="Speaks with">{choices("tts").length > 1 || l.speak ? <Select value={voice.tts} options={choices("tts")} onChange={(tts) => put({ tts, voice: "" })} /> : <span class="dim small">Nothing installed</span>}</Field>
      <Field label="Voice">{speakers.length > 1 ? <Select value={voice.voice || model.first?.[code] || "0"} options={speakers} onChange={(v) => put({ voice: v })} /> : model || !l.speak ? <span class="dim small">One voice</span> : <Text value={voice.voice} onChange={(v) => put({ voice: v.trim() })} placeholder="default" />}</Field>
      <Field label={`Speed ${Number(voice.speed).toFixed(1)}×`}><input type="range" min="0.6" max="1.6" step="0.1" value={voice.speed} onChange={(e) => put({ speed: Number(e.currentTarget.value) })} /></Field>
      <Try l={l} />
    </div>
  );
}

/** Speaks a line and listens to one, to judge a voice or a microphone. */
function Try({ l }: { l: Language }) {
  const code = l.code;
  const [text, setText] = useState("");
  const [heard, setHeard] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => { get(`/api/languages/${code}`).then((r) => setText((t) => t || r.pack.strings.retry || r.english.strings.retry), () => {}); }, [code]);
  const ear = useMemo(() => new Ear(async (wav) => {
    setHeard("…");
    const r = await attempt(post(`/api/voice/listen?lang=${code}`, wav));
    setHeard(r ? (r.text ? `“${r.text}” (${(r.ms / 1000).toFixed(1)} s)` : "Nothing was understood.") : "");
  }, () => setHeard("Nobody spoke."), "/"), [code]);
  useEffect(() => () => ear.stop(), [ear]);
  const speak = async () => {
    setBusy(true);
    const ctx = audioContext();
    const sound = await attempt(blob("POST", "/api/voice/speak", { lang: code, text }));
    setBusy(false);
    if (!sound) return;
    const source = ctx.createBufferSource();
    source.buffer = await ctx.decodeAudioData(await sound.arrayBuffer());
    source.connect(ctx.destination);
    source.start();
  };
  const on = ear.state.value !== "off";
  return (
    <div class="try">
      <Text value={text} onChange={setText} lang={code} dir="auto" aria-label={`Text to say in ${l.name}`} />
      <Button disabled={!l.speak} busy={busy} onClick={speak}><Play size={14} />Hear it</Button>
      <Button disabled={!l.listen || !Ear.available()} on={on} onClick={() => (on ? ear.finish() : ear.start().catch(() => toast("The microphone isn't available.", true)))}>{on ? <Square size={14} /> : <Mic size={14} />}{on ? "Listening" : "Speak"}</Button>
      {heard && <span class="small dim" lang={code}>{heard}</span>}
    </div>
  );
}
