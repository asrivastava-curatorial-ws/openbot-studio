import { BellOff, Download, Megaphone, Search, Trash2 } from "lucide-preact";
import { useEffect, useState } from "preact/hooks";
import { del, get, post, put } from "../lib/net";
import type { Bot } from "../lib/types";
import { ago, attempt, Button, confirm, count, Dialog, Field, Num, Select, Text, toast, Toggle, useLoad, useSettled } from "../lib/ui";
import { parse } from "./BotPanel";
import { Rows } from "./fields";
import { flowIds, flowName } from "./nodes";
import { channelName } from "./Results";
import { can, jobs, languageName, MAIN, save } from "./state";

interface Person { id: string; channel: string; channelName: string; peer: string; name: string; lang: string; data: Record<string, unknown>; tags: string; muted: boolean; created: number; seen: number; conversations: number }
const tagsOf = (p: Person) => p.tags.split(",").filter(Boolean);

/** The visitors the bot remembers, and writing to many of them. */
export function People({ doc }: { doc: Bot }) {
  const [query, setQuery] = useState("");
  const words = useSettled(query);
  const [tag, setTag] = useState("");
  const [data, reload] = useLoad<{ people: Person[]; total: number }>(() => get(`/api/bots/${doc.id}/people?q=${encodeURIComponent(words)}&tag=${encodeURIComponent(tag)}`), [doc.id, words, tag]);
  const [open, setOpen] = useState<Person>();
  const [writing, write] = useState(false);
  const [tags, setTags] = useState<string[]>([]);
  useEffect(() => { if (data) setTags((t) => [...new Set([...t, ...data.people.flatMap(tagsOf)])].sort()); }, [data]);
  if (!data) return null;
  const job = jobs.value[`broadcast-${doc.id}`];
  const running = job?.state === "running";
  return (
    <main class="page wide">
      <div class="row wrap">
        <h1 class="grow">People</h1>
        <Button onClick={() => save(`/api/bots/${doc.id}/people/csv`)} disabled={!data.total}><Download size={15} />Export CSV</Button>
        <Button kind="go" onClick={() => write(true)} disabled={running}><Megaphone size={15} />Write to many</Button>
      </div>
      <p class="dim">Everyone who wrote to this bot on a messaging channel. Visitors of its page and button are here as well when the bot remembers them, which is set under <a href={`#/bot/${doc.id}/look`}>Look</a>. What a flow stores in <code>contact.name</code> or any other <code>contact.</code> variable is kept here for their next visit.</p>
      {job && job.state !== "done" && (
        <div class="note row wrap"><span class="grow">{running ? `${job.title}: ${job.done} of ${job.total} sent` : job.error}</span>{running && <><div class="bar" style="width:160px"><i style={`width:${job.total ? (job.done / job.total) * 100 : 2}%`} /></div><Button onClick={() => attempt(del(`/api/jobs/${job.id}`))}>Stop</Button></>}</div>
      )}
      <div class="row wrap">
        <div class="searchbox grow"><Search size={16} /><Text value={query} onChange={setQuery} placeholder="Name, number or anything remembered" aria-label="Search people" /></div>
        {tags.length > 0 && <div style="width:200px"><Select aria-label="Tag" value={tag} options={[["", "Every tag"], ...tags.map((t): [string, string] => [t, t])]} onChange={setTag} /></div>}
      </div>
      {data.people.length ? (
        <div class="gridbox">
          <table class="grid plain">
            <thead><tr><th>Name</th><th>Writes from</th><th>Language</th><th>Remembered</th><th>Tags</th><th class="num">Conversations</th><th>Last here</th></tr></thead>
            <tbody>
              {data.people.map((p) => (
                <tr key={p.id} class="opens" onClick={() => setOpen(p)}>
                  <td><button type="button" class="linkish" onClick={() => setOpen(p)}>{p.name || p.peer || `Visitor ${p.id.slice(0, 4)}`}</button>{p.muted && <span title="Left out when writing to many"> <BellOff size={12} /></span>}</td>
                  <td>{channelName(p.channelName)}{p.peer && <span class="dim"> {p.peer}</span>}</td>
                  <td>{languageName(p.lang)}</td>
                  <td><div class="clip" style="max-width:340px">{Object.entries(p.data).filter(([k]) => k !== "name").map(([k, v]) => `${k}: ${typeof v === "object" ? JSON.stringify(v) : v}`).join(", ")}</div></td>
                  <td>{tagsOf(p).map((t) => <span class="tag" key={t}>{t}</span>)}</td>
                  <td class="num">{p.conversations}</td>
                  <td class="dim">{ago(p.seen)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : <p class="empty">{query || tag ? "Nobody fits that." : "Nobody yet. People appear here once they write to the published bot."}</p>}
      {data.total > data.people.length && !query && !tag && <p class="dim small">The {data.people.length} most recent of {count(data.total, "person", "people")}. Search to find others.</p>}
      {open && <PersonDialog key={open.id} doc={doc} p={open} known={tags} onClose={() => { setOpen(undefined); reload(); }} />}
      {writing && <Broadcast doc={doc} tags={tags} onClose={() => write(false)} />}
    </main>
  );
}

export function TagsBox({ value, known, onChange }: { value: string[]; known: string[]; onChange: (v: string[]) => void }) {
  const [text, setText] = useState("");
  const add = () => { const t = text.replace(/,/g, " ").trim(); if (t && !value.includes(t)) onChange([...value, t]); setText(""); };
  return (
    <div class="chips">
      {value.map((t) => <button type="button" class="chip" key={t} title="Remove" onClick={() => onChange(value.filter((x) => x !== t))}>{t} ×</button>)}
      <input class="input" value={text} list="known-tags" placeholder="Add a tag" aria-label="Add a tag" onInput={(e) => setText(e.currentTarget.value)} onBlur={add} onKeyDown={(e) => { if (e.key === "Enter" || e.key === ",") { e.preventDefault(); add(); } }} />
      <datalist id="known-tags">{known.filter((t) => !value.includes(t)).map((t) => <option key={t} value={t} />)}</datalist>
    </div>
  );
}

function PersonDialog({ doc, p, known, onClose }: { doc: Bot; p: Person; known: string[]; onClose: () => void }) {
  const [name, setName] = useState(p.name);
  const [tags, setTags] = useState(tagsOf(p));
  const [muted, setMuted] = useState(p.muted);
  const [values, setValues] = useState(() => Object.entries(p.data).filter(([k]) => k !== "name").map(([key, v]) => ({ key, value: typeof v === "string" ? v : JSON.stringify(v) })));
  const [talks] = useLoad<any[]>(() => get(`/api/conversations?bot=${doc.id}&contact=${p.id}`), [p.id]);
  const base = `/api/bots/${doc.id}/people/${p.id}`;
  const run = async () => {
    const data = { ...Object.fromEntries(values.filter((v) => v.key.trim()).map((v) => [v.key.trim(), parse(v.value)])), ...(name.trim() ? { name: name.trim() } : {}) };
    if (await attempt(put(base, { name, tags, muted, data }), "Saved.")) onClose();
  };
  const forget = async () => {
    if (await confirm(`Forget ${p.name || "this person"}?`, "Everything remembered about them and all their conversations are deleted for good.", "Forget") && await attempt(del(base), "Forgotten.")) onClose();
  };
  return (
    <Dialog title={p.name || p.peer || `Visitor ${p.id.slice(0, 4)}`} onClose={onClose} footer={<>
      <Button kind="bad" onClick={forget}><Trash2 size={15} />Forget</Button><Button onClick={() => save(`${base}/data`)}><Download size={15} />All their data</Button><span class="grow" />
      <Button onClick={onClose}>Cancel</Button><Button kind="go" onClick={run}>Save</Button></>}>
      <p class="dim small">{channelName(p.channelName)}{p.peer && `, ${p.peer}`}. {languageName(p.lang)}. First here {ago(p.created)}, last {ago(p.seen)}.</p>
      <Field label="Name"><Text value={name} onChange={setName} /></Field>
      <Field label="Tags" hint="For finding people again, and for writing to some of them."><TagsBox value={tags} known={known} onChange={setTags} /></Field>
      <Field label="Remembered" hint={<>Flows read these as <code>contact.name</code>.</>}>
        <Rows items={values} blank={() => ({ key: "", value: "" })} add="Add something" onChange={setValues}>{(v, set) => <div class="row"><Text value={v.key} onChange={(key) => set({ key: key.replace(/[^\p{L}\p{N}_]/gu, "_") })} placeholder="school" /><Text value={v.value} onChange={(value) => set({ value })} /></div>}</Rows>
      </Field>
      <Toggle label="Leave out when writing to many" value={muted} onChange={setMuted} />
      {!!talks?.length && <Field label="Conversations"><div class="panel list">{talks.slice(0, 12).map((c) => <a class="row plainlink" key={c.id} href={`#/inbox/${c.id}`} onClick={onClose}><span class="grow clip">{c.preview}</span><span class="dim small">{ago(c.seen)}</span></a>)}</div></Field>}
    </Dialog>
  );
}

/** Starts a flow for everyone who has written on a channel. */
function Broadcast({ doc, tags, onClose }: { doc: Bot; tags: string[]; onClose: () => void }) {
  const flows = flowIds(doc).filter((f) => f !== MAIN);
  const channels = can.value.connections.filter((c) => c.kind === "channel" && c.bot === doc.id && c.enabled && c.api !== "phone");
  const [flow, setFlow] = useState(flows[0] ?? "");
  const [channel, setChannel] = useState(channels[0]?.id ?? "");
  const [tag, setTag] = useState("");
  const [pace, setPace] = useState(60);
  const [people, setPeople] = useState<number>();
  const [error, setError] = useState("");
  const body = { flow, channel, tag, pace };
  useEffect(() => {
    if (!flow || !channel) return;
    post(`/api/bots/${doc.id}/broadcast`, { ...body, count: true }).then((r) => { setPeople(r.people); setError(""); }, (e) => { setPeople(undefined); setError(e.message); });
  }, [flow, channel, tag]);
  const run = async () => {
    if (!(await confirm(`Write to ${count(people!, "person", "people")}?`, "Each of them gets the flow you chose, now. This can't be taken back.", "Write"))) return;
    if (await attempt(post(`/api/bots/${doc.id}/broadcast`, body))) { toast("Writing. Progress is shown on this page."); onClose(); }
  };
  const service = channels.find((c) => c.id === channel)?.api ?? "";
  return (
    <Dialog title="Write to many" onClose={onClose} footer={<><Button onClick={onClose}>Cancel</Button><Button kind="go" disabled={!people || !!error} onClick={run}><Megaphone size={15} />{people ? `Write to ${count(people, "person", "people")}` : "Write"}</Button></>}>
      <p class="dim">Runs one of the bot's flows for everyone who has written to it on a channel, such as an announcement or a question. People who are talking to a colleague are left alone.</p>
      {!flows.length ? <p class="note amber">Make a flow for the message first: open the flow list at the top left of the canvas, and add one. Then publish.</p>
        : !channels.length ? <p class="note amber">This bot isn't connected to a messaging channel yet. Web visitors can't be written to once they have left.</p> : <>
          <Field label="What they get"><Select value={flow} options={flows.map((f): [string, string] => [f, flowName(doc, f)])} onChange={setFlow} /></Field>
          <Field label="Channel"><Select value={channel} options={channels.map((c): [string, string] => [c.id, c.name])} onChange={setChannel} /></Field>
          {tags.length > 0 && <Field label="Only people tagged"><Select value={tag} options={[["", "Everyone"], ...tags.map((t): [string, string] => [t, t])]} onChange={setTag} /></Field>}
          <Field label="Messages a minute" hint="Services block senders that write too fast."><Num value={pace} min={1} max={1200} onChange={setPace} /></Field>
          {/^(whatsapp|messenger|instagram)/.test(service) && <p class="note amber">Meta only delivers ordinary messages within 24 hours after someone last wrote. For others, WhatsApp needs an approved template, which you can send with an “API” step.</p>}
          {error && <p class="err">{error}</p>}
        </>}
    </Dialog>
  );
}
