import { Check, CircleOff, Search, Sparkles, ThumbsDown } from "lucide-preact";
import { useEffect, useMemo, useState } from "preact/hooks";
import { bot } from "../lib/doc";
import { get, post } from "../lib/net";
import type { Bot } from "../lib/types";
import { ago, attempt, Button, count, Dialog, Field, Select, Text, useLoad } from "../lib/ui";
import { KINDS } from "./nodes";
import { can, go, isOwner, languageName, selected } from "./state";

interface Miss { n: number; kind: string; node: string; text: string; lang: string; best: string; score: number; answer: string; count: number; at: number; state: string; session: string }

/** Questions the bot didn't understand, and topics that are easy to mix up. */
export function Improve({ doc }: { doc: Bot }) {
  const [tab, setTab] = useState<"asked" | "topics">("asked");
  return (
    <main class="page">
      <h1>Improve</h1>
      <div class="tabs small" role="tablist">{([["asked", "What visitors asked"], ["topics", "How well topics are told apart"]] as const).map(([id, name]) => <button type="button" role="tab" key={id} aria-selected={tab === id} class={tab === id ? "on" : ""} onClick={() => setTab(id)}>{name}</button>)}</div>
      {tab === "asked" ? <Asked doc={doc} /> : <Topics doc={doc} />}
    </main>
  );
}

function Asked({ doc }: { doc: Bot }) {
  const [list, reload] = useLoad<Miss[]>(() => get(`/api/bots/${doc.id}/misses`), [doc.id]);
  const [show, setShow] = useState("open");
  const [chosen, choose] = useState<number[]>([]);
  const [teaching, teach] = useState<number[]>();
  useEffect(() => {
    let timer = 0;
    const f = (m: any) => { if (m.t === "conversation") { clearTimeout(timer); timer = window.setTimeout(reload, 2000); } };
    bot.heard.add(f);
    return () => { bot.heard.delete(f); clearTimeout(timer); };
  }, [doc.id]);
  if (!list) return null;
  const open = list.filter((m) => !m.state);
  const seen = list.filter((m) => (show === "open" ? !m.state : show === "rated" ? m.kind === "unhelpful" && !m.state : !!m.state));
  const settle = async (ids: number[], action: string) => { await attempt(post(`/api/bots/${doc.id}/misses`, { ids, action })); choose([]); reload(); };
  return (
    <>
      <p class="dim">Questions from real visitors that matched nothing, and answers they didn't find helpful. Add one to a topic and the bot knows it from the next time you publish.</p>
      <div class="row wrap">
        <div style="width:240px"><Select aria-label="Show" value={show} options={[["open", `Open (${open.length})`], ["rated", `Rated not helpful (${open.filter((m) => m.kind === "unhelpful").length})`], ["done", "Dealt with"]]} onChange={(v) => { setShow(v); choose([]); }} /></div>
        <span class="grow" />
        {chosen.length > 0 && <><Button kind="go" onClick={() => teach(chosen)}><Sparkles size={15} />Teach {chosen.length}</Button><Button onClick={() => settle(chosen, "ignore")}><CircleOff size={15} />Ignore</Button></>}
      </div>
      {!seen.length && <p class="empty">{show === "open" ? "Nothing to deal with. Questions appear here as visitors ask them." : "Nothing here."}</p>}
      <div class={seen.length ? "panel list" : ""}>
        {seen.map((m) => {
          const n = doc.nodes[m.node];
          return (
            <div class="row wrap miss" key={m.n}>
              <input type="checkbox" aria-label={`Choose “${m.text}”`} checked={chosen.includes(m.n)} onChange={(e) => choose(e.currentTarget.checked ? [...chosen, m.n] : chosen.filter((x) => x !== m.n))} />
              <div class="grow">
                <p dir="auto" lang={m.lang}><b>{m.text}</b></p>
                <p class="dim small">
                  {m.count > 1 && `Asked ${m.count} times. `}{languageName(m.lang)}, {ago(m.at)}{n && <>, at <button type="button" class="linkish" onClick={() => { selected.value = [m.node]; go(`/bot/${doc.id}/flow`); }}>{n.title || KINDS[n.type].name}</button></>}
                  {m.best && `. Closest: ${m.best} (${Math.round(m.score * 100)}%)`}
                </p>
                {m.kind === "unhelpful" && m.answer && <p class="small answer"><ThumbsDown size={12} /> <span dir="auto">{m.answer.slice(0, 260)}</span></p>}
              </div>
              {m.session && <a class="btn bare" href={`#/inbox/${m.session}`}>Read it</a>}
              {!m.state ? <><Button onClick={() => teach([m.n])}>Teach</Button><Button kind="bare" onClick={() => settle([m.n], m.kind === "unhelpful" ? "done" : "ignore")}>{m.kind === "unhelpful" ? "Done" : "Ignore"}</Button></> : <><span class="tag">{m.state === "taught" ? "Taught" : m.state === "done" ? "Done" : "Ignored"}</span><Button kind="bare" onClick={() => settle([m.n], "open")}>Open again</Button></>}
            </div>
          );
        })}
      </div>
      {teaching && <Teach doc={doc} list={list.filter((m) => teaching.includes(m.n))} onClose={(done) => { teach(undefined); if (done) { choose([]); reload(); } }} />}
    </>
  );
}

function Teach({ doc, list, onClose }: { doc: Bot; list: Miss[]; onClose: (done?: boolean) => void }) {
  const routes = Object.values(doc.nodes).filter((n) => n.type === "route");
  const first = list.find((m) => doc.nodes[m.node]?.type === "route")?.node ?? routes[0]?.id ?? "";
  const [node, setNode] = useState(first);
  const topics: any[] = doc.nodes[node]?.data?.intents ?? [];
  const [topic, setTopic] = useState(() => topics.find((t) => t.label === list[0]?.best)?.id ?? topics[0]?.id ?? "");
  const [label, setLabel] = useState("");
  const [scores, setScores] = useState<any[]>();
  useEffect(() => { if (list[0] && node) post(`/api/bots/${doc.id}/understanding`, { node, text: list[0].text }).then((r) => { setScores(r.topics); if (r.topics[0]) setTopic(r.topics[0].id); }, () => {}); }, [node]);
  const run = async () => {
    if (await attempt(bot.settled(() => post(`/api/bots/${doc.id}/misses`, { ids: list.map((m) => m.n), action: "teach", node, topic: topic === "new" ? "" : topic, label })), "Learned. Publish to let visitors have it.")) onClose(true);
  };
  if (!routes.length) return <Dialog title="No topics yet" onClose={() => onClose()}><p>Add a “Topics” step to the flow first. Then questions like this one can be sorted into topics.</p></Dialog>;
  return (
    <Dialog title={list.length === 1 ? "What did this mean?" : `What did these ${list.length} mean?`} onClose={() => onClose()} footer={<><Button onClick={() => onClose()}>Cancel</Button><Button kind="go" disabled={topic === "new" && !label.trim()} onClick={run}><Check size={15} />Add to the topic</Button></>}>
      <ul class="plain">{list.slice(0, 8).map((m) => <li key={m.n} dir="auto">{m.text}</li>)}</ul>
      {routes.length > 1 && <Field label="Step"><Select value={node} options={routes.map((n): [string, string] => [n.id, n.title || (n.data?.intents ?? []).slice(0, 3).map((i: any) => i.label).join(", ")])} onChange={setNode} /></Field>}
      <Field label="Topic"><Select value={topic} options={[...[...topics].sort((a, b) => (scores?.find((s) => s.id === b.id)?.score ?? 0) - (scores?.find((s) => s.id === a.id)?.score ?? 0)).map((t): [string, string] => { const s = scores?.find((x) => x.id === t.id)?.score; return [t.id, `${t.label || "Topic"}${s !== undefined ? ` (${Math.round(s * 100)}% alike)` : ""}`]; }), ["new", "A new topic…"]]} onChange={setTopic} /></Field>
      {topic === "new" && <Field label="Name of the new topic" hint="Connect it to an answer on the flow page afterwards."><Text value={label} onChange={setLabel} autoFocus /></Field>}
    </Dialog>
  );
}

interface Report { node: string; topics: { id: string; label: string; phrases: number }[]; phrases: number; tested: number; right: number; unsure: number; wrong: number; mixed: number[][]; problems: { text: string; topic: number; got: number | null; score: number; own: number }[]; twice: { text: string; topics: [number, number] }[]; thin: number[] }

function Topics({ doc }: { doc: Bot }) {
  const [list, reload, error] = useLoad<Report[]>(() => bot.settled(() => get(`/api/bots/${doc.id}/understanding`)), [doc.id]);
  if (error) return <p class="err">{error}</p>;
  if (!list) return <p class="dim">Trying every example phrase against all the others…</p>;
  return (
    <>
      <p class="dim">Each example phrase is taken out and asked, as if the bot had never seen it. What goes wrong here goes wrong with visitors too.</p>
      {!can.value.meaning && <p class="note small">Only words are compared. With the “Meaning” model, other wordings and other languages match too. {isOwner.value && <a href="#/settings/voice">Get it under Voice and models</a>}</p>}
      <div class="row"><Button onClick={reload}>Try again</Button></div>
      {!list.length && <p class="empty">No step sorts messages into topics yet.</p>}
      {list.map((r) => <TopicReport key={r.node} doc={doc} r={r} />)}
    </>
  );
}

function TopicReport({ doc, r }: { doc: Bot; r: Report }) {
  const [text, setText] = useState("");
  const [answer, setAnswer] = useState<any>();
  const n = doc.nodes[r.node];
  const label = (i: number | null) => (i === null ? "nothing" : r.topics[i]?.label || "Topic");
  const pairs = useMemo(() => {
    const out: { a: number; b: number; n: number }[] = [];
    r.mixed.forEach((row, a) => row.forEach((k, b) => { if (k && b !== a && b < r.topics.length) out.push({ a, b, n: k }); }));
    return out.sort((x, y) => y.n - x.n);
  }, [r]);
  useEffect(() => {
    if (!text.trim()) return setAnswer(undefined);
    const timer = setTimeout(async () => setAnswer(await attempt(post(`/api/bots/${doc.id}/understanding`, { node: r.node, text }))), 300);
    return () => clearTimeout(timer);
  }, [text]);
  const open = () => { selected.value = [r.node]; go(`/bot/${doc.id}/flow`); };
  return (
    <section class="part stack">
      <div class="row wrap"><h2 class="grow">{n?.title || "Topics"}</h2><Button onClick={open}>Open the step</Button></div>
      <p><b>{r.tested ? Math.round((r.right / r.tested) * 100) : 0}%</b> of {count(r.tested, "phrase")} find their topic. {r.wrong > 0 && `${r.wrong} go to a wrong one. `}{r.unsure > 0 && `${r.unsure} match nothing well enough.`}</p>
      <div class="searchbox"><Search size={16} /><Text value={text} onChange={setText} placeholder="Try a sentence" aria-label="Try a sentence" /></div>
      {answer && <div class="stack tight">{answer.topics.slice(0, 4).map((t: any) => <div class="barrow" key={t.id}><span class="clip">{t.label || "Topic"}</span><span class="track"><i class={t.score >= answer.threshold ? "" : "faint"} style={`width:${t.score * 100}%`} /></span><span class="num">{Math.round(t.score * 100)}%</span></div>)}<p class="dim small">Understood as {languageName(answer.lang)}. {answer.topics[0]?.score >= answer.threshold ? `Goes to “${answer.topics[0].label}”.` : `Nothing reaches ${Math.round(answer.threshold * 100)}%, so it takes the “Anything else” path.`}</p></div>}
      {pairs.length > 0 && <Field label="Mixed up"><ul class="plain">{pairs.slice(0, 8).map((p) => <li key={`${p.a}-${p.b}`}><b>{label(p.a)}</b> is taken for <b>{label(p.b)}</b> {p.n > 1 ? `${p.n} times` : "once"}. Give both more examples that differ, or join them.</li>)}</ul></Field>}
      {r.twice.length > 0 && <Field label="The same phrase under two topics"><ul class="plain">{r.twice.map((x) => <li key={x.text}><span dir="auto">“{x.text}”</span> under {label(x.topics[0])} and {label(x.topics[1])}</li>)}</ul></Field>}
      {r.thin.length > 0 && <p class="dim">Fewer than five examples: {r.thin.map(label).join(", ")}. More examples help more than anything else.</p>}
      {r.problems.length > 0 && <details><summary class="dim">{count(r.problems.length, "phrase")} that went wrong</summary><table class="values" style="margin-top:8px"><thead><tr><th>Phrase</th><th>Belongs to</th><th>Went to</th><th class="num">Fit</th></tr></thead><tbody>{r.problems.slice(0, 200).map((p, i) => <tr key={i}><td dir="auto">{p.text}</td><td>{label(p.topic)}</td><td>{label(p.got)}</td><td class="num">{Math.round(p.score * 100)}%</td></tr>)}</tbody></table></details>}
    </section>
  );
}
