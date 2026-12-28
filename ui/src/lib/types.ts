export type L10n = Record<string, string>;

export type Kind =
  | "start" | "message" | "question" | "form" | "route" | "ai" | "knowledge" | "condition" | "set" | "split" | "loop" | "pause" | "code"
  | "flow" | "later" | "table" | "api" | "email" | "track" | "handoff" | "end"
  | "agent" | "data" | "batch" | "approve" | "answer" | "file" | "sql" | "tool";

export interface Node {
  id: string;
  type: Kind;
  /** The flow it belongs to. Missing means the main one. */
  flow?: string;
  title?: string;
  x: number;
  y: number;
  /** Switched off: flows walk past it. */
  off?: boolean;
  note?: string;
  retry?: { times: number; wait: number };
  /** What it gives while the author tries things out. */
  pin?: any;
  data?: any;
}
export interface Edge { id: string; from: string; port: string; to: string }
export interface Note { flow?: string; x: number; y: number; w: number; h: number; text: string; color: string }
export interface Param { name: string; about?: string; kind?: string; needed?: boolean; options?: string[]; label?: L10n; names?: L10n[] }
export interface FlowInfo { name: string; order?: number; about?: string; inputs?: Param[]; output?: string }
export interface Assigned { var: string; value: string }
export interface Header { name: string; value: string }

export interface Use { id: string; may?: string[]; ask?: string; question?: L10n; most?: number }
export interface Exit { id: string; name: string; about?: string }
export interface Agent {
  name: string; icon?: string; order?: number; about?: string; instructions?: string; rules?: string[]; server?: string; model?: string; temperature?: number; maxTokens?: number; style?: string;
  documents?: string; labels?: string[]; top?: number; grounded?: boolean; uses?: Use[]; results?: Param[]; exits?: Exit[]; rounds?: number; memory?: number; history?: number;
  greeting?: L10n; suggest?: L10n[]; fallback?: L10n;
}
export interface Tool {
  name: string; order?: number; about?: string; kind?: string; schema?: any; fixed?: Assigned[]; method?: string; url?: string; query?: Header[]; headers?: Header[]; body?: any; encode?: string; timeout?: number;
  read?: string; error?: string; code?: string; server?: string; tool?: string; to?: string; limit?: number; origin?: { url?: string; id?: string; name?: string; was?: any };
}
export interface Routine {
  name: string; order?: number; on?: boolean; when?: string; at?: string; days?: number[]; every?: number; cron?: string; reply?: boolean; open?: boolean; title?: L10n; text?: L10n; button?: L10n; done?: L10n;
  source?: string; only?: string; table?: string; may?: string[]; agent?: string; task?: string; flow?: string; values?: Assigned[]; late?: boolean; atOnce?: number; mail?: string; sample?: any;
}
export interface EntityValue { value?: string; label?: L10n; words?: string[] }
export interface Entity { name: string; values?: EntityValue[] }
export interface Hours { days?: [string, string][][]; closed?: string[]; zone?: string }

export interface Look {
  title: L10n; subtitle: L10n; accent: string; theme: string; avatar: string; face: Record<string, string>; stage: boolean;
  side: string; launcher: L10n; speak: boolean; listen: boolean; showSources: boolean;
  feedback: boolean; transcript: boolean; remember: boolean; invite: L10n; inviteAfter: number; corners: string; background: string;
}
export interface Kiosk { idleSeconds: number; hideTyping: boolean; handsFree: boolean; textScale: number }

export interface Expect { kind: string; value: string; var?: string }
export interface TestStep { say?: string; choose?: string; expect?: Expect[] }
export interface Test { name: string; flow?: string; event?: unknown; routine?: string; agent?: string; lang?: string; vars?: Record<string, unknown>; steps?: TestStep[]; replies?: Record<string, unknown>; empty?: string[] }

export interface Bot {
  format: string; id: string; name: string; description?: string; languages: string[]; defaultLanguage: string; autoLanguage?: boolean; smallTalk?: boolean; translate?: string[];
  variables?: Record<string, unknown>; entities?: Record<string, Entity>; hours?: Hours; ai?: any; reading?: { size?: number; by?: string; sort?: boolean }; look?: Partial<Look>; kiosk?: Partial<Kiosk>; access?: { sites?: string[]; tools?: string[]; openTools?: boolean };
  flows?: Record<string, FlowInfo>; nodes: Record<string, Node>; edges: Record<string, Edge>; notes?: Record<string, Note>; tests?: Record<string, Test>;
  agents?: Record<string, Agent>; tools?: Record<string, Tool>; routines?: Record<string, Routine>;
}

export interface Language {
  code: string; name: string; native: string; rtl: boolean; script?: string; draft?: boolean; missing: number; builtin: boolean; changed: boolean; listen: string | null; speak: string | null;
}
export interface Issue { node?: string; about?: string; error: boolean; text: string }

/** One thing an agent did. */
export interface Deed { node: string; agent: string; what: string; name: string; input?: any; result?: string; ok: boolean; detail?: any; tokens?: [number, number]; ms?: number }
/** One step of a run. */
export interface Passed { node: string; at: number; ms: number; from?: string; port?: string; notes?: string[]; sets?: Record<string, unknown>; sent?: any; got?: any; work?: Deed[]; said?: string; error?: string; tries?: number }
export interface Run {
  run: string; bot: string; draft: boolean; routine: string; flow: string; agent: string; by: string; state: string; error: string; started: number; ended: number; ms: number; tokens: [number, number];
  output?: any; input?: any; steps?: Passed[];
  /** In bytes, when it was too much to keep. */
  outputSize?: number; inputSize?: number;
}
export interface User { id: string; name: string; role: "owner" | "editor" | "operator" }
export interface Job { id: string; kind: string; title: string; done: number; total: number; state: string; error: string }

export interface ApiField { key: string; label: string; value: string; hint: string; secret: boolean; required: boolean; generate?: unknown; pick: string; options?: string[]; parts?: [string, string][] }
export interface ApiCall { method: string; url: string; headers?: L10n; body?: any; form?: L10n; stream?: string; when?: string; max?: number; encode?: string; collect?: unknown; sign?: any; assert?: any; timeout: number; read?: L10n }
export interface ApiDef { id: string; kind: string; name: string; about: string; docs: string; fields: ApiField[]; run?: string[]; webhook?: any; socket?: any; limit?: number; markup?: string; speaks?: string; read?: L10n; calls?: Record<string, ApiCall> }
export interface Connection { id: string; api: string; name: string; enabled: boolean; bot: string; voice: boolean; values: L10n; start: string }

export interface Column { name: string; kind: string }
export interface Table { id: string; name: string; columns: Column[]; rows: number }

export interface Source { name: string; page?: number; text: string }
export interface Choice { id: string; label: string; image?: string; note?: string }
export interface Href { label: string; url: string }
export interface Message {
  id: string; role: "user" | "bot" | "operator"; text: string; image?: string; alt?: string; sources?: Source[]; links?: Href[]; lang?: string; live?: boolean; answer?: boolean; rating?: number;
}
/** What the bot is waiting for. */
export interface Waiting {
  expect: string; choices: Choice[]; suggest?: string[]; show?: string; min?: string; max?: string; accept?: string; optional?: boolean;
}
