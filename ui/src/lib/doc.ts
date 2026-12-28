import { signal } from "@preact/signals";
import { Line } from "./net";
import type { Bot } from "./types";
import { toast, uid } from "./ui";

export interface Op { path: string[]; value?: unknown }
export interface Person { id: string; name: string; bot: string; node: string }

/** Returns a copy of `doc` with one path changed. Untouched branches keep their identity. */
export function setPath(doc: any, path: string[], value: unknown): any {
  const [key, ...rest] = path;
  const copy = Array.isArray(doc) ? [...doc] : { ...doc };
  if (rest.length) copy[key as any] = setPath(copy[key as any] ?? {}, rest, value);
  else if (value === undefined) delete copy[key as any];
  else copy[key as any] = value;
  return copy;
}
export const getPath = (doc: any, path: string[]) => path.reduce((v, k) => v?.[k], doc);

const related = (a: string[], b: string[]) => a.slice(0, b.length).join("\0") === b.slice(0, a.length).join("\0");

/** The bot that is open, kept in step with everyone else who has it open. */
class OpenDoc {
  readonly doc = signal<Bot | null>(null);
  readonly people = signal<Person[]>([]);
  readonly saved = signal(true);
  readonly canUndo = signal(false);
  readonly canRedo = signal(false);
  id = "";
  me = "";
  private undos: Op[][] = [];
  private redos: Op[][] = [];
  private lastEdit = { key: "", at: 0 };
  private outbox: Op[] = [];
  private flying = new Map<string, Op[]>();
  private timer = 0;
  line?: Line;
  /** Other parts of the studio listen here: jobs, conversations, settings. */
  readonly heard = new Set<(m: any) => void>();

  connect() {
    this.line ??= new Line("/api/ws", (m) => this.receive(m), () => {
      if (this.id) this.line!.send({ t: "open", bot: this.id });
    });
  }

  open(id: string) {
    this.id = id;
    this.doc.value = null;
    this.people.value = [];
    this.undos = this.redos = [];
    this.outbox = [];
    this.flying.clear();
    this.flags();
    this.line?.send({ t: "open", bot: id });
  }

  close() {
    this.flush();
    this.id = "";
    this.doc.value = null;
    this.line?.send({ t: "close" });
  }

  at(node: string) {
    this.line?.send({ t: "at", node });
  }

  private receive(m: any) {
    if (m.t === "hello") this.me = m.id;
    if (m.t === "reload") location.reload();
    if (m.bot !== undefined && m.bot !== this.id && ["doc", "ops", "reject", "people", "gone"].includes(m.t)) return;
    switch (m.t) {
      case "doc": {
        // After an outage, what was changed meanwhile goes on top, unless the bot is another one now.
        const mine = m.by ? [] : [...this.flying.values()].flat().concat(this.outbox);
        this.doc.value = mine.reduce((doc, op) => setPath(doc, op.path, op.value), m.doc);
        this.flying.clear();
        this.outbox = mine;
        this.saved.value = !mine.length;
        this.flush();
        if (m.by) toast(`${m.by} replaced this bot with another version.`);
        break;
      }
      case "ops":
        if (this.flying.delete(m.token)) {
          this.saved.value = !this.flying.size && !this.outbox.length;
          break;
        }
        for (const op of m.ops as Op[]) {
          // Our own newer change to the same place is on its way and will win.
          const mine = [...this.flying.values()].flat().concat(this.outbox);
          if (!mine.some((o) => related(o.path, op.path))) this.doc.value = setPath(this.doc.value, op.path, op.value);
        }
        break;
      case "reject":
        this.flying.delete(m.token);
        this.outbox = [];
        this.doc.value = m.doc;
        this.saved.value = true;
        toast(m.error, true);
        break;
      case "people":
        this.people.value = m.people;
        break;
    }
    this.heard.forEach((f) => f(m));
  }

  /** Applies changes here at once and sends them on. */
  change(...ops: Op[]) {
    const doc = this.doc.value;
    if (!doc || !ops.length) return;
    const back = ops.map((op) => ({ path: op.path, value: getPath(doc, op.path) })).reverse();
    // Typing in one field is one step to undo.
    const key = ops.map((o) => o.path.join("/")).join("|");
    const now = Date.now();
    if (key === this.lastEdit.key && now - this.lastEdit.at < 1200 && this.undos.length) {
      this.lastEdit.at = now;
    } else {
      this.undos = [...this.undos.slice(-199), back];
      this.lastEdit = { key, at: now };
    }
    this.redos = [];
    this.apply(ops);
  }

  private apply(ops: Op[]) {
    let doc: any = this.doc.value;
    for (const op of ops) {
      doc = setPath(doc, op.path, op.value);
      const last = this.outbox.at(-1);
      if (last && last.path.join("\0") === op.path.join("\0")) last.value = op.value;
      else this.outbox.push({ ...op });
    }
    this.doc.value = doc;
    this.saved.value = false;
    this.flags();
    clearTimeout(this.timer);
    this.timer = window.setTimeout(() => this.flush(), 250);
  }

  flush() {
    clearTimeout(this.timer);
    if (!this.outbox.length || !this.id) return;
    const token = uid();
    const ops = this.outbox;
    if (this.line?.send({ t: "ops", bot: this.id, ops, token })) {
      this.flying.set(token, ops);
      this.outbox = [];
    } else {
      this.timer = window.setTimeout(() => this.flush(), 1000);
    }
  }

  /** Asks something about the bot as it is now: what was changed a moment ago has to reach the server first. */
  async settled<T>(ask: () => Promise<T>): Promise<T> {
    this.flush();
    if (!this.saved.peek()) {
      await new Promise<void>((done, fail) => {
        const late = setTimeout(() => { stop(); fail(new Error("Your last changes haven't been saved yet. Look at the connection to OpenBot, then try again.")); }, 8000);
        const stop = this.saved.subscribe((all) => { if (all) { clearTimeout(late); done(); queueMicrotask(() => stop()); } });
      });
    }
    return ask();
  }

  private flags() {
    this.canUndo.value = this.undos.length > 0;
    this.canRedo.value = this.redos.length > 0;
  }

  private step(from: Op[][], to: Op[][]) {
    const ops = from.pop();
    if (!ops) return;
    to.push(ops.map((op) => ({ path: op.path, value: getPath(this.doc.value, op.path) })).reverse());
    this.lastEdit.key = "";
    this.apply(ops);
  }
  undo() { this.step(this.undos, this.redos); }
  redo() { this.step(this.redos, this.undos); }
}

export const bot = new OpenDoc();
