import type { Deed, Href, Kiosk, Look, Source, Waiting } from "../lib/types";
import { Line } from "../lib/net";

export interface ChatLanguage { code: string; native: string; name?: string; rtl: boolean; strings: Record<string, string>; listen: boolean; speak: boolean; translated?: boolean }
export interface Config {
  id: string; name: string; description: string; defaultLanguage: string; languages: ChatLanguage[]; look: Look; kiosk: Kiosk;
}

/** Everything a chat window can be told, from a server or from the engine in the page. */
export type ChatEvent =
  | { t: "hello"; history: any[]; status: any[] }
  | { t: "clear" } | { t: "idle" } | { t: "typing" } | { t: "lost" } | { t: "back" }
  | { t: "user"; id: string; text: string; image?: string }
  | { t: "message"; id: string; role: string; text: string; lang?: string; image?: string; alt?: string; links?: Href[]; sources?: Source[]; answer?: boolean }
  | { t: "delta"; id: string; text: string }
  | { t: "say"; id: string; text: string }
  | { t: "heard"; text: string }
  | ({ t: "wait" } & Waiting)
  | { t: "mode"; mode: "bot" | "human" | "ended" }
  | { t: "lang"; lang: string }
  | { t: "error"; text: string }
  // For authors, while testing a draft.
  | { t: "trace"; node: string; note: string }
  | { t: "step"; node: string; from: string; port: string }
  | { t: "miss"; node: string; text: string; best: string; score: number }
  | { t: "goal"; name: string; data: unknown }
  | { t: "vars"; vars: any; held?: string }
  | { t: "log"; node: string; text: string }
  | { t: "data"; node: string; sent: unknown; got: unknown; ms: number; tries: number }
  | ({ t: "work" } & Deed)
  | { t: "set"; var: string; value: unknown }
  | { t: "failed"; node: string; why: string }
  | { t: "asks"; asks: any };

export type ToBot =
  | { t: "start" } | { t: "text"; text: string } | { t: "choice"; id: string } | { t: "lang"; lang: string } | { t: "place"; lat: number; lon: number } | { t: "stop" }
  | { t: "rate"; id: string; up: boolean } | { t: "debug"; stops: string[]; stepping: boolean } | { t: "go"; sets?: Record<string, unknown> } | { t: "event"; name: string; data?: unknown };

export interface Backend {
  config: Config;
  /** Opens a conversation, or goes on with the last one. Events arrive through `on`. */
  start(lang: string, on: (e: ChatEvent) => void, resume?: boolean): Promise<void>;
  send(m: ToBot): void;
  /** Sends a recording to be understood. */
  hear?(wav: ArrayBuffer): void;
  /** Turns a sentence into sound. */
  speak?(text: string, lang: string): Promise<ArrayBuffer>;
  /** Hands over a picture or document. */
  upload(file: File): Promise<void>;
  /** They are typing, speaking or listening, which isn't silence. */
  here(): void;
  /** They have gone, or want to begin anew. */
  leave(): void;
  /** Whether somebody can read what visitors think of an answer. */
  rates: boolean;
  media(ref: string): string;
  close(): void;
}

/** What this browser keeps about a visitor, on their own device. */
interface Kept { session?: string; at?: number; visitor?: string; contact?: unknown; messages?: unknown[]; state?: unknown }
const DAY = 86_400_000;
const shelf = {
  read(bot: string): Kept {
    try {
      return JSON.parse(localStorage.getItem(`openbot:${bot}`) ?? "{}");
    } catch {
      return {}; // Storage is switched off, or belongs to something else.
    }
  },
  write(bot: string, part: Kept) {
    try {
      localStorage.setItem(`openbot:${bot}`, JSON.stringify({ ...shelf.read(bot), ...part, at: Date.now() }));
    } catch { /* then nothing is kept */ }
  },
};
const recent = (k: Kept) => Date.now() - (k.at ?? 0) < DAY;

/** The address of a picture, sound, video or file that a message points to. */
const address = (ref: string, own: (id: string) => string, root: string) => {
  const rest = ref.replace(/^(asset|audio|video|file):/, "");
  return /^(https?:|data:|blob:)/.test(rest) ? rest : rest.startsWith("/") ? root + rest.slice(1) : own(rest);
};

/** Talks to an OpenBot server. */
export class ServerBackend implements Backend {
  readonly rates = true;
  private line?: Line;
  private session = "";
  get id() { return this.session; }
  /** What was said before the conversation began, or while the connection was gone. */
  private unsent: ToBot[] = [];
  private begun = false;

  constructor(public config: Config, private base: string, private opts: { draft?: boolean; channel: string; vars?: Record<string, unknown>; agent?: string }) {}

  static async open(base: string, bot: string, opts: { draft?: boolean; channel: string; vars?: Record<string, unknown>; agent?: string }) {
    const res = await fetch(`${base}api/v1/bots/${bot}${opts.draft ? "?draft=true" : ""}`);
    const body = await res.json().catch(() => ({ error: "The chat couldn't be loaded." }));
    if (!res.ok) throw new Error(body.error);
    return new ServerBackend(body, base, opts);
  }

  private get keeps() {
    return this.config.look.remember !== false && !this.opts.draft && ["page", "widget"].includes(this.opts.channel);
  }

  async start(lang: string, on: (e: ChatEvent) => void, resume = false) {
    this.close();
    this.begun = false;
    this.unsent = [];
    const kept = this.keeps ? shelf.read(this.config.id) : {};
    let first = true;
    if (resume && kept.session && recent(kept) && (await fetch(`${this.base}api/v1/sessions/${kept.session}`).then((r) => r.ok, () => false))) {
      this.session = kept.session;
      first = false;
    } else {
      const res = await fetch(`${this.base}api/v1/bots/${this.config.id}/sessions`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ lang, quiet: true, visitor: kept.visitor ?? "", ...this.opts }),
      });
      const body = await res.json();
      if (!res.ok) throw new Error(body.error);
      this.session = body.session;
      if (this.keeps) shelf.write(this.config.id, { session: body.session, visitor: body.visitor ?? kept.visitor });
    }
    let up = false;
    const line = new Line(`${this.base}api/v1/sessions/${this.session}/ws`, (m) => {
      if (m.t === "hello" && first) {
        first = false;
        line.send({ t: "start" });
      } else {
        on(m);
      }
      if (m.t === "hello") {
        this.begun = true;
        for (const waiting of this.unsent.splice(0)) this.send(waiting);
      }
    }, () => { if (up) on({ t: "back" }); up = true; });
    line.up.subscribe((is) => { if (!is && up) on({ t: "lost" }); });
    this.line = line;
  }

  send(m: ToBot) {
    const sent = this.begun && this.line?.send(m);
    if (!sent && !["start", "stop", "debug", "go"].includes(m.t)) this.unsent.push(m);
    if (this.keeps) shelf.write(this.config.id, {});
  }
  hear(wav: ArrayBuffer) {
    this.line?.send(wav);
  }
  here() {
    if (this.begun) this.line?.send({ t: "here" });
  }
  leave() {
    if (this.begun && !this.opts.draft) this.line?.send({ t: "leave" });
  }
  async upload(file: File) {
    const res = await fetch(`${this.base}api/v1/sessions/${this.session}/files?name=${encodeURIComponent(file.name)}`, { method: "POST", body: file });
    if (!res.ok) throw new Error((await res.json().catch(() => ({}))).error ?? "The file couldn't be sent.");
  }
  async speak(text: string, lang: string) {
    const res = await fetch(`${this.base}api/v1/sessions/${this.session}/speech`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ text, lang }),
    });
    if (!res.ok) throw new Error((await res.json()).error);
    return res.arrayBuffer();
  }
  media(ref: string) {
    return address(ref, (id) => `${this.base}api/v1/bots/${this.config.id}/media/${id}`, this.base);
  }
  close() {
    this.line?.close();
    this.line = undefined;
  }
}

/** Runs the whole bot inside the page, for websites without a server. */
export class PageBackend implements Backend {
  readonly rates = false;
  private queue = Promise.resolve();
  private on: (e: ChatEvent) => void = () => {};
  private timers = new Map<string, number>();
  private quiet = 0;
  private patience = 0;
  private said: unknown[] = [];

  private constructor(public config: Config, private engine: Wasm, private files: Record<string, string>, private vars: Record<string, unknown>) {}

  static async open(vars: Record<string, unknown> = {}) {
    const [bundle, engine] = await Promise.all([fetch("./bot.json").then((r) => r.json()), Wasm.load("./openbot.wasm")]);
    engine.ask({ op: "load", bundle });
    const b = bundle.bot;
    const voices = await systemVoices();
    const english = bundle.languages.find((p: any) => p.code === "en")?.strings ?? bundle.english ?? {};
    const languages: ChatLanguage[] = bundle.languages.filter((p: any) => b.languages.includes(p.code)).map((p: any) => ({
      code: p.code, native: p.native, name: p.name, rtl: !!p.rtl, strings: { ...english, ...p.strings }, listen: false, speak: !!voiceFor(voices, p.code),
    }));
    return new PageBackend({ id: b.id, name: b.name, description: b.description, defaultLanguage: b.defaultLanguage, languages, look: b.look, kiosk: b.kiosk }, engine, bundle.media ?? {}, vars);
  }

  private get keeps() {
    return this.config.look.remember !== false;
  }

  async start(lang: string, on: (e: ChatEvent) => void, resume = false) {
    this.close();
    this.on = (e) => {
      if (e.t === "user") this.said.push({ ...e, role: "user" });
      if (e.t === "message") this.said.push(e);
      if (e.t === "clear") this.said = [];
      on(e);
    };
    const kept = this.keeps ? shelf.read(this.config.id) : {};
    if (resume && kept.state && recent(kept)) {
      try {
        const { events } = this.engine.ask({ op: "restore", session: kept.state });
        this.said = kept.messages ?? [];
        on({ t: "hello", history: this.said, status: events });
        return;
      } catch { /* made by an earlier version of the site */ }
    }
    this.engine.ask({ op: "session", lang, seed: Math.floor(Math.random() * 2 ** 31) + 1, vars: { ...this.vars, contact: kept.contact ?? {}, channel: "page" } });
    this.send({ t: "start" });
  }

  send(m: ToBot) {
    if (["stop", "rate", "debug", "go"].includes(m.t)) return;
    this.queue = this.queue.then(() => this.run(m)).catch((e) => { this.on({ t: "error", text: String(e.message ?? e) }); this.on({ t: "idle" }); });
  }

  async upload(file: File) {
    if (file.size > 20 << 20) throw new Error("Send a file of up to 20 MB.");
    // It stays in this page: nothing is sent anywhere unless a step does.
    const url = URL.createObjectURL(file);
    this.on({ t: "user", id: `u${Date.now()}`, text: file.name, image: file.type.startsWith("image/") ? url : `file:${url}` });
    this.queue = this.queue.then(() => this.run({ t: "file", url, name: file.name, mime: file.type || "application/octet-stream", size: file.size }));
    await this.queue;
  }

  /** Tells the bot when nobody has said anything for some seconds. */
  private rest(seconds: number) {
    clearTimeout(this.quiet);
    this.patience = seconds;
    if (seconds) this.quiet = window.setTimeout(() => { this.patience = 0; this.send({ t: "idle" } as any); }, seconds * 1000);
  }
  here() {
    if (this.patience) this.rest(this.patience);
  }
  leave() {}

  private async run(m: any) {
    this.rest(0);
    if (m.t === "text") this.on({ t: "user", id: `u${Date.now()}`, text: m.text });
    let input = m;
    let last: any;
    for (;;) {
      const step = (last = this.engine.ask({ op: "advance", input }));
      if (m.t === "choice" && input === m) this.on({ t: "user", id: `u${Date.now()}`, text: step.session.last });
      for (const e of step.events) {
        this.on(e);
        if (e.t === "message") for (const text of this.engine.ask({ op: "sentences", text: e.text }).sentences) this.on({ t: "say", id: e.id, text });
        // No staff can be reached from a plain website.
        if (e.t === "mode" && e.mode === "human") {
          await this.run({ t: "resume", replied: false });
          return;
        }
      }
      if (!step.effect) break;
      input = { t: "done", outcome: await this.carryOut(step.effect) };
    }
    this.on({ t: "idle" });
    this.rest(last.patience ?? 0);
    if (this.keeps) shelf.write(this.config.id, { state: last.session, contact: last.session.vars?.contact, messages: this.said.slice(-200) });
  }

  private async carryOut(e: any): Promise<unknown> {
    switch (e.t) {
      case "search": return { hits: this.engine.ask({ op: "search", query: e.query, top: e.top, labels: e.labels }).hits };
      case "table": return { value: this.engine.ask({ op: "table", effect: e }).value };
      case "pause":
        if (e.typing) this.on({ t: "typing" });
        await new Promise((r) => setTimeout(r, e.seconds * 1000));
        return { text: "" };
      case "later": {
        clearTimeout(this.timers.get(e.flow));
        const wait = e.at === null || e.at === undefined ? -1 : e.at * 1000 - Date.now();
        // Longer waits than timers can count are far beyond any visit.
        if (wait >= 0 && wait < 2 ** 31) this.timers.set(e.flow, window.setTimeout(() => this.send({ t: "event", name: e.flow, data: null }), wait));
        return { text: "" };
      }
      case "wait": {
        // It lasts as long as the page is open.
        const ms = e.until * 1000 - Date.now();
        if (ms > 2 ** 31) return { failed: "not that long on a website without a server" };
        await new Promise((r) => setTimeout(r, Math.max(0, ms)));
        return { text: "" };
      }
      case "code": return runCode(e.code, e.input, e.timeout);
      case "http": return callOut(e);
      case "hold": return { text: "" };
      default: return { failed: "not available on a website without a server" };
    }
  }

  media(ref: string) {
    return address(ref, (id) => `./${this.files[id] ?? ""}`, "./");
  }
  close() {
    this.rest(0);
    this.timers.forEach(clearTimeout);
    this.timers.clear();
    this.on = () => {};
  }
}

async function callOut(e: any) {
  try {
    const headers = Object.fromEntries(e.headers.map((h: any) => [h.name, h.value]));
    if (/^\s*[[{]/.test(e.body)) headers["content-type"] ??= "application/json";
    const res = await fetch(e.url, { method: e.method, headers, body: e.body || undefined, signal: AbortSignal.timeout(e.timeout * 1000) });
    const text = await res.text();
    let body: unknown = text;
    try { body = JSON.parse(text); } catch { /* not JSON */ }
    return { http: { status: res.status, body } };
  } catch (error) {
    return { failed: String(error) };
  }
}

/** Runs an author's code in a worker of its own, which can be stopped and can't touch the page. */
function runCode(code: string, input: unknown, timeout: number): Promise<unknown> {
  const script = `onmessage = (m) => { try {
    const { vars, last, lang } = m.data; const secret = {};
    const result = (function (fetch, XMLHttpRequest, WebSocket, importScripts, postMessage, self) { 'use strict';\n${code}\n})();
    postMessage({ value: JSON.parse(JSON.stringify({ vars, result: result === undefined ? null : result })) });
  } catch (e) { postMessage({ failed: String(e && e.message || e) }); } };`;
  return new Promise((done) => {
    const url = URL.createObjectURL(new Blob([script], { type: "text/javascript" }));
    let worker: Worker;
    try {
      worker = new Worker(url);
    } catch (e) {
      return done({ failed: String(e) });
    }
    const end = (outcome: unknown) => { clearTimeout(timer); worker.terminate(); URL.revokeObjectURL(url); done(outcome); };
    const timer = setTimeout(() => end({ failed: `it took longer than ${timeout} s` }), Math.max(1, timeout) * 1000);
    worker.onmessage = (m) => end(m.data);
    worker.onerror = (m) => end({ failed: m.message || "the code couldn't be read" });
    worker.postMessage(input);
  });
}

export const voiceFor = (voices: SpeechSynthesisVoice[], lang: string) => {
  const fits = (v: SpeechSynthesisVoice) => { const l = v.lang.toLowerCase().replace("_", "-"); return l === lang.toLowerCase() || l.startsWith(`${lang.toLowerCase()}-`); };
  return voices.find(fits) ?? voices.find((v) => v.lang.toLowerCase().split(/[-_]/)[0] === lang.toLowerCase().split("-")[0]);
};

export function systemVoices(): Promise<SpeechSynthesisVoice[]> {
  const synth = window.speechSynthesis;
  if (!synth) return Promise.resolve([]);
  // Only voices on the device itself; some browsers list online ones too.
  const local = () => synth.getVoices().filter((v) => v.localService);
  if (synth.getVoices().length) return Promise.resolve(local());
  return new Promise((done) => {
    const timer = setTimeout(() => done(local()), 700);
    synth.addEventListener("voiceschanged", () => { clearTimeout(timer); done(local()); }, { once: true });
  });
}

class Wasm {
  private constructor(private x: any) {}

  static async load(url: string) {
    const bytes = await (await fetch(url)).arrayBuffer();
    return new Wasm((await WebAssembly.instantiate(bytes)).instance.exports);
  }

  ask(req: any): any {
    const now = new Date();
    const text = new TextEncoder().encode(JSON.stringify({ now: Math.floor(+now / 1000), offset: -now.getTimezoneOffset(), ...req }));
    const at = this.x.alloc(text.length);
    new Uint8Array(this.x.memory.buffer, at, text.length).set(text);
    const packed: bigint = BigInt.asUintN(64, this.x.call(at, text.length));
    this.x.free(at, text.length);
    const [ptr, len] = [Number(packed >> 32n), Number(packed & 0xffffffffn)];
    const reply = JSON.parse(new TextDecoder().decode(new Uint8Array(this.x.memory.buffer, ptr, len)));
    this.x.free(ptr, len);
    if (reply.error) throw new Error(reply.error);
    return reply;
  }
}
