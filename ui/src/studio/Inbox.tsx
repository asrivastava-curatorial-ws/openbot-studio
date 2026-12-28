import { Bot as BotIcon, Headset, MessageSquareReply, Search, SendHorizontal, StickyNote, ThumbsDown, ThumbsUp, Trash2, UserRound } from "lucide-preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { Rich } from "../chat/said";
import { bot } from "../lib/doc";
import { del, get, post } from "../lib/net";
import type { Message } from "../lib/types";
import { ago, attempt, Button, confirm, count, IconButton, menuUnder, Select, Text, useLoad, useSettled } from "../lib/ui";
import { TagsBox } from "./People";
import { Decide } from "./Decide";
import { channelName } from "./Results";
import { can, canEdit, go, isRtl, languageName, user } from "./state";

const PAGE = 200;

export function Inbox({ id }: { id?: string }) {
  const [only, setOnly] = useState("");
  const [mode, setMode] = useState("");
  const [query, setQuery] = useState("");
  const [most, setMost] = useState(PAGE);
  const words = useSettled(query);
  const ask = () => get(`/api/conversations?bot=${only}&mode=${mode === "waiting" ? mode : ""}&staff=${mode === "mine" ? encodeURIComponent(user.value?.name ?? "") : ""}&team=${mode.startsWith("team:") ? encodeURIComponent(mode.slice(5)) : ""}&q=${encodeURIComponent(words)}&count=${most}`);
  const [list, reload] = useLoad<any[]>(ask, [only, mode, words, most]);
  const [bots] = useLoad<any[]>(() => get("/api/bots"));
  useEffect(() => {
    const f = (m: any) => { if (m.t === "conversation") reload(); };
    bot.heard.add(f);
    // Conversations without staff don't announce themselves, so look now and then.
    const timer = setInterval(reload, 10_000);
    return () => { bot.heard.delete(f); clearInterval(timer); };
  }, [only, mode, words, most]);
  useEffect(() => setMost(PAGE), [only, mode, words]);
  if (!list) return null;
  const names = Object.fromEntries((bots ?? []).map((b) => [b.id, b.name]));
  return (
    <main class="inbox">
      <h1 class="unseen">Inbox</h1>
      <nav aria-label="Conversations">
        <header class="stack tight">
          <div class="row"><Select aria-label="Bot" value={only} options={[["", "All bots"], ...(bots ?? []).map((b): [string, string] => [b.id, b.name])]} onChange={setOnly} /><Select aria-label="Which" value={mode} options={[["", "Everyone"], ["waiting", "Waiting"], ["mine", "Mine"], ...can.value.teams.map((t): [string, string] => [`team:${t}`, t])]} onChange={setMode} /></div>
          <div class="searchbox"><Search size={15} /><Text value={query} onChange={setQuery} placeholder="Search names and messages" aria-label="Search" /></div>
        </header>
        {!list.length && <p class="empty">{query || mode ? "Nothing fits that." : "Conversations with published bots appear here. When someone asks for a person, theirs comes first."}</p>}
        {list.map((c) => (
          <button type="button" key={c.id} class={c.id === id ? "on" : ""} onClick={() => go(`/inbox/${c.id}`)}>
            <span class="row"><b class="grow clip" dir="auto">{c.name || `Visitor ${c.id.slice(0, 4)}`}</b><span class="dim small">{ago(c.seen)}</span></span>
            <span class="clip dim" dir="auto">{c.preview}</span>
            <span class="row small"><span class="dim grow clip">{names[c.bot] ?? c.bot}, {channelName(c.channel)}</span>{c.tags && c.tags.split(",").slice(0, 2).map((t: string) => <span class="tag" key={t}>{t}</span>)}{c.mode === "human" && <span class={`tag ${c.staff ? "" : "red"}`}>{c.staff || c.team || "Waiting for you"}</span>}</span>
          </button>
        ))}
        {list.length >= most && <button type="button" class="linkish" onClick={() => setMost(most + 400)}>Show older ones</button>}
      </nav>
      {id ? <Conversation key={id} id={id} mode={list.find((c) => c.id === id)?.mode} /> : <p class="empty grow">Choose a conversation to read it.</p>}
    </main>
  );
}

function Conversation({ id, mode }: { id: string; mode?: string }) {
  const [c, reload, error] = useLoad<any>(() => get(`/api/conversations/${id}`), [id]);
  const [colleagues] = useLoad<string[]>(() => get("/api/colleagues"));
  const [text, setText] = useState("");
  const [note, setNote] = useState(false);
  const [busy, setBusy] = useState(false);
  const [about, setAbout] = useState(false);
  const log = useRef<HTMLDivElement>(null);
  const box = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    const f = (m: any) => { if (m.t === "conversation" && m.id === id) reload(); };
    bot.heard.add(f);
    const timer = setInterval(reload, 2500);
    return () => { bot.heard.delete(f); clearInterval(timer); };
  }, [id]);
  useEffect(() => { log.current?.scrollTo({ top: log.current.scrollHeight }); }, [c?.messages.length]);
  if (error) return <p class="empty grow">{error}</p>;
  if (!c) return <div class="grow" />;
  const human = (c.state.mode ?? mode) === "human";
  const act = async (body: unknown) => {
    setBusy(true);
    const ok = await attempt(post(`/api/conversations/${id}`, body));
    setBusy(false);
    reload();
    return ok;
  };
  const send = async () => {
    if (!text.trim()) return;
    if (note) { if (await act({ do: "note", text })) setText(""); return; }
    if (!human) await act({ do: "take" });
    if (await act({ do: "reply", text })) setText("");
  };
  const { row, person } = c;
  const name = person?.name || row.name || `Visitor ${id.slice(0, 4)}`;
  const vars = Object.entries({ ...c.state.vars }).filter(([k, v]) => !["bot", "open", "channel", "contact"].includes(k) && !k.startsWith("#") && v !== null && v !== "");
  const media = (ref: string) => { const rest = ref.replace(/^(asset|audio|video|file):/, ""); return /^https?:|^\//.test(rest) ? rest : `/api/v1/bots/${c.bot}/media/${rest}`; };
  const replies = can.value.replies;
  const teams = can.value.teams;
  const give = [...teams.map((team) => ({ label: `Team ${team}`, run: () => act({ do: "give", team }) })), ...(colleagues ?? []).filter((n) => n !== user.value?.name).map((staff) => ({ label: staff, run: () => act({ do: "give", staff }) }))];
  const put = (t: string) => { const el = box.current!; el.setRangeText(t, el.selectionStart, el.selectionEnd, "end"); setText(el.value); el.focus(); };
  const rtl = isRtl(row.lang);
  return (
    <>
      <section class="talk" aria-label="Conversation">
        <header>
          <div class="grow" style="min-width:0"><b class="clip" dir="auto">{name}</b><div class="dim small clip">{channelName(row.channel)}, {languageName(row.lang)}{(row.staff || row.team) && `, with ${row.staff || row.team}`}</div></div>
          {give.length > 0 && <Button onClick={(e) => menuUnder(e.currentTarget, [...give, ...(row.staff || row.team ? [null, { label: "Nobody", run: () => act({ do: "give" }) }] : [])])}>{row.staff || row.team || "Give to…"}</Button>}
          {row.channel === "run" ? <a class="btn" href={`#/bot/${c.bot}/runs/${id}`}>Everything it has done</a> : human ? <Button busy={busy} onClick={() => act({ do: "return" })}><BotIcon size={15} />Hand back to the bot</Button> : c.state.mode !== "ended" && <Button busy={busy} onClick={() => act({ do: "take" })}><Headset size={15} />Take over</Button>}
          <IconButton kind="bare" on={about} label="About this visitor" onClick={() => setAbout(!about)}><UserRound size={15} /></IconButton>
          {canEdit.value && <IconButton kind="bare" label="Delete this conversation" onClick={async () => { if (await confirm("Delete this conversation?", "It is removed for good.", "Delete")) { await attempt(del(`/api/conversations/${id}`)); go("/inbox"); } }}><Trash2 size={15} /></IconButton>}
        </header>
        <div class="log" ref={log}>
          {c.messages.map((m: Message & { at: number; meant?: string; notes?: string; who?: string }) => (
            <div key={m.id} class={`said ${(m.role as string) === "note" ? "memo" : m.role}`}>
              <span class="small dim">{(m.role as string) === "note" ? `Note by ${m.who ?? "a colleague"}, only for you and your colleagues` : { user: name, bot: "Bot", operator: m.who || "Staff" }[m.role]} <time>{new Date(m.at * 1000).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" })}</time></span>
              <div class="bubble" dir="auto">
                {m.image && (/^file:/.test(m.image) ? <a href={media(m.image)} target="_blank">{m.text || m.alt || "File"}</a> : /^audio:/.test(m.image) ? <audio controls src={media(m.image)} /> : /^video:/.test(m.image) ? <video controls src={media(m.image)} /> : <a href={media(m.image)} target="_blank"><img src={media(m.image)} alt={m.alt ?? m.text} /></a>)}
                {m.text && !m.image?.startsWith("file:") && <Rich text={m.text} links />}
                {m.links?.map((l) => <a class="tag" key={l.url} href={l.url} target="_blank" rel="noopener noreferrer">{l.label}</a>)}
              </div>
              {m.meant && m.meant !== m.text && <span class="small dim" dir="auto">Translated: {m.meant}</span>}
              {!!m.rating && <span class="small dim row">{m.rating > 0 ? <><ThumbsUp size={12} />Found helpful</> : <><ThumbsDown size={12} />Not helpful</>}</span>}
            </div>
          ))}
        </div>
        {c.asks && <div class="askbox"><Decide key={JSON.stringify(c.asks)} id={id} asks={c.asks} onDone={reload} /></div>}
        {row.channel !== "run" && <footer class={note ? "note-on" : ""}>
          <div class="tabs small" role="tablist"><button type="button" role="tab" aria-selected={!note} class={note ? "" : "on"} onClick={() => setNote(false)}>Reply</button><button type="button" role="tab" aria-selected={note} class={note ? "on" : ""} onClick={() => setNote(true)}><StickyNote size={13} />Note for colleagues</button>
            {replies.length > 0 && !note && <button type="button" onClick={(e) => menuUnder(e.currentTarget, replies.map((r) => ({ label: r.name, run: () => put(r.text) })))}><MessageSquareReply size={13} />Saved replies</button>}</div>
          <div class="row">
            <textarea ref={box} class="area" rows={2} dir={rtl ? "auto" : undefined} value={text} placeholder={note ? "The visitor never sees this" : human ? "Write to the visitor" : "Writing here takes the conversation over from the bot"} aria-label={note ? "Note" : "Reply"} onInput={(e) => setText(e.currentTarget.value)}
              onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey && !e.isComposing) { e.preventDefault(); send(); } }} />
            <Button kind="go" busy={busy} disabled={!text.trim()} onClick={send}><SendHorizontal size={15} />{note ? "Add" : "Send"}</Button>
          </div>
        </footer>}
      </section>
      {about && (
        <aside class="side" aria-label="About this visitor">
          <div class="body stack">
            <div class="field"><span class="label">Tags on this conversation</span><TagsBox value={(row.tags ?? "").split(",").filter(Boolean)} known={[]} onChange={(tags) => act({ do: "tag", tags })} /></div>
            {person && <div class="field"><span class="label">Remembered about them</span><table class="values"><tbody>{Object.entries(person.data ?? {}).map(([k, v]) => <tr key={k}><th>{k}</th><td>{typeof v === "object" ? JSON.stringify(v) : String(v)}</td></tr>)}</tbody></table>
              <p class="dim small">{count(person.conversations, "conversation")}. {canEdit.value && <a href={`#/bot/${c.bot}/people`}>All people</a>}</p></div>}
            <div class="field"><span class="label">In this conversation</span>{vars.length ? <table class="values"><tbody>{vars.map(([k, v]) => <tr key={k}><th>{k}</th><td>{typeof v === "object" ? JSON.stringify(v) : String(v)}</td></tr>)}</tbody></table> : <p class="dim">Nothing remembered yet</p>}</div>
          </div>
        </aside>
      )}
    </>
  );
}
