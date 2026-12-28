import { Check, MessageSquareText, RotateCcw, Trash2, X } from "lucide-preact";
import { useState } from "preact/hooks";
import { bot } from "../lib/doc";
import { get, post, put } from "../lib/net";
import type { Bot } from "../lib/types";
import { ago, attempt, Button, IconButton, Text, Toggle } from "../lib/ui";
import { KINDS } from "./nodes";
import { beside, remarks, selected, user } from "./state";

export async function loadRemarks(id: string) {
  const list = await get(`/api/bots/${id}/comments`).catch(() => null);
  if (list && bot.id === id) remarks.value = list.filter((r: any) => !r.parent).map((r: any) => ({ ...r, by: r.who, replies: list.filter((x: any) => x.parent === r.id) }));
}

/** What colleagues say about steps, or about the bot as a whole. */
export function Comments({ doc, node }: { doc: Bot; node: string }) {
  const [text, setText] = useState("");
  const [all, setAll] = useState(!node);
  const [done, setDone] = useState(false);
  const [round, setRound] = useState(0);
  const send = async (body: object) => {
    if (!(await attempt(post(`/api/bots/${doc.id}/comments`, body)))) return;
    setText("");
    setRound(round + 1);
    loadRemarks(doc.id);
  };
  const edit = async (id: string, body: object) => { await attempt(put(`/api/bots/${doc.id}/comments/${id}`, body)); loadRemarks(doc.id); };
  const list = remarks.value.filter((r) => (done || !r.done) && (all || !node || r.node === node));
  const name = (id: string) => { const n = doc.nodes[id]; return n ? n.title || KINDS[n.type].name : id ? "A step that is gone" : "The whole bot"; };
  return (
    <aside class="side" aria-label="Comments">
      <header><MessageSquareText size={16} /><h2 class="grow clip">{node && !all ? name(node) : "Comments"}</h2><IconButton kind="bare" label="Close" onClick={() => { beside.value = ""; }}><X size={16} /></IconButton></header>
      <div class="body stack">
        <div class="stack tight">
          <Text key={round} rows={3} value={text} onChange={setText} placeholder={node ? `About “${name(node)}”` : "About the bot. Choose a step to write about that."} aria-label="Comment" />
          <div class="row"><Button kind="go" disabled={!text.trim()} onClick={() => send({ node, text })}>Comment</Button></div>
        </div>
        {node && <Toggle label="Show comments on all steps" value={all} onChange={setAll} />}
        <Toggle label="Show finished ones" value={done} onChange={setDone} />
        {!list.length && <p class="dim">No comments{node && !all ? " on this step" : ""} yet.</p>}
        {list.map((r) => (
          <div class={`remarkbox ${r.done ? "done" : ""}`} key={r.id}>
            <div class="row small"><b>{r.by}</b><span class="dim grow">{ago(r.at)}</span>
              <IconButton kind="bare" label={r.done ? "Open it again" : "Mark as finished"} onClick={() => edit(r.id, { done: !r.done })}>{r.done ? <RotateCcw size={14} /> : <Check size={14} />}</IconButton>
              {(r.by === user.value?.name || user.value?.role === "owner") && <IconButton kind="bare" label="Delete" onClick={() => edit(r.id, { delete: true })}><Trash2 size={14} /></IconButton>}
            </div>
            {(all || !node) && <button type="button" class="linkish small" disabled={!doc.nodes[r.node]} onClick={() => { selected.value = [r.node]; }}>{name(r.node)}</button>}
            <p dir="auto">{r.text}</p>
            {r.replies?.map((x: any) => <div class="reply" key={x.id}><span class="small"><b>{x.who}</b> <span class="dim">{ago(x.at)}</span></span><p dir="auto">{x.text}</p></div>)}
            {!r.done && <Reply key={`${r.id}${r.replies?.length}`} onSend={(t) => send({ node: r.node, parent: r.id, text: t })} />}
          </div>
        ))}
      </div>
    </aside>
  );
}

function Reply({ onSend }: { onSend: (text: string) => void }) {
  const [text, setText] = useState("");
  return <Text value={text} onChange={setText} placeholder="Reply" aria-label="Reply" onEnter={() => { if (text.trim()) onSend(text); }} />;
}
