import { AlignCenterHorizontal, AlignCenterVertical, AlignEndHorizontal, AlignEndVertical, AlignStartHorizontal, AlignStartVertical, Copy, MessageSquareText, MousePointerClick, OctagonPause, StretchHorizontal, StretchVertical, Trash2, Workflow } from "lucide-preact";
import { bot } from "../lib/doc";
import { get } from "../lib/net";
import type { Bot, Node } from "../lib/types";
import { attempt, Button, IconButton, toast, uid } from "../lib/ui";
import { BotPanel } from "./BotPanel";
import { LastTime } from "./Passing";
import { Comments } from "./Comments";
import { LanguageTabs } from "./fields";
import { arrange, extract, pasteSteps, removeSteps, taken, type Way } from "./flowkit";
import { History } from "./History";
import { KINDS } from "./nodes";
import { beside, editing, flow, issues, remarks, selected, stops } from "./state";
import { Form } from "./Steps";
import { NodeSettings } from "./Work";

export function Inspector({ doc }: { doc: Bot }) {
  const ids = selected.value.filter((id) => doc.nodes[id]);
  if (beside.value === "comments") return <Comments doc={doc} node={ids.length === 1 ? ids[0] : ""} />;
  if (beside.value === "history") return <History doc={doc} />;
  if (ids.length > 1) return <Several doc={doc} ids={ids} />;
  return ids.length ? <NodePanel key={ids[0]} doc={doc} n={doc.nodes[ids[0]]} /> : <BotPanel doc={doc} />;
}

const WAYS: [Way, string, any][] = [
  ["left", "Line up left edges", AlignStartVertical], ["center", "Line up centres", AlignCenterVertical], ["right", "Line up right edges", AlignEndVertical], ["across", "Spread evenly across", StretchHorizontal],
  ["top", "Line up top edges", AlignStartHorizontal], ["middle", "Line up middles", AlignCenterHorizontal], ["bottom", "Line up bottom edges", AlignEndHorizontal], ["down", "Spread evenly down", StretchVertical],
];

function Several({ doc, ids }: { doc: Bot; ids: string[] }) {
  const own = () => {
    const made = extract(doc, ids, "New flow", editing.value);
    if (typeof made === "string") return toast(made, true);
    bot.change(...made.ops);
    selected.value = [made.id];
    toast("Moved into a flow of their own. Double-click the new step to open it.");
  };
  const twice = () => {
    const made = pasteSteps(taken(doc, ids), flow.peek());
    bot.change(...made.ops);
    selected.value = made.ids;
  };
  return (
    <aside class="side">
      <header><MousePointerClick size={16} /><h2>{ids.length} steps selected</h2></header>
      <div class="body stack">
        <div class="ways">{WAYS.map(([w, label, Icon]) => <IconButton key={w} label={label} onClick={() => bot.change(...arrange(doc, ids, w, editing.value))}><Icon size={16} /></IconButton>)}</div>
        <div class="stack tight">
          <Button onClick={own}><Workflow size={15} />Move into a flow of their own</Button>
          <Button onClick={twice}><Copy size={15} />Duplicate</Button>
          <Button kind="bad" onClick={() => { bot.change(...removeSteps(doc, ids)); selected.value = []; }}><Trash2 size={15} />Delete</Button>
        </div>
        <p class="dim small">Drag to move them together. Ctrl+C copies them, also into another flow or another bot.</p>
      </div>
    </aside>
  );
}

function NodePanel({ doc, n }: { doc: Bot; n: Node }) {
  const kind = KINDS[n.type];
  const Icon = kind.icon;
  const found = issues.value.filter((i) => i.node === n.id);
  const said = remarks.value.filter((r) => r.node === n.id && !r.done).length;
  const copy = () => {
    const id = `${n.type}-${uid()}`;
    bot.change({ path: ["nodes", id], value: { ...structuredClone(n), id, x: n.x + 40, y: n.y + 60 } });
    selected.value = [id];
  };
  const remove = () => {
    selected.value = [];
    bot.change(...removeSteps(doc, [n.id]));
  };
  const stop = stops.value.includes(n.id);
  return (
    <aside class="side" aria-label="Step">
      <header>
        <Icon size={16} color={kind.color} />
        <input class="title" value={n.title} placeholder={kind.name} aria-label="Name of this step" maxLength={80}
          onInput={(e) => bot.change({ path: ["nodes", n.id, "title"], value: e.currentTarget.value })} />
        <IconButton kind="bare" on={stop} label={stop ? "Don't stop the test here" : "Stop the test before this step (B)"} onClick={() => { stops.value = stop ? stops.value.filter((x) => x !== n.id) : [...stops.value, n.id]; }}><OctagonPause size={15} color={stop ? "var(--red)" : undefined} /></IconButton>
        <IconButton kind="bare" label="Comments on this step" onClick={() => { beside.value = "comments"; }}><MessageSquareText size={15} color={said ? "var(--purple)" : undefined} /></IconButton>
        {n.type !== "start" && <>
          <IconButton kind="bare" label="Duplicate this step" onClick={copy}><Copy size={15} /></IconButton>
          <IconButton kind="bare" label="Delete this step" onClick={remove}><Trash2 size={15} /></IconButton>
        </>}
      </header>
      <LanguageTabs doc={doc} part={n.data} />
      <div class="body stack">
        {found.map((i) => <p key={i.text} class={`note small ${i.error ? "red" : "amber"}`}>{i.text}</p>)}
        <p class="dim small">{kind.about}</p>
        <LastTime key={n.id} doc={doc} id={n.id} />
        <Form n={n} doc={doc} />
        {n.type !== "start" && <NodeSettings n={n} doc={doc} />}
      </div>
    </aside>
  );
}

/** Refreshes the list of problems. */
export async function check(id: string) {
  const list = await attempt(get(`/api/bots/${id}/problems`));
  if (list && bot.id === id) issues.value = list;
}
