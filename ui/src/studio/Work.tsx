// The forms of steps that work with data, files, databases, tools, agents and colleagues.
import { ArrowDown, ArrowUp, ExternalLink } from "lucide-preact";
import { useState } from "preact/hooks";
import { bot } from "../lib/doc";
import type { Bot, Node } from "../lib/types";
import { Button, Field, IconButton, menuUnder, Num, Select, Text, Toggle, uid } from "../lib/ui";
import { Assign, Choices, ConnectionPick, Expression, FlowPick, Json, Lines, Rows, Template, Value, VariableName, Words } from "./fields";
import { flowIds, flowName, pick, WORK } from "./nodes";
import { can, editing, flow, go, MAIN } from "./state";
import { Answer, EXPECTS, LAST, More, Starts, TESTS, type Part, type Path, type Set } from "./Steps";

export function AgentStep({ d, set, doc }: Part) {
  const all = Object.entries(doc.agents ?? {}).sort((a, b) => (a[1].order ?? 0) - (b[1].order ?? 0));
  const agent = doc.agents?.[d.agent];
  const talks = d.keepGoing !== false;
  if (!all.length) return <p class="note small">This bot has no agents yet. An agent is a worker with a job, rules and tools. <a href={`#/bot/${doc.id}/agents`}>Make one</a>, then choose it here.</p>;
  return (
    <>
      <Field label="Agent"><Select value={d.agent ?? ""} options={all.map(([id, a]): [string, string] => [id, `${a.icon ?? "🧭"} ${a.name || "Agent"}`])} onChange={(v) => set("agent", v)} /></Field>
      {agent && <div class="row wrap"><Button onClick={() => go(`/bot/${doc.id}/agents/${d.agent}`)}><ExternalLink size={14} />Open {agent.name || "the agent"}</Button></div>}
      {agent?.about && <p class="dim small">{agent.about}</p>}
      <Field label="Is told" hint={LAST}><Template rows={3} value={d.input ?? "{{last}}"} onChange={(v) => set("input", v)} placeholder="{{last}}" /></Field>
      <Toggle label="Go on talking until the job is done" hint="Off: it answers once, and the flow goes on. In an automation it always does." value={talks} onChange={(v) => set("keepGoing", v)} />
      {talks && <>
        <Starts value={d.start} onChange={(v) => set("start", v)} />
        <Field label="Also stop at these words" hint="Goodbyes in every language are already known."><Lines rows={2} value={d.exits ?? []} onChange={(v) => set("exits", v)} placeholder="back to menu" /></Field>
      </>}
      <Toggle label="Say the answer" hint="Off: it works in silence, and its answer is only stored." value={d.say !== false} onChange={(v) => set("say", v)} />
      <Field label="Store its answer in" hint={agent?.results?.length ? <>What it has to find out is stored as well: {agent.results.map((r) => <code key={r.name}>{r.name}</code>)}</> : undefined}><VariableName value={d.var ?? ""} onChange={(v) => set("var", v)} /></Field>
    </>
  );
}

export function PauseStep({ d, set }: Part) {
  const how = d.at ? "at" : d.call && !d.seconds ? "call" : "after";
  const change = (v: string) => { set("at", v === "at" ? "=add_time(stamp(), 1, \"hours\")" : ""); set("call", v === "call"); set("seconds", v === "call" ? 0 : d.seconds || 2); };
  return (
    <>
      <Field label="Waits"><Select value={how} options={[["after", "For some time"], ["at", "Until a date and time"], ["call", "Until another program calls"]]} onChange={change} /></Field>
      {how === "after" && <div class="row"><div style="width:110px;flex:none"><Num value={d.seconds ?? 2} min={0} max={100000} step={0.5} onChange={(v) => set("seconds", v)} /></div><Select aria-label="Unit" value={d.unit ?? "seconds"} options={["seconds", "minutes", "hours", "days"].map((u): [string, string] => [u, u])} onChange={(v) => set("unit", v)} /></div>}
      {how === "at" && <Field label="Date and time" hint={<>Such as <code>visit_date</code></>}><Expression value={String(d.at).replace(/^=/, "")} onChange={(v) => set("at", `=${v.replace(/^=/, "")}`)} /></Field>}
      {how !== "call" && <Toggle label="Go on earlier when another program calls" value={!!d.call} onChange={(v) => set("call", v)} />}
      {d.call && <p class="dim small">The address to call is in <code>resume_url</code> beforehand, for this run only. What the program sends along is in <code>event.body</code> and <code>event.query</code> afterwards.</p>}
      {how === "after" && (d.unit ?? "seconds") === "seconds" && <Toggle label="Show the typing dots" value={d.typing !== false} onChange={(v) => set("typing", v)} />}
      {how !== "after" || (d.unit ?? "seconds") !== "seconds" ? <p class="dim small">Longer than a minute only works in automations. In a conversation, use “Do it later”.</p> : null}
    </>
  );
}

/** Column names with commas between them. */
const Columns = ({ value, onChange, placeholder = "name, date" }: { value?: string[]; onChange: (v: string[]) => void; placeholder?: string }) => <Choices value={value ?? []} onChange={onChange} placeholder={placeholder} />;

/** Conditions on the columns of a list. */
function Filters({ value, onChange }: { value: any[]; onChange: (v: any[]) => void }) {
  return (
    <Rows<any> items={value} blank={() => ({ column: "", is: "is", value: "" })} add="Add a condition" onChange={onChange}>
      {(f, put) => <>
        <div class="row"><Text value={f.column} onChange={(column) => put({ column: column.trim() })} placeholder="Column" aria-label="Column" /><Select aria-label="Test" value={f.is ?? "is"} options={TESTS} onChange={(is) => put({ is })} /></div>
        {!["empty", "filled"].includes(f.is) && <Value value={f.value ?? ""} onChange={(value) => put({ value })} placeholder="{{city}} or =today()" />}
      </>}
    </Rows>
  );
}

const HOWS: [string, string][] = [["count", "How many"], ["sum", "Sum of"], ["average", "Average of"], ["smallest", "Smallest"], ["largest", "Largest"], ["first", "First"], ["last", "Last"], ["list", "All, as a list"]];

const NEW: Record<string, () => any> = {
  filter: () => ({ what: "filter", filters: [{ column: "", is: "is", value: "" }] }), sort: () => ({ what: "sort", columns: [], descending: false }), limit: () => ({ what: "limit", count: "10" }), unique: () => ({ what: "unique", columns: [] }),
  pick: () => ({ what: "pick", columns: [], values: [{ var: "", value: "" }], keep: true }), group: () => ({ what: "group", columns: [], sums: [{ name: "count", how: "count", column: "" }] }),
  join: () => ({ what: "join", list: "", key: "", other: "", how: "left" }), split: () => ({ what: "split", columns: [] }), chunk: () => ({ what: "chunk", count: "20" }),
};

function Work({ o, put }: { o: any; put: (part: any) => void }) {
  switch (o.what) {
    case "filter": return (
      <>
        <Field label="Keep rows where"><Filters value={o.filters ?? []} onChange={(filters) => put({ filters })} /></Field>
        <Field label="And where this is true" hint={<>Optional. <code>it</code> is the row, as in <code>it.price * it.people &gt; 500</code></>}><Expression value={o.expr ?? ""} onChange={(expr) => put({ expr })} /></Field>
      </>
    );
    case "sort": return (
      <>
        <Field label="By these columns" hint="The first one counts most."><Columns value={o.columns} onChange={(columns) => put({ columns })} placeholder="date, name" /></Field>
        <Toggle label="Largest or latest first" value={!!o.descending} onChange={(descending) => put({ descending })} />
        <Field label="Or by this" hint={<>Optional, such as <code>len(it.name)</code></>}><Expression value={o.expr ?? ""} onChange={(expr) => put({ expr })} /></Field>
      </>
    );
    case "limit": return <div class="two"><Field label="How many"><Value value={String(o.count ?? "10")} onChange={(count) => put({ count })} /></Field><Field label="Pass over the first"><Value value={String(o.skip ?? "")} onChange={(skip) => put({ skip })} placeholder="0" /></Field></div>;
    case "unique": return <Field label="Rows are the same when these are" hint="Empty compares whole rows."><Columns value={o.columns} onChange={(columns) => put({ columns })} placeholder="email" /></Field>;
    case "pick": return (
      <>
        <Field label="New columns" hint={<><code>it</code> is the row, and <code>i</code> its number: <code>=it.price * it.people</code></>}><Assign items={o.values ?? []} onChange={(values) => put({ values })} names={undefined} placeholder="=it.price * 2" /></Field>
        <Toggle label="Keep the other columns" value={o.keep !== false} onChange={(keep) => put({ keep })} />
        {o.keep === false && <Field label="But keep these"><Columns value={o.columns} onChange={(columns) => put({ columns })} /></Field>}
      </>
    );
    case "group": return (
      <>
        <Field label="One row for each different"><Columns value={o.columns} onChange={(columns) => put({ columns })} placeholder="hall, date" /></Field>
        <Field label="With"><Rows<any> items={o.sums ?? []} blank={() => ({ name: "", how: "sum", column: "" })} add="Add another" onChange={(sums) => put({ sums })}>
          {(s, change) => <><div class="row"><Select aria-label="What" value={s.how ?? "count"} options={HOWS} onChange={(how) => change({ how })} />{s.how !== "count" && <Text value={s.column ?? ""} onChange={(column) => change({ column: column.trim() })} placeholder="Column" aria-label="Column" />}</div><Text value={s.name} onChange={(name) => change({ name: name.trim() })} placeholder="Called" aria-label="Called" /></>}
        </Rows></Field>
      </>
    );
    case "join": return (
      <>
        <Field label="With this list"><Expression value={o.list ?? ""} onChange={(list) => put({ list })} placeholder="prices" /></Field>
        <div class="two"><Field label="Where this column"><Text value={o.key ?? ""} onChange={(key) => put({ key: key.trim() })} placeholder="hall" /></Field><Field label="is the other's"><Text value={o.other ?? ""} onChange={(other) => put({ other: other.trim() })} placeholder={o.key || "hall"} /></Field></div>
        <Field label="Rows that stay"><Select value={o.how ?? "left"} options={[["left", "All of the first list"], ["both", "Only those found in both"], ["missing", "Only those the other list doesn't have"]]} onChange={(how) => put({ how })} /></Field>
      </>
    );
    case "split": return <Field label="Column with a list in it" hint="The other columns are repeated for each entry."><Text value={o.columns?.[0] ?? ""} onChange={(v) => put({ columns: v.trim() ? [v.trim()] : [] })} placeholder="tags" /></Field>;
    default: return <Field label="Rows in each group" hint="Gives a list of lists, for services that take only so many at once."><Value value={String(o.count ?? "20")} onChange={(count) => put({ count })} /></Field>;
  }
}

export function DataStep({ d, set }: Part) {
  const ops: any[] = d.ops ?? [];
  const [open, setOpen] = useState(0);
  const move = (i: number, by: number) => { const next = [...ops]; [next[i], next[i + by]] = [next[i + by], next[i]]; set("ops", next); setOpen(i + by); };
  return (
    <>
      <Field label="List" hint={<>Rows from a table, a file, a database or an API, such as <code>rows</code> or <code>response.items</code></>}><Expression value={d.list ?? ""} onChange={(v) => set("list", v)} placeholder="rows" /></Field>
      <Field label="Then">
        <div class="stack tight">
          {ops.map((o, i) => (
            <div class="fold" key={i}>
              <div class="row">
                <button type="button" class="grow clip" aria-expanded={open === i} onClick={() => setOpen(open === i ? -1 : i)}>{i + 1}. {WORK.find((w) => w[0] === o.what)?.[1]}</button>
                <IconButton kind="bare" label="Up" disabled={!i} onClick={() => move(i, -1)}><ArrowUp size={14} /></IconButton>
                <IconButton kind="bare" label="Down" disabled={i === ops.length - 1} onClick={() => move(i, 1)}><ArrowDown size={14} /></IconButton>
              </div>
              {open === i && <div class="stack inner"><Work o={o} put={(part) => set("ops", ops.map((x, j) => (j === i ? { ...x, ...part } : x)))} /><div><Button kind="bad" onClick={() => set("ops", ops.filter((_, j) => j !== i))}>Remove</Button></div></div>}
            </div>
          ))}
          <div><Button onClick={(e) => menuUnder(e.currentTarget, WORK.map(([what, name]) => ({ label: name, run: () => { set("ops", [...ops, NEW[what]()]); setOpen(ops.length); } })))}>Add</Button></div>
        </div>
      </Field>
      <Field label="Store the list in"><VariableName value={d.var ?? ""} onChange={(v) => set("var", v)} /></Field>
    </>
  );
}

export function BatchStep({ d, set, doc }: Part) {
  const every = d.what !== "all";
  const flows = flowIds(doc).filter((f) => f !== MAIN);
  const chosen: string[] = d.flows ?? [];
  const output = doc.flows?.[d.flow]?.output;
  return (
    <>
      <Field label="Runs"><Select value={d.what ?? "each"} options={[["each", "One flow for every item of a list"], ["all", "Several flows, once each"]]} onChange={(v) => set("what", v)} /></Field>
      {every ? <>
        <Field label="List"><Expression value={d.list ?? ""} onChange={(v) => set("list", v)} placeholder="rows" /></Field>
        <Field label="Flow"><FlowPick doc={doc} value={d.flow ?? ""} onChange={(v) => set("flow", v)} /></Field>
        {d.flow && <div><Button onClick={() => { flow.value = d.flow; }}>Open {flowName(doc, d.flow)}</Button></div>}
        <Field label="The flow calls its item" hint={<>Use it there as <code>{`{{${d.item || "item"}}}`}</code></>}><VariableName value={d.item ?? "item"} onChange={(v) => set("item", v)} /></Field>
      </> : <Field label="Flows">
        {flows.length ? <div class="picks">{flows.map((f) => <button type="button" key={f} class={`btn ${chosen.includes(f) ? "on" : ""}`} aria-pressed={chosen.includes(f)} onClick={() => set("flows", chosen.includes(f) ? chosen.filter((x) => x !== f) : [...chosen, f])}>{flowName(doc, f)}</button>)}</div> : <p class="dim small">This bot has only one flow so far.</p>}
      </Field>}
      <Field label="Tell them as well" hint="Optional. They know this flow's variables anyway."><Assign items={d.values ?? []} onChange={(v) => set("values", v)} /></Field>
      <Field label="At the same time"><Num value={d.atOnce ?? 4} min={1} max={32} onChange={(v) => set("atOnce", v)} /></Field>
      <Field label="Store the results in" hint={<>{every ? "A list in the same order, with the result of each run." : "An object with the result of each flow, by its name or the name of its result."} When one of them fails, this step fails, and what the others found is there all the same.{every && d.flow && !output && <> Say in the flow's details which variable holds its result, or the list stays empty.</>}</>}><VariableName value={d.var ?? ""} onChange={(v) => set("var", v)} /></Field>
      <p class="dim small">Each one works on its own copy of the variables, so they can't get in each other's way.</p>
    </>
  );
}

export function ApproveStep({ d, path, set, doc }: Part) {
  const [open, setOpen] = useState("");
  const fields: any[] = d.fields ?? [];
  return (
    <>
      <Field label="Title"><Template value={d.title ?? ""} onChange={(v) => set("title", v)} placeholder="Group visit of {{school}}" /></Field>
      <Field label="What colleagues read" hint="Markdown works here."><Template rows={5} value={d.text ?? ""} onChange={(v) => set("text", v)} placeholder={"{{school}} would like to come on **{{date}}** with {{people}} students."} /></Field>
      <Field label="They can press" hint="Each is a path of its own. The first one needs all the answers below."><Rows<any> items={d.ways ?? []} min={1} blank={() => ({ id: uid(), name: "", about: "" })} add="Another button" onChange={(v) => set("ways", v)}>{(w, put) => <Text value={w.name} onChange={(name) => put({ name })} placeholder="Suggest another day" />}</Rows></Field>
      <Field label="They fill in" hint={fields.length ? undefined : "Optional. For what only a colleague knows, such as a room or a reason."}>
        <div class="stack tight">
          {fields.map((f, i) => {
            const at: Path = (...p) => path("fields", String(i), ...p);
            const put: Set = (key, value) => bot.change({ path: at(key), value });
            const id = f.id || String(i);
            return (
              <div class="fold" key={id}>
                <div class="row"><button type="button" class="grow clip" aria-expanded={open === id} onClick={() => setOpen(open === id ? "" : id)}><b class="clip">{pick(f.label, editing.value, doc) || f.var || "New question"}</b> <span class="dim small">{EXPECTS.find((e) => e[0] === (f.expect ?? "text"))?.[1] ?? "One of a list"}</span></button></div>
                {open === id && <div class="stack inner">
                  <Field label="Name"><Words rows={1} path={at("label")} value={f.label} placeholder="Room" /></Field>
                  <Answer d={f} path={at} set={put} doc={doc} />
                  <div><Button kind="bad" onClick={() => set("fields", fields.filter((_, j) => j !== i))}>Remove this question</Button></div>
                </div>}
              </div>
            );
          })}
          <div><Button onClick={() => { const id = uid(); set("fields", [...fields, { id, label: {}, text: {}, expect: "text", var: "", choices: [] }]); setOpen(id); }}>Add a question</Button></div>
        </div>
      </Field>
      <Field label="Waits at most"><div class="row"><div style="width:110px;flex:none"><Num value={d.wait ?? 2} min={0} max={10000} step={0.5} onChange={(v) => set("wait", v)} /></div><Select aria-label="Unit" value={d.unit ?? "days"} options={["minutes", "hours", "days"].map((u): [string, string] => [u, u])} onChange={(v) => set("unit", v)} /></div></Field>
      {(can.value.teams.length > 0 || d.team) && <Field label="Team"><Select value={d.team ?? ""} options={[["", "Anyone"], ...can.value.teams.map((t): [string, string] => [t, t])]} onChange={(v) => set("team", v)} /></Field>}
      <Field label="Also ask by email" hint="Optional. Whoever gets it can decide with the link inside, without an account."><Template value={d.mail ?? ""} onChange={(v) => set("mail", v)} placeholder="curator@example.org" /></Field>
      <Field label="A visitor is told meanwhile" hint="Optional."><Words rows={2} path={path("say")} value={d.say} placeholder="I'm asking my colleagues. One moment, please." /></Field>
      <Field label="Store the decision in" hint={<><code>{`{{${d.var || "decision"}.name}}`}</code> is the button, and <code>note</code> and <code>by</code> are there as well.</>}><VariableName value={d.var ?? ""} onChange={(v) => set("var", v)} /></Field>
    </>
  );
}

export function AnswerStep({ d, set }: Part) {
  return (
    <>
      <Field label="What the caller gets" hint={<>JSON with variables in it, a text, or a calculation such as <code>=rows</code>. Without this step, the caller gets the flow's result.</>}><Value rows={6} value={d.body ?? ""} onChange={(v) => set("body", v)} placeholder={'{ "ok": true, "number": "{{number}}" }'} /></Field>
      <Field label="Status" hint="200 means that all is well, 400 that the request was wrong, 404 that nothing was found."><Num value={d.status ?? 200} min={100} max={599} onChange={(v) => set("status", v)} /></Field>
      <More label="Headers"><Rows<any> items={d.headers ?? []} blank={() => ({ name: "", value: "" })} add="Add a header" onChange={(v) => set("headers", v)}>{(h, put) => <><Text value={h.name} onChange={(name) => put({ name })} placeholder="Content-Type" /><Template value={h.value} onChange={(value) => put({ value })} placeholder="text/html" /></>}</Rows></More>
      <p class="dim small">The flow goes on afterwards, so an answer can go out before slow work begins.</p>
    </>
  );
}

const MADE: [string, string][] = [["csv", "CSV"], ["xlsx", "Excel"], ["json", "JSON"], ["html", "Web page, from Markdown"], ["md", "Markdown"], ["txt", "Text"], ["base64", "What Base64 holds"]];

export function FileStep({ d, set }: Part) {
  const op = d.op ?? "read";
  const folders = <>A folder on the computer that runs OpenBot. An owner has to allow it under Settings, Safety.</>;
  return (
    <>
      <Field label="Does"><Select value={op} options={[["read", "Read a file"], ["make", "Make a file"], ["save", "Keep a file in a folder"], ["list", "List the files in a folder"]]} onChange={(v) => set("op", v)} /></Field>
      {(op === "read" || op === "save") && <Field label="File" hint={<>What a visitor sent (<code>{"{{file.url}}"}</code>), a web address, or a path in an allowed folder.</>}><Value value={d.file ?? ""} onChange={(v) => set("file", v)} placeholder="{{file.url}}" /></Field>}
      {op === "read" && <Field label="As" hint="Reads PDF, Word, PowerPoint, Excel, OpenDocument, CSV, JSON, XML, web pages and plain text."><Select value={d.form ?? ""} options={[["", "Whatever suits its kind"], ["text", "Text"], ["rows", "Rows, from CSV or Excel"], ["json", "JSON"], ["xml", "XML"], ["pages", "Pages with their text"], ["base64", "Base64"]]} onChange={(v) => set("form", v)} /></Field>}
      {op === "make" && <>
        <Field label="Kind"><Select value={d.kind ?? "csv"} options={MADE} onChange={(v) => set("kind", v)} /></Field>
        <Field label="Holds" hint={["csv", "xlsx"].includes(d.kind ?? "csv") ? <>Rows, such as <code>=rows</code></> : ["html", "md", "txt"].includes(d.kind) ? "Text with variables in it." : <>A value, such as <code>=response</code></>}><Value rows={["html", "md", "txt"].includes(d.kind) ? 8 : undefined} value={d.data ?? ""} onChange={(v) => set("data", v)} placeholder="=rows" /></Field>
      </>}
      {op !== "read" && op !== "list" && <Field label="Name"><Template value={d.name ?? ""} onChange={(v) => set("name", v)} placeholder="visits-{{today()}}" /></Field>}
      {op !== "read" && <Field label="Folder" hint={op === "list" ? folders : <>Optional. {folders} Empty keeps the file with the conversation, for sending or attaching it.</>}><Template value={d.folder ?? ""} onChange={(v) => set("folder", v)} placeholder="/home/museum/reports" /></Field>}
      {op === "list" && <Field label="Only names like" hint="Optional."><Text value={d.name ?? ""} onChange={(v) => set("name", v)} placeholder="*.csv" /></Field>}
      <Field label={op === "read" ? "Store what is in it in" : op === "list" ? "Store the list in" : "Store the file in"} hint={op === "read" ? undefined : op === "list" ? <>Each with <code>name</code>, <code>path</code>, <code>size</code> and <code>changed</code>, newest first.</> : <>Send it with a Message step: <code>{`file:{{${d.var || "report"}.url}}`}</code>, or attach <code>{d.var || "report"}</code> to an email.</>}><VariableName value={d.var ?? ""} onChange={(v) => set("var", v)} /></Field>
    </>
  );
}

export function SqlStep({ d, set }: Part) {
  const names = [...new Set([...String(d.query ?? "").replace(/'[^']*'|"[^"]*"|--.*/g, "").matchAll(/(?<!:):([A-Za-z_]\w*)/g)].map((m) => m[1]))];
  const values: any[] = d.values ?? [];
  const put = (name: string, value: string) => set("values", [...values.filter((v) => names.includes(v.var) && v.var !== name), { var: name, value }]);
  return (
    <>
      <Field label="Database"><ConnectionPick kind="database" value={d.server ?? ""} onChange={(v) => set("server", v)} /></Field>
      <Field label="Query" hint={<>Write <code>:name</code> where a value goes. Values are passed on separately, so nothing that a visitor writes can change the query.</>}><Text rows={7} value={d.query ?? ""} onChange={(v) => set("query", v)} placeholder={"SELECT title, starts, seats\nFROM shows\nWHERE day = :day AND seats >= :people"} /></Field>
      {names.length > 0 && <Field label="Values">{names.map((n) => <Field key={n} label={`:${n}`}><Value value={values.find((v) => v.var === n)?.value ?? ""} onChange={(v) => put(n, v)} placeholder={`{{${n}}}`} /></Field>)}</Field>}
      <Field label="Rows at most"><Num value={d.top ?? 1000} min={1} max={10000} onChange={(v) => set("top", v)} /></Field>
      <Field label="Store the rows in"><VariableName value={d.var ?? ""} onChange={(v) => set("var", v)} /></Field>
      <p class="dim small">Connections are read-only unless their settings say otherwise.</p>
    </>
  );
}

export function ToolStep({ d, set, doc }: Part) {
  const all = Object.entries(doc.tools ?? {}).sort((a, b) => (a[1].order ?? 0) - (b[1].order ?? 0));
  const tool = doc.tools?.[d.tool];
  if (!all.length) return <p class="note small">This bot has no tools yet. <a href={`#/bot/${doc.id}/tools`}>Add one</a> from a service, an OpenAPI description, a curl command or an MCP server.</p>;
  const inputs = Object.entries<any>(tool?.schema?.properties ?? {});
  const needed: string[] = tool?.schema?.required ?? [];
  const values: any[] = d.values ?? [];
  const put = (name: string, value: string) => set("values", [...values.filter((v) => v.var !== name), ...(value ? [{ var: name, value }] : [])]);
  return (
    <>
      <Field label="Tool"><Select value={d.tool ?? ""} options={all.map(([id, t]): [string, string] => [id, t.name || id])} onChange={(v) => set("tool", v)} /></Field>
      {tool && <div><Button onClick={() => go(`/bot/${doc.id}/tools/${d.tool}`)}><ExternalLink size={14} />Open {tool.name}</Button></div>}
      {tool?.about && <p class="dim small">{tool.about}</p>}
      {inputs.map(([name, rule]) => (
        <Field key={name} label={<>{name}{needed.includes(name) && <span class="err"> *</span>}</>} hint={rule?.description}>
          {rule?.enum ? <Select value={values.find((v) => v.var === name)?.value ?? ""} options={[["", ""], ...rule.enum.map((e: any): [string, string] => [String(e), String(e)])]} onChange={(v) => put(name, v)} />
            : <Value value={values.find((v) => v.var === name)?.value ?? ""} onChange={(v) => put(name, v)} placeholder={rule?.type === "array" || rule?.type === "object" ? `=${name}` : `{{${name}}}`} />}
        </Field>
      ))}
      <Field label="Store the result in"><VariableName value={d.var ?? ""} onChange={(v) => set("var", v)} /></Field>
      <More label="Keep parts of it"><Assign items={d.save ?? []} onChange={(v) => set("save", v)} placeholder="=response.price" /></More>
    </>
  );
}

/** Steps that ask something of the outside can fail, be tried again, and have an example answer. */
const TRIES = new Set(["api", "tool", "sql", "file", "email", "ai", "knowledge", "agent", "code", "table", "batch"]);

/** What every step has: a remark, being off, trying again, and an example answer. */
export function NodeSettings({ n }: { n: Node; doc: Bot }) {
  const put = (key: string, value: unknown) => bot.change({ path: ["nodes", n.id, key], value });
  const tries = TRIES.has(n.type);
  const used = [n.off && "off", n.note && "a remark", !!n.retry?.times && `${n.retry.times} more ${n.retry.times === 1 ? "try" : "tries"}`, n.pin !== undefined && n.pin !== null && "an example answer"].filter(Boolean);
  return (
    <details class="part" open={!!n.off || undefined}>
      <summary class="dim">Settings of this step{used.length > 0 && <span class="small">: {used.join(", ")}</span>}</summary>
      <div class="stack" style="padding-top:14px">
        <Toggle label="Switched off" hint="The flow walks past it on its first path." value={!!n.off} onChange={(v) => put("off", v || undefined)} />
        {tries && <Field label="When it fails, try again" hint="Also when a service answers that it is busy or broken. A pinned example is never asked again."><div class="row"><div style="width:92px;flex:none"><Num value={n.retry?.times ?? 0} min={0} max={20} onChange={(times) => put("retry", times ? { times, wait: n.retry?.wait ?? 2 } : undefined)} /></div><span class="dim small">times, after</span><div style="width:92px;flex:none"><Num value={n.retry?.wait ?? 2} min={0} max={600} step={0.5} onChange={(wait) => put("retry", { times: n.retry?.times || 1, wait })} /></div><span class="dim small">seconds</span></div></Field>}
        {tries && n.type !== "agent" && <Field label="Example answer" hint="While you try the bot out, the step gives this instead of doing its work: for services that cost money, or aren't there yet. The published bot never uses it."><Json rows={4} value={n.pin} onChange={(v) => put("pin", v ?? undefined)} placeholder={n.type === "api" ? '{ "status": 200, "body": { "price": 95 } }' : '[{ "name": "Asha" }]'} /></Field>}
        <Field label="Remark" hint="For colleagues. Shown when they point at the step."><Text rows={2} value={n.note ?? ""} onChange={(v) => put("note", v || undefined)} /></Field>
      </div>
    </details>
  );
}
