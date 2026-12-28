import { Bug, ExternalLink, FlaskConical, Play, RotateCcw, SkipForward, X, Zap } from "lucide-preact";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import { Chat } from "../chat/Chat";
import { ServerBackend, type ChatEvent } from "../chat/session";
import { bot } from "../lib/doc";
import type { Bot, Test, TestStep } from "../lib/types";
import { Button, IconButton, menuUnder, Text, toast, uid } from "../lib/ui";
import { parse } from "./BotPanel";
import { Decide, type Asks } from "./Decide";
import { flowOf, KINDS } from "./nodes";
import { follow, Steps } from "./Passing";
import { editing, flow, held, known, lit, passed, selected, stops } from "./state";

interface Trace { node: string; note: string }
let queue: Trace[] = [];
let timer = 0;

/** Lights the steps up one after another, however fast the bot went through them. */
function walk(t: Trace) {
  queue.push(t);
  if (timer) return;
  const next = () => {
    const step = queue.shift();
    timer = step ? window.setTimeout(next, 260) : 0;
    if (step) lit.value = { node: step.node, from: lit.value.node, at: Date.now(), notes: [...lit.value.notes.slice(-200), step] };
  };
  next();
}

export function clearTrace() {
  passed.value = [];
  queue = [];
  lit.value = { node: "", from: "", at: 0, notes: [] };
}

const show = (doc: Bot, id: string) => { const n = doc.nodes[id]; if (!n) return; flow.value = flowOf(n); selected.value = [id]; };

/** A conversation with the draft, beside the canvas, or with one agent alone. */
export function TestPanel({ doc, onClose, agent }: { doc: Bot; onClose: () => void; agent?: string }) {
  const [backend, setBackend] = useState<ServerBackend>();
  const [error, setError] = useState("");
  const [vars, setVars] = useState<any>({});
  const [round, setRound] = useState(0);
  const [view, setView] = useState<"chat" | "steps" | "values">("chat");
  const [stepping, setStepping] = useState(false);
  /** Values the author has changed while the bot is stopped; they go along when it moves on. */
  const [changed, setChanged] = useState<Record<string, unknown>>({});
  const [lines, setLines] = useState<{ node: string; text: string; bad?: boolean }[]>([]);
  const [asks, setAsks] = useState<Asks | null>(null);
  // What the model said, for tests that should run without one.
  const spoken = useRef<unknown[]>([]);
  // What was said, for turning the conversation into a test.
  const story = useRef<TestStep[]>([{ say: "", expect: [] }]);
  const turned = useRef(false);
  const written = useRef(doc.languages.join());
  const count = useRef(0);

  useEffect(() => {
    let gone = false;
    // Someone who changes the languages may not be done.
    const same = written.current === doc.languages.join();
    written.current = doc.languages.join();
    story.current = [{ say: "", expect: [] }];
    setAsks(null);
    const wait = setTimeout(() => bot.settled(() => ServerBackend.open("/", doc.id, { draft: true, channel: "test", agent }))
      .then((b) => { if (!gone) { count.current++; setBackend(b); setError(""); } }, (e) => { if (!gone) setError(e.message); }), same ? 0 : 350);
    return () => { gone = true; clearTimeout(wait); };
  }, [doc.id, doc.languages.join(), round, agent]);
  useEffect(() => () => { clearTrace(); held.value = ""; }, []);
  // What is typed next goes to the bot, not to the button that opened the panel or to the canvas.
  const panel = useRef<HTMLElement>(null);
  const box = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => panel.current?.focus({ preventScroll: true }), []);
  useEffect(() => {
    if (backend && !document.activeElement?.matches("input, textarea, select")) box.current?.querySelector("textarea")?.focus({ preventScroll: true });
  }, [backend]);

  const debug = (s = stepping) => backend?.send({ t: "debug", stops: stops.peek(), stepping: s });
  useEffect(() => { debug(); }, [stops.value, stepping, backend]);
  const hear = (e: ChatEvent) => {
    follow(e);
    if (e.t === "work" && e.what === "model") spoken.current.push(e.detail ? { text: e.result ?? "", calls: e.detail } : e.result ?? "");
    if (e.t === "asks") setAsks(e.asks);
    if (e.t === "trace") walk(e);
    if (e.t === "vars") {
      setVars(e.vars);
      known.value = { ...e.vars.vars, last: e.vars.last, lang: e.vars.lang };
      held.value = e.held ?? "";
      // The values come up while the bot is stopped, and the chat again when it's the visitor's turn.
      if (e.held) { setView("values"); turned.current = true; }
      else if (turned.current) { setView("chat"); turned.current = false; }
    }
    if (e.t === "log") setLines((l) => [...l.slice(-300), e]);
    if (e.t === "error") setLines((l) => [...l.slice(-300), { node: "", text: e.text, bad: true }]);
    if (e.t === "miss") walk({ node: e.node, note: `not understood: “${e.text}”${e.best ? `, closest ${e.best} (${Math.round(e.score * 100)}%)` : ""}` });
    if (e.t === "goal") walk({ node: "", note: `counted: ${e.name}` });
    if (e.t === "clear") { clearTrace(); setLines([]); setAsks(null); spoken.current = []; story.current = [{ say: "", expect: [] }]; debug(); }
    if (e.t === "user") story.current.push({ say: e.text, expect: [] });
    if (e.t === "message" && e.text) story.current.at(-1)?.expect?.push({ kind: "says", value: e.text.split("\n")[0].slice(0, 160) });
  };
  const onward = () => { held.value = ""; backend?.send({ t: "go", sets: changed }); setChanged({}); };
  const keep = () => {
    const steps = story.current.filter((s, i) => i === 0 || s.say);
    if (steps.length < 2) return toast("Talk to the bot first. The conversation then becomes the test.");
    const id = `t${uid()}`;
    // Tools that ask others get the same answers again, as far as they were seen here.
    const replies: Record<string, unknown> = spoken.current.length ? { model: spoken.current } : {};
    const test: Test = { name: `“${steps[1].say!.slice(0, 40)}”`, lang: vars.lang === doc.defaultLanguage ? "" : vars.lang, steps, ...(agent ? { agent } : {}), ...(spoken.current.length ? { replies } : {}) };
    bot.change({ path: ["tests", id], value: test });
    toast("Saved under Tests. Take out what may change, such as dates.");
  };
  const events = Object.values(doc.nodes).filter((n) => n.type === "start" && n.data?.on === "event" && n.data?.event).map((n) => n.data.event as string);
  const config = backend && { ...backend.config, look: { ...backend.config.look, ...doc.look }, name: doc.name };
  const values = Object.entries({ ...vars.vars }).filter(([k]) => !k.startsWith("#"));
  const at = held.value && doc.nodes[held.value];
  return (
    <aside class="side test" aria-label="Test" ref={panel} tabIndex={-1}>
      <header>
        <div class="tabs small grow" role="tablist">
          {([["chat", "Chat"], ["steps", "Steps"], ["values", "Values"]] as const).map(([id, name]) => <button key={id} type="button" role="tab" aria-selected={view === id} class={view === id ? "on" : ""} onClick={() => setView(id)}>{name}</button>)}
        </div>
        <IconButton kind="bare" on={stepping} label={stepping ? "Stop going step by step" : "Go step by step"} onClick={() => { setStepping(!stepping); if (stepping && at) onward(); }}><Bug size={15} /></IconButton>
        <IconButton kind="bare" label="Save as a test" onClick={keep}><FlaskConical size={15} /></IconButton>
        {events.length > 0 && <IconButton kind="bare" label="Send an event" onClick={(e) => menuUnder(e.currentTarget, events.map((name) => ({ label: name, run: () => backend?.send({ t: "event", name, data: {} }) })))}><Zap size={15} /></IconButton>}
        <IconButton kind="bare" label="Start again" onClick={() => { clearTrace(); held.value = ""; setRound(round + 1); }}><RotateCcw size={15} /></IconButton>
        {!agent && <a class="btn icon bare" href={`/test/${doc.id}`} target="_blank" title="Open the test page in its own tab" aria-label="Open the test page in its own tab"><ExternalLink size={15} /></a>}
        <IconButton kind="bare" label="Close the test" onClick={onClose}><X size={16} /></IconButton>
      </header>
      {at && (
        <div class="heldbar" key="held">
          <span class="grow clip">Stopped before <button type="button" class="linkish" onClick={() => show(doc, at.id)}>{at.title || KINDS[at.type].name}</button></span>
          <Button onClick={() => { setStepping(true); debug(true); onward(); }}><SkipForward size={14} />Next step</Button>
          <Button kind="go" onClick={() => { setStepping(false); debug(false); onward(); }}><Play size={14} />Go on</Button>
        </div>
      )}
      {asks && backend && view === "chat" && <div class="askbox"><Decide key={JSON.stringify(asks)} id={backend.id} asks={asks} onDone={() => setAsks(null)} /></div>}
      <div class="chatbox" key="chat" ref={box} hidden={view !== "chat"}>
        {error ? <p class="empty err">{error}</p> : backend && <Chat key={count.current} backend={backend} config={config} mode="panel" base="/" lang={editing.peek()} onEvent={hear} />}
      </div>
      {view === "steps" && (
        <div class="body">
          {!passed.value.length && <p class="dim">Say something in the chat. {agent ? "What the agent thinks of doing, and every tool it uses, is listed here." : "Each step it passes through is listed here, with what went in and what came out. A stop on a step (the ⏸ button beside its name) holds the bot there."}</p>}
          <Steps doc={doc} steps={agent ? passed.value.filter((p) => p.node !== "start") : passed.value} />
          {lines.length > 0 && <><h3>Written by code steps, and errors</h3><pre class="code log">{lines.map((l, i) => <div key={i} class={l.bad ? "err" : ""}>{l.text}</div>)}</pre></>}
        </div>
      )}
      {view === "values" && (
        <div class="body">
          <p class="dim small">{at ? "Values you change here are used when the bot goes on." : "What the bot knows about this conversation."}</p>
          <table class="values"><tbody>
            <tr><th>last</th><td>{vars.last}</td></tr><tr><th>lang</th><td>{vars.lang}</td></tr>
            {values.map(([k, v]) => <tr key={k}><th>{k}</th><td>{at ? <Edit value={k in changed ? changed[k] : v} onSet={(x) => setChanged({ ...changed, [k]: x })} /> : typeof v === "string" ? v : <pre>{JSON.stringify(v, null, 1)}</pre>}</td></tr>)}
          </tbody></table>
        </div>
      )}
    </aside>
  );
}

/** A value that can be changed while the bot is stopped. */
function Edit({ value, onSet }: { value: unknown; onSet: (v: unknown) => void }) {
  const text = typeof value === "string" ? value : JSON.stringify(value);
  const [wrong, setWrong] = useState(false);
  const type = (now: string) => {
    if (typeof value !== "object" || !value) return onSet(parse(now));
    try {
      onSet(JSON.parse(now));
      setWrong(false);
    } catch {
      setWrong(true);
    }
  };
  return <Text value={text} onChange={type} wrong={wrong} aria-label="Value" />;
}
