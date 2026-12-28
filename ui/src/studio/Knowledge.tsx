import { FileText, FileUp, Globe, RefreshCw, Search, Trash2 } from "lucide-preact";
import { useEffect, useState } from "preact/hooks";
import { bot } from "../lib/doc";
import { ApiError, del, get, post, put } from "../lib/net";
import type { Bot } from "../lib/types";
import { ago, attempt, Button, confirm, count, Dialog, Field, IconButton, mb, Num, pickFile, Select, Text, toast, Toggle, useLoad } from "../lib/ui";
import { TagsBox } from "./People";
import { editing, isOwner, jobs } from "./state";

const KINDS = ".pdf,.docx,.xlsx,.pptx,.odt,.odp,.txt,.md,.html,.htm,.csv,.tsv";
interface Doc { id: string; name: string; size: number; pages: number; added: number; passages: number; embedded: number; labels: string[]; source: string }

export function Knowledge({ doc }: { doc: Bot }) {
  const [data, reload] = useLoad<{ docs: Doc[]; embedder: string | null }>(() => get(`/api/bots/${doc.id}/docs`), [doc.id]);
  const [reading, setReading] = useState<string[]>([]);
  const [over, setOver] = useState(false);
  const [query, setQuery] = useState("");
  const [label, setLabel] = useState("");
  const [hits, setHits] = useState<any[]>();
  const [open, setOpen] = useState<Doc>();
  const [web, setWeb] = useState(false);
  const docs = data?.docs;
  useEffect(() => {
    let timer = 0;
    const f = (m: any) => { if (m.t === "docs" && m.bot === doc.id) { clearTimeout(timer); timer = window.setTimeout(reload, 200); } };
    bot.heard.add(f);
    return () => { bot.heard.delete(f); clearTimeout(timer); };
  }, [doc.id]);

  const add = async (files: File[]) => {
    setReading((r) => [...r, ...files.map((f) => f.name)]);
    for (const f of files) {
      try {
        await post(`/api/bots/${doc.id}/docs?name=${encodeURIComponent(f.name)}`, f);
      } catch (e) {
        toast(`${f.name}: ${(e as ApiError).message}`, true);
      }
      setReading((r) => r.filter((n) => n !== f.name));
      reload();
    }
  };
  useEffect(() => {
    if (!query.trim()) return setHits(undefined);
    const timer = setTimeout(async () => setHits(await attempt(bot.settled(() => get(`/api/bots/${doc.id}/search?lang=${editing.peek()}&labels=${encodeURIComponent(label)}&q=${encodeURIComponent(query)}`)))), 300);
    return () => clearTimeout(timer);
  }, [query, label, data]);

  const how = doc.reading ?? {};
  const set = (key: string, value: unknown) => bot.change({ path: ["reading"], value: { ...how, [key]: value } });
  const labels = [...new Set(docs?.flatMap((d) => d.labels))].sort();
  const used = Object.values(doc.nodes).some((n) => n.type === "knowledge" || (n.type === "ai" && n.data?.useKnowledge !== false)) || Object.values(doc.agents ?? {}).some((a) => a.documents !== "");
  const site = jobs.value[`site-${doc.id}`];
  const running = site?.state === "running";
  const passages = docs?.reduce((n, d) => n + d.passages, 0) ?? 0;
  const known = docs?.reduce((n, d) => n + d.embedded, 0) ?? 0;
  return (
    <main class="page">
      <h1>Documents this bot can answer from</h1>
      <div class={`drop ${over ? "over" : ""}`}
        onDragOver={(e) => { e.preventDefault(); setOver(true); }} onDragLeave={() => setOver(false)}
        onDrop={(e) => { e.preventDefault(); setOver(false); add([...(e.dataTransfer?.files ?? [])]); }}>
        <Button kind="go" onClick={async () => add(await pickFile(KINDS, true))}><FileUp size={15} />Add documents</Button>
        <Button onClick={() => setWeb(true)} disabled={running}><Globe size={15} />Read a website</Button>
        <span class="dim">or drop files here: PDF, Word, Excel, PowerPoint, OpenDocument, text, HTML or CSV. They stay on this computer.</span>
      </div>
      {!used && !!docs?.length && <p class="note amber">No step in the flow uses these yet. Add an “AI reply” or a “Find in documents” step, or an agent.</p>}
      {running && <div class="note row wrap"><span class="grow">{site.title}: {count(site.done, "page")} so far</span><Button onClick={() => attempt(del(`/api/jobs/${site.id}`))}>Stop</Button></div>}
      {(!!docs?.length || !!reading.length) && (
        <div class="panel list">
          {reading.map((n) => <div class="row" key={n}><FileText size={16} /><span class="grow clip">{n}</span><span class="dim small">Reading…</span></div>)}
          {docs?.map((d) => (
            <div class="row" key={d.id}>
              {d.source ? <Globe size={16} color="var(--dim)" /> : <FileText size={16} color="var(--dim)" />}
              <button type="button" class="linkish grow clip" onClick={() => setOpen(d)}>{d.name}</button>
              {d.labels.map((l) => <span class="tag" key={l}>{l}</span>)}
              <span class="dim small hide-s">{d.pages > 1 ? `${d.pages} pages, ` : ""}{count(d.passages, "passage")}</span>
              <span class="dim small hide-s">{mb(d.size)}</span><span class="dim small hide-s">{ago(d.added)}</span>
              {d.source && <IconButton kind="bare" label={`Read ${d.name} again`} onClick={async () => { await attempt(post(`/api/bots/${doc.id}/docs/${d.id}`), "Read again."); reload(); }}><RefreshCw size={15} /></IconButton>}
              <IconButton kind="bare" label={`Remove ${d.name}`} onClick={async () => { if (await confirm(`Remove ${d.name}?`, "The bot stops answering from it. The original is not touched.", "Remove")) { await attempt(del(`/api/bots/${doc.id}/docs/${d.id}`)); reload(); } }}><Trash2 size={15} /></IconButton>
            </div>
          ))}
        </div>
      )}
      {passages > 0 && (data!.embedder
        ? <p class="dim small">{known >= passages ? "Questions are matched by meaning as well as by words, across languages." : `Working out what the passages mean: ${known} of ${passages}.`}</p>
        : <p class="dim small">Questions are matched by their words. {isOwner.value ? <>For other wordings and other languages, get the “Meaning” model under <a href="#/settings/voice">Voice and models</a>.</> : "The person who runs OpenBot can add matching by meaning."}</p>)}
      {!!docs?.length && (
        <section class="stack">
          <h2>Try a question</h2>
          <div class="row wrap">
            <div class="searchbox grow"><Search size={16} /><Text value={query} onChange={setQuery} placeholder="Ask what a visitor might ask" aria-label="Question" /></div>
            {labels.length > 0 && <div style="width:190px"><Select aria-label="Label" value={label} options={[["", "All documents"], ...labels.map((l): [string, string] => [l, l])]} onChange={setLabel} /></div>}
          </div>
          {hits && !hits.length && <p class="dim">Nothing in the documents matches that.</p>}
          {hits?.map((h, i) => (
            <div class="hit" key={i}>
              <div class="row small"><b class="grow clip">{h.name}{h.page ? `, page ${h.page}` : ""}</b><span class={`tag ${h.score >= 0.5 ? "green" : h.score >= 0.35 ? "amber" : ""}`}>{Math.round(h.score * 100)}%</span></div>
              <p dir="auto">{h.text}</p>
            </div>
          ))}
        </section>
      )}
      <details><summary class="dim">How documents are cut and searched</summary>
        <div class="stack" style="padding-top:12px">
          <div class="two">
            <Field label="Letters in a passage" hint="Shorter ones are more exact, longer ones hold more context. Counts for documents that you add from now on; add the others again."><Num value={how.size ?? 700} min={150} max={6000} onChange={(size) => set("size", size)} /></Field>
            <Field label="Questions are compared by"><Select value={how.by ?? "both"} options={[["both", "Words and meaning"], ["words", "Words only, for part numbers and names"], ["meaning", "Meaning only"]]} onChange={(by) => set("by", by)} /></Field>
          </div>
          <Toggle label="Let the model sort what is found" hint="It looks at the best passages first and puts those on top that really answer the question. Every answer takes a little longer." value={!!how.sort} onChange={(v) => set("sort", v)} />
        </div>
      </details>
      {open && <DocDialog key={open.id} doc={doc} d={open} known={labels} onClose={(changed) => { setOpen(undefined); if (changed) reload(); }} />}
      {web && <SiteDialog doc={doc} known={labels} onClose={(done) => { setWeb(false); if (done) reload(); }} />}
    </main>
  );
}

function DocDialog({ doc, d, known, onClose }: { doc: Bot; d: Doc; known: string[]; onClose: (changed?: boolean) => void }) {
  const [labels, setLabels] = useState(d.labels);
  const [query, setQuery] = useState("");
  const [list] = useLoad<{ page?: number; head: string; text: string }[]>(() => get(`/api/bots/${doc.id}/docs/${d.id}`), [d.id]);
  const save = async () => { if (await attempt(put(`/api/bots/${doc.id}/docs/${d.id}`, { labels }))) onClose(true); };
  const q = query.trim().toLowerCase();
  const seen = list?.filter((p) => !q || `${p.head} ${p.text}`.toLowerCase().includes(q));
  return (
    <Dialog wide title={d.name} onClose={() => onClose()} footer={<><Button onClick={() => onClose()}>Close</Button><Button kind="go" disabled={labels.join() === d.labels.join()} onClick={save}>Save labels</Button></>}>
      {d.source && <a class="clip" href={d.source} target="_blank" rel="noopener noreferrer">{d.source}</a>}
      <Field label="Labels" hint="A step can be told to read only documents with a label, such as “dinosaurs” or “staff”."><TagsBox value={labels} known={known} onChange={setLabels} /></Field>
      <Field label="What the bot reads" hint={`${count(d.passages, "passage")}. Each is found on its own.`}><Text value={query} onChange={setQuery} placeholder="Search in this document" /></Field>
      <div class="stack tight passages">{seen?.slice(0, 200).map((p, i) => <div class="hit" key={i}>{(p.page || p.head) && <b class="small">{[p.head, p.page && `page ${p.page}`].filter(Boolean).join(", ")}</b>}<p dir="auto">{p.text}</p></div>)}</div>
    </Dialog>
  );
}

function SiteDialog({ doc, known, onClose }: { doc: Bot; known: string[]; onClose: (done?: boolean) => void }) {
  const [url, setUrl] = useState("");
  const [all, setAll] = useState(false);
  const [pages, setPages] = useState(40);
  const [labels, setLabels] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const run = async () => {
    setBusy(true);
    const done = await attempt(post(`/api/bots/${doc.id}/pages`, { url: url.trim(), pages: all ? pages : 1, labels: labels.join(",") }));
    setBusy(false);
    if (done) { toast(all ? "Reading the website. Pages appear in the list as they come." : `${done.name} added.`); onClose(true); }
  };
  return (
    <Dialog title="Read a website" onClose={() => onClose()} footer={<><Button onClick={() => onClose()}>Cancel</Button><Button kind="go" busy={busy} disabled={!url.trim()} onClick={run}>Read it</Button></>}>
      <Field label="Address"><Text value={url} onChange={setUrl} autoFocus onEnter={run} placeholder="https://www.vismuseum.gov.in/" /></Field>
      <Toggle label="Also read the pages it links to" hint="Only below this address, slowly, and never pages the website closes to robots." value={all} onChange={setAll} />
      {all && <Field label="Pages at most"><Num value={pages} min={2} max={300} onChange={setPages} /></Field>}
      <Field label="Labels"><TagsBox value={labels} known={known} onChange={setLabels} /></Field>
      <p class="dim small">Read only what you may use. The bot quotes from it, and answers from the state it was in when it was read; the ↻ button reads it again.</p>
    </Dialog>
  );
}
