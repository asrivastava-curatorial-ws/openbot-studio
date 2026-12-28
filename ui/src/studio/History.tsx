import { History as HistoryIcon, X } from "lucide-preact";
import { useEffect, useState } from "preact/hooks";
import { bot } from "../lib/doc";
import { get, post } from "../lib/net";
import type { Bot } from "../lib/types";
import { attempt, Button, by, confirm, count, Dialog, IconButton, Text, useLoad } from "../lib/ui";
import { type Change, compare } from "./diff";
import { beside, selected } from "./state";

interface Entry { n: number; began: number; at: number; who: string; note: string }
const day = (t: number) => new Date(t * 1000).toLocaleDateString(undefined, { weekday: "long", day: "numeric", month: "long" });
const time = (t: number) => new Date(t * 1000).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });

/** Every state the bot has been in, to look at, compare, name and bring back. */
export function History({ doc }: { doc: Bot }) {
  const [list, reload] = useLoad<Entry[]>(() => get(`/api/bots/${doc.id}/history`), [doc.id]);
  const [open, setOpen] = useState<Entry>();
  const [naming, setNaming] = useState(0);
  const [note, setNote] = useState("");
  useEffect(() => {
    let timer = 0;
    const f = (m: any) => { if (m.t === "ops" || m.t === "doc") { clearTimeout(timer); timer = window.setTimeout(reload, 1500); } };
    bot.heard.add(f);
    return () => { bot.heard.delete(f); clearTimeout(timer); };
  }, [doc.id]);
  const days = new Map<string, Entry[]>();
  list?.forEach((e) => days.set(day(e.at), [...(days.get(day(e.at)) ?? []), e]));
  const name = async (e: Entry) => { await attempt(post(`/api/bots/${doc.id}/history/${e.n}`, { note })); setNaming(0); reload(); };
  return (
    <aside class="side" aria-label="History">
      <header><HistoryIcon size={16} /><h2 class="grow">History</h2><IconButton kind="bare" label="Close" onClick={() => { beside.value = ""; }}><X size={16} /></IconButton></header>
      <div class="body stack">
        <p class="dim small">Every change is kept by itself. Give a state a name to find it again; named ones are never cleared away.</p>
        {[...days].map(([d, entries]) => (
          <div class="stack tight" key={d}>
            <h3 class="dim">{d}</h3>
            {entries.map((e) => (
              <div class="when" key={e.n}>
                <button type="button" onClick={() => setOpen(e)}><b>{e.note || time(e.at)}</b><span class="dim small">{e.note ? time(e.at) : ""}{by(e.who) || (e.note ? "" : " on this computer")}</span></button>
                {naming === e.n ? <Text value={note} autoFocus onChange={setNote} onEnter={() => name(e)} placeholder="Name, then Enter" aria-label="Name of this state" /> : <button type="button" class="linkish small" onClick={() => { setNote(e.note); setNaming(e.n); }}>{e.note ? "Rename" : "Name it"}</button>}
              </div>
            ))}
          </div>
        ))}
      </div>
      {open && <Compare doc={doc} entry={open} earlier={list?.[list.findIndex((e) => e.n === open.n) + 1]} onClose={() => setOpen(undefined)} />}
    </aside>
  );
}

function Compare({ doc, entry, earlier, onClose }: { doc: Bot; entry: Entry; earlier?: Entry; onClose: () => void }) {
  const [then] = useLoad<Bot>(() => get(`/api/bots/${doc.id}/history/${entry.n}`), [entry.n]);
  const [before] = useLoad<Bot | null>(() => (earlier ? get(`/api/bots/${doc.id}/history/${earlier.n}`) : Promise.resolve(null)), [earlier?.n]);
  const [with_, setWith] = useState<"before" | "now">(earlier ? "before" : "now");
  const changes = then && (with_ === "now" ? compare(then, doc) : before ? compare(before, then) : []);
  const restore = async () => {
    if (!(await confirm("Bring this state back?", "It replaces what is in the editor for everyone. The present state stays in the history, so you can come back to it.", "Bring it back"))) return;
    if (await attempt(post(`/api/bots/${doc.id}/history/${entry.n}`, { restore: true }), "Restored.")) onClose();
  };
  return (
    <Dialog wide title={entry.note || `${day(entry.at)}, ${time(entry.at)}`} onClose={onClose} footer={<><Button onClick={onClose}>Close</Button><Button kind="go" onClick={restore}>Bring this state back</Button></>}>
      <div class="tabs small" role="tablist">
        {earlier && <button type="button" role="tab" aria-selected={with_ === "before"} class={with_ === "before" ? "on" : ""} onClick={() => setWith("before")}>What changed then</button>}
        <button type="button" role="tab" aria-selected={with_ === "now"} class={with_ === "now" ? "on" : ""} onClick={() => setWith("now")}>What has changed since</button>
      </div>
      {!changes ? <p class="dim">Comparing…</p> : <Changes list={changes} onShow={(id) => { selected.value = [id]; onClose(); }} />}
    </Dialog>
  );
}

export function Changes({ list, onShow }: { list: Change[]; onShow?: (node: string) => void }) {
  if (!list.length) return <p class="dim">Nothing is different.</p>;
  return (
    <div class="changes">
      <p class="dim small">{count(list.length, "difference")}</p>
      {list.map((c, i) => (
        <div class={`change ${c.kind}`} key={i}>
          <div class="row"><span class={`tag ${c.kind === "added" ? "green" : c.kind === "removed" ? "red" : "amber"}`}>{c.kind === "added" ? "Added" : c.kind === "removed" ? "Removed" : "Changed"}</span><b class="grow clip">{c.what}</b>{c.node && onShow && <Button kind="bare" onClick={() => onShow(c.node!)}>Show</Button>}</div>
          {c.details.slice(0, 30).map((d, j) => (
            <div class="detail" key={j}>
              {d.path && <span class="dim small">{d.path}</span>}
              {d.before && <del dir="auto">{d.before.slice(0, 600)}</del>}
              {d.after && <ins dir="auto">{d.after.slice(0, 600)}</ins>}
            </div>
          ))}
          {c.details.length > 30 && <p class="dim small">and {c.details.length - 30} more</p>}
        </div>
      ))}
    </div>
  );
}
