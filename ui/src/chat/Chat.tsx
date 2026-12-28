import { type ReadonlySignal, useSignal, useSignalEffect } from "@preact/signals";
import { Download, Languages, Mic, Paperclip, RotateCcw, SendHorizontal, Square, Volume2, VolumeX, X } from "lucide-preact";
import type { CSSProperties } from "preact";
import { useEffect, useMemo, useRef } from "preact/hooks";
import type { Message, Waiting } from "../lib/types";
import { Ask } from "./Ask";
import { audioContext, Ear, Player, SystemPlayer } from "./audio";
import { Avatar, type Mood } from "./avatar";
import { plain, Said } from "./said";
import type { Backend, ChatEvent, Config } from "./session";
import "./chat.css";

export type Mode = "page" | "widget" | "kiosk" | "panel";

interface Props {
  backend: Backend;
  /** Overrides what the backend says, for previews of unsaved changes. */
  config?: Config;
  mode: Mode;
  lang?: string;
  /** Where recorder.js is served from. */
  base?: string;
  onEvent?: (e: ChatEvent) => void;
  onClose?: () => void;
  /** Changing this starts the conversation again. */
  restart?: number;
  /** Something the page around it says for the visitor. */
  say?: ReadonlySignal<{ text: string; n: number }>;
}

/** What a colour becomes behind a text, and the colour of the text: dark on light colours, and white on the
 * others, which are deepened as far as white needs it to be read. */
function behindText(color: string): [string, string] {
  const parts = (/^#(..)(..)(..)/.exec(color) ?? []).slice(1).map((x) => parseInt(x, 16));
  if (!parts.length) return [color, "#fff"];
  const light = (by: number) => { const [r, g, b] = parts.map((x) => { const v = (x * by) / 255; return v <= 0.04 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; }); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
  if (light(1) >= 0.4) return [color, "#0d1117"];
  let by = 1;
  while (light(by) > 0.18) by -= 0.02;
  return [`rgb(${parts.map((x) => Math.round(x * by)).join(" ")})`, "#fff"];
}

const NOTHING: Waiting = { expect: "text", choices: [] };

/** Turns "pt-BR" or "zh-TW" into a language this bot has. */
export function known(c: Config, wanted: readonly string[]): string | undefined {
  const codes = c.languages.map((l) => l.code);
  const same: Record<string, string> = { no: "nb", iw: "he", in: "id", ji: "yi", tl: "fil", "zh-tw": "zh-Hant", "zh-hk": "zh-Hant", "zh-mo": "zh-Hant" };
  for (const w of wanted.map((x) => x.toLowerCase().replace("_", "-"))) {
    const tries = [w, same[w], ...w.split("-").map((_, i, all) => all.slice(0, all.length - 1 - i).join("-")), same[w.split("-")[0]]];
    const hit = tries.map((t) => t && codes.find((x) => x.toLowerCase() === t.toLowerCase())).find(Boolean);
    if (hit) return hit;
  }
}

export function Chat({ backend, config, mode, lang: first, base = "./", onEvent, onClose, restart, say: told }: Props) {
  const c = config ?? backend.config;
  const look = c.look;
  const messages = useSignal<Message[]>([]);
  const wait = useSignal<Waiting>(NOTHING);
  const busy = useSignal(false);
  const talk = useSignal<"bot" | "human" | "ended">("bot");
  const code = useSignal(known(c, first ? [first] : mode === "panel" || mode === "kiosk" ? [] : navigator.languages) ?? c.defaultLanguage);
  const notice = useSignal("");
  const lost = useSignal(false);
  const sound = useSignal(look.speak || mode === "kiosk");
  const chose = useRef(false);
  const awake = useSignal(mode !== "kiosk");
  const draft = useSignal("");
  const log = useRef<HTMLDivElement>(null);
  const picker = useRef<HTMLInputElement>(null);
  const handsFree = mode === "kiosk" && c.kiosk.handsFree;
  const lang = () => c.languages.find((l) => l.code === code.value) ?? c.languages[0];
  const s = (key: string) => lang()?.strings[key] ?? key;

  const player = useMemo(
    () => backend.speak
      ? new Player((text) => backend.speak!(text, code.peek()), (e) => { notice.value = e.message; sound.value = false; })
      : new SystemPlayer(() => code.peek()),
    [backend],
  );
  const ear = useMemo(
    () => new Ear((wav) => { busy.value = true; backend.hear?.(wav); }, () => { notice.value = lang().strings.didntHear; }, base),
    [backend],
  );

  const begin = async (resume = false) => {
    backend.leave();
    player.stop();
    messages.value = [];
    wait.value = NOTHING;
    talk.value = "bot";
    notice.value = "";
    busy.value = true;
    try {
      await backend.start(code.peek(), receive, resume);
    } catch (e) {
      busy.value = false;
      notice.value = (e as Error).message;
    }
  };

  const receive = (e: ChatEvent) => {
    onEvent?.(e);
    switch (e.t) {
      case "clear": messages.value = []; break;
      case "hello":
        // After a dropped connection: show what was said meanwhile.
        messages.value = e.history.map((m) => ({ ...m }));
        e.status.forEach((x) => { if (x.t !== "message") receive(x); });
        busy.value = false;
        break;
      case "lost": lost.value = true; break;
      case "back": lost.value = false; break;
      case "user":
        messages.value = [...messages.value, { id: e.id, role: "user", text: e.text, image: e.image }];
        wait.value = NOTHING;
        notice.value = "";
        busy.value = talk.peek() !== "human";
        break;
      case "delta": {
        const last = messages.value.at(-1);
        messages.value = last?.id === e.id
          ? [...messages.value.slice(0, -1), { ...last, text: last.text + e.text }]
          : [...messages.value, { id: e.id, role: "bot", text: e.text, live: true }];
        break;
      }
      case "message": {
        const { t: _, ...m } = e as Message & { t: string };
        messages.value = messages.value.some((x) => x.id === e.id && x.live) ? messages.value.map((x) => (x.id === e.id ? m : x)) : [...messages.value, m];
        break;
      }
      case "say": if (sound.peek() && awake.peek() && lang().speak) player.say(e.text); break;
      case "typing": busy.value = true; break;
      case "wait": wait.value = { ...e, choices: e.choices ?? [] }; break;
      case "mode": talk.value = e.mode; break;
      case "lang": code.value = e.lang; break;
      case "heard": if (!e.text) { busy.value = false; notice.value = s("didntHear"); } break;
      case "error": notice.value = e.text; busy.value = false; break;
      case "idle": busy.value = false; break;
    }
  };

  useEffect(() => {
    if (awake.peek()) begin(mode === "page" || mode === "widget");
    return () => { player.stop(); ear.stop(); backend.close(); };
  }, [backend, restart]);

  // Typing, speaking and listening aren't silence, which some bots do something about.
  const typed = useRef(0);
  useSignalEffect(() => { if (draft.value) typed.current = Date.now(); });
  useEffect(() => {
    const timer = setInterval(() => {
      if (player.speaking.peek() || ear.state.peek() === "hearing" || Date.now() - typed.current < 2500) backend.here();
    }, 2000);
    return () => clearInterval(timer);
  }, [backend]);

  // Stay at the newest message unless the visitor has scrolled up to read.
  const reading = useRef(false);
  const top = useRef(0);
  const latest = () => { const el = log.current; if (el && !reading.current) el.scrollTop = el.scrollHeight; };
  useSignalEffect(() => { if (messages.value.at(-1)?.role === "user") reading.current = false; });
  useEffect(() => {
    const grown = new MutationObserver(latest);
    grown.observe(log.current!, { childList: true, subtree: true, characterData: true });
    return () => grown.disconnect();
  }, []);

  const hush = () => {
    if (player.speaking.peek() || busy.peek()) backend.send({ t: "stop" });
    player.stop();
  };
  const say = (text: string) => {
    if (!text.trim()) return;
    audioContext();
    hush();
    draft.value = "";
    backend.send({ t: "text", text: text.trim() });
  };
  const choose = (id: string) => {
    audioContext();
    hush();
    backend.send({ t: "choice", id });
  };
  const attach = async (files: FileList | null | undefined) => {
    const file = files?.[0];
    if (!file) return;
    hush();
    notice.value = "";
    busy.value = true;
    await backend.upload(file).catch((e) => { busy.value = false; notice.value = (e as Error).message; });
  };
  const place = () => navigator.geolocation.getCurrentPosition(
    (p) => {
      messages.value = [...messages.value, { id: `p${Date.now()}`, role: "user", text: "📍" }];
      wait.value = NOTHING;
      busy.value = true;
      backend.send({ t: "place", lat: p.coords.latitude, lon: p.coords.longitude });
    },
    (e) => { notice.value = e.message; },
    { timeout: 15_000 },
  );
  const rate = (id: string, up: boolean) => {
    messages.value = messages.value.map((m) => (m.id === id ? { ...m, rating: up ? 1 : -1 } : m));
    backend.send({ t: "rate", id, up });
  };
  const keep = () => {
    const who = (m: Message) => (m.role === "user" ? "" : m.role === "operator" ? "★ " : `${title}: `);
    const text = messages.value.map((m) => `${m.role === "user" ? "> " : who(m)}${m.role === "user" ? plain(m.text, code.value) : m.text}${(m.links ?? []).map((l) => `\n${l.label}: ${l.url}`).join("")}`).join("\n\n");
    const url = URL.createObjectURL(new Blob([`${title}\n${new Date().toLocaleString()}\n\n${text}\n`], { type: "text/plain" }));
    const a = Object.assign(document.createElement("a"), { href: url, download: `${c.id}.txt` });
    document.body.append(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 60_000);
  };
  const listen = async () => {
    if (ear.state.value !== "off") return ear.finish();
    hush();
    notice.value = "";
    // Who speaks is spoken to, unless they have chosen otherwise.
    if (!chose.current) sound.value = true;
    try {
      await ear.start(handsFree);
    } catch {
      notice.value = s("micBlocked");
    }
  };
  const speakIn = (to: string) => {
    player.stop();
    backend.send({ t: "lang", lang: to });
  };

  // Told by the page around the chat, once the bot has finished its greeting.
  const heardOf = useRef(0);
  useSignalEffect(() => {
    const next = told?.value;
    if (next && next.n > heardOf.current && !busy.value && messages.value.length) { heardOf.current = next.n; say(next.text); }
  });

  // Kiosks go back to the start screen when a visitor walks away.
  useEffect(() => {
    if (mode !== "kiosk") return;
    let timer = 0;
    const rest = () => {
      clearTimeout(timer);
      timer = window.setTimeout(() => {
        if (player.speaking.peek() || ear.state.peek() === "hearing" || talk.peek() === "human") return rest();
        awake.value = false;
        player.stop();
        ear.stop();
        backend.leave();
        backend.close();
        code.value = c.defaultLanguage;
        messages.value = [];
      }, Math.max(15, c.kiosk.idleSeconds) * 1000);
    };
    const events = ["pointerdown", "keydown"] as const;
    events.forEach((e) => addEventListener(e, rest));
    const off = [player.speaking.subscribe(rest), ear.state.subscribe(rest)];
    rest();
    return () => { clearTimeout(timer); events.forEach((e) => removeEventListener(e, rest)); off.forEach((f) => f()); };
  }, [backend]);

  // Hands-free: the microphone rests while the bot speaks, so it doesn't answer itself.
  useSignalEffect(() => {
    if (!handsFree || !awake.value || !lang().listen) return;
    const quiet = !player.busy.value && !busy.value;
    if (quiet && ear.state.peek() === "off") ear.start(true).catch(() => { notice.value = s("micBlocked"); });
    else if (!quiet && ear.state.peek() !== "off") ear.stop();
  });

  const wake = () => {
    audioContext();
    awake.value = true;
    begin();
  };

  const expect = wait.value.expect;
  const canListen = lang().listen && !!backend.hear && Ear.available();
  const hearing = ear.state.value !== "off";
  const mood: Mood = hearing ? "listening" : player.speaking.value ? "speaking" : busy.value ? "thinking" : "idle";
  const pick = (t: Record<string, string> | undefined) => t?.[code.value] || t?.[c.defaultLanguage] || Object.values(t ?? {}).find(Boolean) || "";
  const title = pick(look.title) || c.name;
  const staged = mode === "kiosk" || (look.stage && mode !== "panel");
  const typing = !(mode === "kiosk" && c.kiosk.hideTyping);
  const ground = look.background?.startsWith("asset:") ? backend.media(look.background) : "";
  const [fill, ink] = behindText(look.accent || "#2f81f7");
  const style = { "--accent": look.accent || "#2f81f7", "--fill": fill, "--on-accent": ink, "--scale": mode === "kiosk" ? c.kiosk.textScale || 1 : 1, ...(ground ? { "--ground": `url("${ground}")` } : {}) } as CSSProperties;

  return (
    <div class={`chat ${mode} ${look.theme === "light" ? "light" : ""} ${staged ? "staged" : ""} ${look.corners === "square" ? "square" : ""} ${ground ? "ground" : ""}`} style={style} lang={code.value} dir={lang().rtl ? "rtl" : "ltr"}>
      <header>
        {!staged && <div class="face-box"><Avatar look={look} mood={mood} level={player.level} media={(r) => backend.media(r)} /></div>}
        <div class="grow">
          <div class="title clip" {...(mode === "panel" ? {} : { role: "heading", "aria-level": 1 })}>{title}</div>
          <div class="sub clip">{pick(look.subtitle)}</div>
        </div>
        {c.languages.length > 1 && (
          <label class="lang" title={s("language")}>
            <Languages size={16} aria-hidden="true" />
            <select aria-label={s("language")} value={code.value} onChange={(e) => speakIn(e.currentTarget.value)}>
              {c.languages.map((l) => <option key={l.code} value={l.code}>{l.native}</option>)}
            </select>
          </label>
        )}
        {lang().speak && (
          <button type="button" class="tool" aria-pressed={sound.value} aria-label={s(sound.value ? "mute" : "unmute")} title={s(sound.value ? "mute" : "unmute")}
            onClick={() => { audioContext(); chose.current = true; sound.value = !sound.value; if (!sound.value) player.stop(); }}>
            {sound.value ? <Volume2 size={18} /> : <VolumeX size={18} />}
          </button>
        )}
        {look.transcript && mode !== "kiosk" && mode !== "panel" && messages.value.length > 1 && <button type="button" class="tool" aria-label={s("saveChat")} title={s("saveChat")} onClick={keep}><Download size={17} /></button>}
        {mode !== "panel" && <button type="button" class="tool" aria-label={s("restart")} title={s("restart")} onClick={() => begin()}><RotateCcw size={17} /></button>}
        {onClose && <button type="button" class="tool" aria-label={s("close")} title={s("close")} onClick={onClose}><X size={18} /></button>}
      </header>

      {staged && <div class="stage"><Avatar look={look} mood={mood} level={player.level} media={(r) => backend.media(r)} large /></div>}

      <div class="log" ref={log} role="log" aria-live="polite" onLoadCapture={latest}
        onScroll={(e) => {
          const el = e.currentTarget;
          // Only going up is reading. New messages below don't move anything.
          reading.current = el.scrollHeight - el.scrollTop - el.clientHeight > 40 && (reading.current || el.scrollTop < top.current - 1);
          top.current = el.scrollTop;
        }}>
        {messages.value.map((m) => <Said key={m.id} m={m} lang={code.value} kiosk={mode === "kiosk"} sources={look.showSources !== false} feedback={!!look.feedback && backend.rates} s={s} media={(r) => backend.media(r)} onRate={rate} />)}
        {busy.value && !messages.value.at(-1)?.live && <div class="msg bot wait" aria-label={s("thinking")}><i /><i /><i /></div>}
        {!busy.value && talk.value === "bot" && <Ask wait={wait.value} lang={code.value} s={s} media={(r) => backend.media(r)} onChoose={choose} onSay={say} onFile={() => picker.current?.click()} onPlace={place} />}
        {talk.value === "ended" && !busy.value && !!messages.value.length && (
          <div class="over"><span>{s("ended")}</span><button type="button" onClick={() => begin()}>{s("restart")}</button></div>
        )}
      </div>

      {(notice.value || lost.value) && <div class="notice" role="status">{lost.value ? s("offline") : notice.value}</div>}

      <footer>
        {typing && (
          <form onSubmit={(e) => { e.preventDefault(); say(draft.value); }}>
            {expect === "file" && <button type="button" class="send clear" aria-label={s("attach")} title={s("attach")} onClick={() => picker.current?.click()}><Paperclip size={17} /></button>}
            {["number", "phone", "email", "url"].includes(expect)
              ? <input value={draft.value} onInput={(e) => { draft.value = e.currentTarget.value; }} placeholder={s("placeholder")} aria-label={s("placeholder")} dir="auto"
                inputMode={expect === "number" ? "decimal" : expect === "phone" ? "tel" : expect === "email" ? "email" : "url"} autocomplete={expect === "phone" ? "tel" : expect === "email" ? "email" : "off"} maxLength={400} />
              : <textarea rows={1} value={draft.value} onInput={(e) => { draft.value = e.currentTarget.value; }} placeholder={s("placeholder")} aria-label={s("placeholder")} dir="auto" maxLength={4000}
                onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey && !e.isComposing) { e.preventDefault(); say(draft.value); } }}
                onPaste={(e) => { if (expect === "file" && e.clipboardData?.files.length) { e.preventDefault(); attach(e.clipboardData.files); } }} />}
            <button type="submit" class="send" aria-label={s("send")} title={s("send")} disabled={!draft.value.trim()}><SendHorizontal size={18} class="flip" /></button>
          </form>
        )}
        <input ref={picker} type="file" hidden accept={wait.value.accept === "any" ? undefined : "image/*"} onChange={(e) => { attach(e.currentTarget.files); e.currentTarget.value = ""; }} />
        {canListen && (
          <button type="button" class={`mic ${ear.state.value}`} onClick={listen} aria-pressed={hearing} aria-label={hearing ? s("listening") : s("tapToTalk")} style={{ "--level": ear.level.value } as CSSProperties}>
            {hearing ? <Square size={18} fill="currentColor" /> : <Mic size={mode === "kiosk" ? 30 : 18} />}
            {mode === "kiosk" && <span>{hearing ? s("listening") : s("tapToTalk")}</span>}
          </button>
        )}
      </footer>

      {!awake.value && (
        <button type="button" class="attract" onClick={wake}>
          <div class="stage"><Avatar look={look} mood="idle" level={player.level} media={(r) => backend.media(r)} large /></div>
          <span class="title">{title}</span>
          {c.languages.slice(0, 8).map((l) => <span key={l.code} lang={l.code} dir="auto">{l.strings.touchToStart}</span>)}
        </button>
      )}
    </div>
  );
}
