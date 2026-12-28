import "../lib/blank";
import { render } from "preact";
import { useEffect, useMemo, useState } from "preact/hooks";
import "../theme.css";
import { Chat, type Mode } from "../chat/Chat";
import { ServerBackend, type ChatEvent } from "../chat/session";
import { Button, Select } from "../lib/ui";
import "./tester.css";

const id = decodeURIComponent(location.pathname.split("/").pop() ?? "");

/** A small page for trying a bot out before it goes live, on any device on the network. */
function Tester() {
  const [backend, setBackend] = useState<ServerBackend>();
  const [error, setError] = useState("");
  const [draft, setDraft] = useState(true);
  const [mode, setMode] = useState<Mode>("page");
  const [lang, setLang] = useState("");
  const [round, setRound] = useState(0);
  const [log, setLog] = useState<string[]>([]);
  const [vars, setVars] = useState<any>({});

  useEffect(() => {
    setBackend(undefined);
    setError("");
    ServerBackend.open("/", id, { draft, channel: "test" }).then((b) => { setBackend(b); document.title = `Test: ${b.config.name}`; if (!lang) setLang(b.config.defaultLanguage); }, (e) => setError(e.message));
  }, [draft, round]);
  const started = useMemo(() => Date.now(), [round, draft]);
  const hear = (e: ChatEvent) => {
    if (e.t === "clear") setLog([]);
    if (e.t === "vars") setVars(e.vars);
    const at = ((Date.now() - started) / 1000).toFixed(1).padStart(6);
    const line = e.t === "trace" ? `${e.node}  ${e.note}` : e.t === "heard" ? `heard  ${e.text || "nothing"}` : e.t === "say" ? `say    ${e.text}` : e.t === "error" ? `error  ${e.text}` : e.t === "mode" ? `mode   ${e.mode}` : "";
    if (line) setLog((l) => [...l.slice(-200), `${at}  ${line}`]);
  };
  const langs = backend?.config.languages ?? [];
  return (
    <div class="tester">
      <div class="view">{error ? <p class="empty err">{error}<br />{draft && <span class="dim">Drafts can only be tested when you are signed in to the studio in this browser.</span>}</p> : backend && lang && <Chat key={`${round}${mode}${lang}${draft}`} backend={backend} mode={mode} lang={lang} base="/" onEvent={hear} />}</div>
      <aside>
        <h1>Test page</h1>
        <label class="field"><span class="label">Version</span><Select value={draft ? "draft" : "live"} options={[["draft", "What is in the editor"], ["live", "What visitors see"]]} onChange={(v) => setDraft(v === "draft")} /></label>
        <label class="field"><span class="label">Shown as</span><Select value={mode} options={[["page", "Page"], ["widget", "Chat button"], ["kiosk", "Kiosk"]]} onChange={(v) => setMode(v as Mode)} /></label>
        {langs.length > 1 && <label class="field"><span class="label">Language</span><Select value={lang} options={langs.map((l): [string, string] => [l.code, l.native])} onChange={setLang} /></label>}
        <Button onClick={() => setRound(round + 1)}>Start again</Button>
        <p class="dim small">{langs.map((l) => `${l.native}: ${l.listen ? "listens" : "no listening"}, ${l.speak ? "speaks" : "no voice"}`).join("\n")}</p>
        <h2>Remembered</h2>
        <pre class="code">{JSON.stringify(vars.vars ?? {}, null, 1)}</pre>
        <h2>What happened</h2>
        <pre class="code log">{log.join("\n") || "Nothing yet."}</pre>
      </aside>
    </div>
  );
}

render(<Tester />, document.getElementById("app")!);
