import { computed, signal } from "@preact/signals";
import { download, get, keepFile } from "../lib/net";
import { attempt, toast } from "../lib/ui";
import type { Issue, Job, Language, Passed, Table, User } from "../lib/types";

export const user = signal<User | null>(null);
export const desktop = signal(false);
export const languages = signal<Language[]>([]);
export const hasModel = signal(false);
/** What the server can do besides the flow itself, for hints beside the settings that need it. */
export const can = signal({ meaning: false, translator: false, mail: false, public: false, secrets: [] as string[], teams: [] as string[], replies: [] as { name: string; text: string }[], connections: [] as { id: string; name: string; kind: string; api: string; bot: string; enabled: boolean }[] });
export const jobs = signal<Record<string, Job>>({});
export const path = signal(location.hash.slice(1) || "/");
export const waiting = signal(0);

/** In the editor: the flow on the canvas, the language texts are shown in, what is selected, and what a test just did. */
export const MAIN = "main";
export const flow = signal(MAIN);
export const editing = signal("en");
export const selected = signal<string[]>([]);
export const issues = signal<Issue[]>([]);
export const lit = signal<{ node: string; from: string; at: number; notes: { node: string; note: string }[] }>({ node: "", from: "", at: 0, notes: [] });
/** What went into and came out of each step in the last test or run, in order. */
export const passed = signal<Passed[]>([]);
/** What was known when that ended, such as the visitor's name, for formulas to show what comes out. */
export const known = signal<Record<string, unknown>>({});
/** Steps the test stops before, and the one it is waiting at. */
export const stops = signal<string[]>([]);
export const held = signal("");
/** Visitors on every wire and step over some days, drawn over the canvas. */
export const traffic = signal<{ days: number; wires: Record<string, number>; steps: Record<string, number> } | null>(null);
/** Colleagues' open remarks, by step. */
export const remarks = signal<{ id: string; node: string; text: string; by: string; at: number; done: boolean; replies?: any[] }[]>([]);
/** Which panel stands beside the canvas instead of the step: nothing, comments or history. */
export const beside = signal<"" | "comments" | "history">("");
export const palette = signal(false);
/** The open bot's tables. */
export const tables = signal<Table[]>([]);
export const tableName = (id: string) => tables.value.find((t) => t.id === id)?.name ?? "a table that is gone";

export const isOwner = computed(() => user.value?.role === "owner");
export const canEdit = computed(() => user.value?.role !== "operator");

export const go = (to: string) => { location.hash = to; };
addEventListener("hashchange", () => { path.value = location.hash.slice(1) || "/"; });

export async function loadLanguages() {
  const r = await get("/api/languages");
  languages.value = r.languages;
  hasModel.value = r.model;
  can.value = { meaning: r.meaning, translator: r.translator, mail: r.mail, public: r.public, secrets: r.secrets, teams: r.teams, replies: r.replies, connections: r.connections };
}
export const languageName = (code: string) => languages.value.find((l) => l.code === code)?.name ?? code;
export const nativeName = (code: string) => languages.value.find((l) => l.code === code)?.native ?? code;
export const isRtl = (code: string) => !!languages.value.find((l) => l.code === code)?.rtl;

/** The test chat is open beside the flow; the publish box is open. */
export const testing = signal(false);
/** The flow on the canvas is run by itself, beside it. */
export const running = signal(false);
export const publishing = signal(false);

// Browsers show their own list of downloads; the desktop app has none.
const where = () => { if (desktop.peek()) toast("Saved in your Downloads folder."); };

/** Saves a file the server makes. */
export async function save(path: string) {
  if (await attempt(download(path))) where();
}

export function saveJson(name: string, value: unknown) {
  saveText(name, JSON.stringify(value, null, 2), "application/json");
}
export function saveText(name: string, text: string, type = "text/plain") {
  keepFile(name, new Blob([text], { type }));
  where();
}
