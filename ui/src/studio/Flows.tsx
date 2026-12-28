import { CalendarClock, ChevronDown, Copy, Hourglass, MoreHorizontal, Pencil, Plus, Radio, Timer, Trash2, Workflow, Zap } from "lucide-preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { bot } from "../lib/doc";
import type { Bot } from "../lib/types";
import { Button, confirm, count, Dialog, Field, IconButton, openMenu, Text } from "../lib/ui";
import { Params, VariableName } from "./fields";
import { copyFlow, inFlow, newFlow, removeFlow } from "./flowkit";
import { flowIds, flowName, flowOf } from "./nodes";
import { flow, issues, MAIN, selected } from "./state";

/** What starts a flow by itself, for the mark beside its name. */
function starter(doc: Bot, id: string) {
  const s = inFlow(doc, id).find((n) => n.type === "start")?.data ?? {};
  if (s.on === "phrases") return { icon: Zap, text: "Starts whenever someone says one of its phrases" };
  if (s.on === "event") return { icon: Radio, text: `Starts when “${s.event}” happens` };
  if (s.on === "idle") return { icon: Hourglass, text: "Starts after silence" };
  if (Object.values(doc.nodes).some((n) => n.type === "later" && n.data?.flow === id)) return { icon: CalendarClock, text: "Starts at a planned time" };
  const auto = Object.values(doc.routines ?? {}).find((r) => !r.agent && r.flow === id);
  if (auto) return { icon: Timer, text: `Started by the automation “${auto.name}”` };
  return null;
}
/** Who runs a flow, in words: steps, agents, automations and other programs. */
function callers(doc: Bot, id: string): string[] {
  const steps = Object.values(doc.nodes).filter((n) => ["flow", "later", "batch"].includes(n.type) && n.data?.flow === id || ["ai", "batch"].includes(n.type) && n.data?.flows?.includes(id));
  const agents = Object.values(doc.agents ?? {}).filter((a) => a.uses?.some((u) => u.id === `flow:${id}`));
  const routines = Object.values(doc.routines ?? {}).filter((r) => !r.agent && r.flow === id);
  return [...new Set([
    ...steps.map((n) => `${n.title || (n.type === "ai" ? "an AI step" : "a step")} in ${flowName(doc, flowOf(n))}`),
    ...agents.map((a) => `the agent ${a.name}`),
    ...routines.map((r) => `the automation ${r.name}`),
    ...(doc.access?.tools?.includes(`flow:${id}`) ? ["other programs"] : []),
  ])];
}

/** Chooses, adds and removes the flows of a bot. */
export function Flows({ doc }: { doc: Bot }) {
  const [open, setOpen] = useState(false);
  const [about, setAbout] = useState("");
  const box = useRef<HTMLDivElement>(null);
  const ids = flowIds(doc);
  useEffect(() => {
    if (!open) return;
    const shut = (e: Event) => { if (!box.current?.contains(e.target as Node) && !(e.target as Element).closest(".menu, dialog")) setOpen(false); };
    addEventListener("pointerdown", shut, true);
    return () => removeEventListener("pointerdown", shut, true);
  }, [open]);

  const show = (id: string) => { selected.value = []; flow.value = id; setOpen(false); };
  const add = () => {
    const made = newFlow(doc, `Flow ${ids.length}`);
    bot.change(...made.ops);
    show(made.id);
    setAbout(made.id);
  };
  const more = (e: MouseEvent, id: string) => {
    e.stopPropagation();
    openMenu(e.clientX, e.clientY, [
      { label: "Name and details", icon: <Pencil size={15} />, run: () => setAbout(id) },
      ...(id === MAIN ? [] : [
        { label: "Duplicate", icon: <Copy size={15} />, run: () => { const made = copyFlow(doc, id, `${flowName(doc, id)} copy`); bot.change(...made.ops); show(made.id); } },
        null,
        { label: "Delete", bad: true, icon: <Trash2 size={15} />, run: async () => {
          const used = callers(doc, id);
          if (!(await confirm(`Delete ${flowName(doc, id)}?`, `Its ${count(inFlow(doc, id).length, "step")} will be gone.${used.length ? ` It is run by ${used.join(", ")}.` : ""} Undo brings it back.`, "Delete"))) return;
          bot.change(...removeFlow(bot.doc.peek()!, id));
          if (flow.peek() === id) flow.value = MAIN;
        } },
      ]),
    ]);
  };
  const Mark = ({ id }: { id: string }) => {
    const s = starter(doc, id);
    const Icon = s?.icon;
    return Icon ? <span title={s.text}><Icon size={13} color="var(--dim)" /></span> : null;
  };
  return (
    <div class="flows" ref={box} onDblClick={(e) => e.stopPropagation()}>
      <Button aria-expanded={open} aria-haspopup="true" title="Flows of this bot" onClick={() => setOpen(!open)}><Workflow size={15} /><span class="clip">{flowName(doc, flow.value)}</span><ChevronDown size={14} /></Button>
      {open && (
        <div class="flowlist">
          {ids.map((id) => {
            const [steps, bad] = [inFlow(doc, id).length, issues.value.filter((i) => i.error && i.node && doc.nodes[i.node] && flowOf(doc.nodes[i.node]) === id).length];
            return (
              <div key={id} class={`item ${flow.value === id ? "on" : ""}`}>
                <button type="button" aria-current={flow.value === id || undefined} onClick={() => show(id)}>
                  <span class="grow clip">{flowName(doc, id)} <small>{steps}</small></span>
                  {bad > 0 && <span class="flag bad" title={count(bad, "problem")} />}
                  <Mark id={id} />
                </button>
                <IconButton kind="bare" label={`More for ${flowName(doc, id)}`} onClick={(e) => more(e as unknown as MouseEvent, id)}><MoreHorizontal size={14} /></IconButton>
              </div>
            );
          })}
          <hr />
          <Button kind="bare" onClick={add}><Plus size={14} />New flow</Button>
        </div>
      )}
      {about && (doc.flows?.[about] || about === MAIN) && <FlowDialog doc={doc} id={about} onClose={() => setAbout("")} />}
    </div>
  );
}

function FlowDialog({ doc, id, onClose }: { doc: Bot; id: string; onClose: () => void }) {
  const info = doc.flows?.[id] ?? { name: "" };
  const put = (part: object) => bot.change({ path: ["flows", id], value: { ...info, ...part } });
  if (id === MAIN) {
    return (
      <Dialog title="Main flow" onClose={onClose} footer={<Button kind="go" onClick={onClose}>Done</Button>}>
        <p>Every conversation begins here. The main flow can't be renamed or deleted.</p>
      </Dialog>
    );
  }
  const used = callers(doc, id);
  return (
    <Dialog title={flowName(doc, id)} onClose={onClose} footer={<Button kind="go" onClick={onClose}>Done</Button>}>
      <Field label="Name"><Text value={info.name} onChange={(name) => put({ name })} autoFocus onEnter={onClose} placeholder="Book a guided tour" /></Field>
      <Field label="What it does" hint="For your colleagues, and for AI steps that may run this flow by themselves."><Text rows={2} value={info.about ?? ""} onChange={(about) => put({ about })} placeholder="Books a guided tour for a group and sends a confirmation." /></Field>
      <Field label="Needs to know" hint="Variables that whoever runs it fills in: a step, an agent, a web form or another program. Agents find them in the conversation.">
        <Params value={info.inputs ?? []} path={["flows", id, "inputs"]} onChange={(inputs) => put({ inputs })} add="Add a value" />
      </Field>
      <Field label="Its result is in" hint="Agents, automations and callers get what this variable holds at the end."><VariableName value={info.output ?? ""} onChange={(output) => put({ output })} /></Field>
      <p class="dim small">{used.length ? `Run by ${used.join(", ")}.` : "Nothing runs it yet. Add “Run a flow” somewhere, let its Start listen for phrases, or start it by itself under Automate."}</p>
    </Dialog>
  );
}
