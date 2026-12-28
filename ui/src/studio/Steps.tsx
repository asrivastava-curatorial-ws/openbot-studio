import { ArrowDown, ArrowUp } from "lucide-preact";
import type { ComponentChildren } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { bot } from "../lib/doc";
import { get, post } from "../lib/net";
import type { Bot, Node } from "../lib/types";
import { Button, Field, IconButton, Num, Select, Text, Toggle, uid } from "../lib/ui";
import { Assign, ConnectionPick, Expression, FlowPick, Labels, Lines, Media, Params, Range, Rows, Template, TextList, Value, VariableName, Words } from "./fields";
import { flowName, flowOf, pick, variables } from "./nodes";
import { can, editing, flow, hasModel, isOwner, MAIN, tables } from "./state";
import { AgentStep, AnswerStep, ApproveStep, BatchStep, DataStep, FileStep, PauseStep, SqlStep, ToolStep } from "./Work";

export type Path = (...p: string[]) => string[];
export type Set = (key: string, value: unknown) => void;
export interface Part { d: any; path: Path; set: Set; doc: Bot }

export const More = ({ children, label = "More" }: { children: ComponentChildren; label?: string }) => <details><summary class="dim">{label}</summary><div class="stack" style="padding-top:12px">{children}</div></details>;

export function Form({ n, doc }: { n: Node; doc: Bot }) {
  const d = n.data ?? {};
  const path: Path = (...p) => ["nodes", n.id, "data", ...p];
  const set: Set = (key, value) => bot.change({ path: path(key), value });
  const p: Part = { d, path, set, doc };
  switch (n.type) {
    case "start": return flowOf(n) === MAIN
      ? <p class="dim">Drag from the dot to the first step.{doc.languages.length > 1 && " The conversation starts in the visitor's language when the bot speaks it."}</p>
      : <StartStep {...p} />;
    case "message": return (
      <>
        <Field label="Says" hint={d.texts?.length > 1 ? "One of these is picked at random each time." : undefined}>
          <Rows items={(d.texts ?? [{}]) as any[]} min={1} blank={() => ({})} add="Another way to say it" onChange={(v) => set("texts", v)}>
            {(t, _, i) => <Words path={path("texts", String(i))} value={t} placeholder="Hello! How can I help?" />}
          </Rows>
        </Field>
        <Field label="Shows"><Media value={d.image ?? ""} onChange={(v) => set("image", v)} /></Field>
        {d.image && <Field label="What it shows" hint="Read aloud to people who can't see it, and shown when it can't be loaded."><Words rows={1} path={path("alt")} value={d.alt} /></Field>}
        <Field label="Links" hint={d.links?.length ? "Buttons that open a web page, start a call (tel:) or an email (mailto:)." : undefined}>
          <Rows<any> items={d.links ?? []} blank={() => ({ label: {}, url: "" })} add="Add a link button" onChange={(v) => set("links", v)}>
            {(l, put, i) => <><Words rows={1} path={path("links", String(i), "label")} value={l.label} placeholder="Buy tickets" /><Template value={l.url} onChange={(url) => put({ url })} placeholder="https://example.org/tickets" /></>}
          </Rows>
        </Field>
      </>
    );
    case "question": return <Question {...p} />;
    case "form": return <FormStep {...p} />;
    case "route": return <Topics {...p} />;
    case "condition": return (
      <Field label="Paths" hint={<>The first one that is true is taken. Examples: <code>age &gt;= 18</code> <code>contains(last, "ticket")</code> <code>open</code> <code>channel == "whatsapp"</code></>}>
        <Rows<any> items={d.branches ?? []} min={1} blank={() => ({ id: uid(), label: "", expr: "" })} add="Another path" onChange={(v) => set("branches", v)}>
          {(b: any, put) => <>
            <Expression value={b.expr} onChange={(expr) => put({ expr })} placeholder="age >= 18" />
            <Text value={b.label} onChange={(label) => put({ label })} placeholder="Name on the canvas (optional)" />
          </>}
        </Rows>
      </Field>
    );
    case "set": return <Field label="Values" hint={<>Start with <code>=</code> to calculate, such as <code>=score + 1</code>. Set <code>lang</code> to a language code to switch language, or <code>contact.city</code> to remember something for the next visit.</>}><Assign items={d.items ?? []} onChange={(v) => set("items", v)} /></Field>;
    case "split": return (
      <Field label="Ways" hint="Each visitor is sent down one of these by chance, in these shares. “Results” shows which one led to more counted results.">
        <Rows<any> items={d.ways ?? []} min={2} blank={() => ({ id: uid(), label: String.fromCharCode(65 + (d.ways?.length ?? 0)), share: 50 })} add="Another way" onChange={(v) => set("ways", v)}>
          {(w, put) => <div class="row"><Text value={w.label} onChange={(label) => put({ label })} aria-label="Name" /><div style="width:92px;flex:none"><Num value={w.share} min={0} max={1000} onChange={(share) => put({ share })} /></div></div>}
        </Rows>
      </Field>
    );
    case "loop": return (
      <>
        <Field label="Goes through" hint={<>A list, such as the rows a Table step found: <code>rows</code></>}><Expression value={d.list ?? ""} onChange={(v) => set("list", v)} placeholder="rows" /></Field>
        <Field label="Calls each one" hint={<>Use it in the steps that follow: <code>{`{{${d.item || "item"}.name}}`}</code></>}><VariableName value={d.item ?? "item"} onChange={(v) => set("item", v)} /></Field>
        <Field label="Counts them in" hint="Optional. Starts at 1."><VariableName value={d.index ?? ""} onChange={(v) => set("index", v)} /></Field>
        <p class="dim small">Connect “For each one” to the steps to repeat. When their last step leads nowhere, the next item comes.</p>
      </>
    );
    case "pause": return <PauseStep {...p} />;
    case "agent": return <AgentStep {...p} />;
    case "data": return <DataStep {...p} />;
    case "batch": return <BatchStep {...p} />;
    case "approve": return <ApproveStep {...p} />;
    case "answer": return <AnswerStep {...p} />;
    case "file": return <FileStep {...p} />;
    case "sql": return <SqlStep {...p} />;
    case "tool": return <ToolStep {...p} />;
    case "code": return <CodeStep {...p} />;
    case "flow": return <CallStep {...p} />;
    case "later": return <LaterStep {...p} />;
    case "table": return <TableStep {...p} />;
    case "email": return <EmailStep {...p} />;
    case "track": return (
      <>
        <Field label="What to count" hint="Shown under Results, and sent to webhooks that ask for it."><Text value={d.name ?? ""} onChange={(v) => set("name", v)} placeholder="Tour booked" /></Field>
        <Field label="Details to keep with it"><Assign items={d.values ?? []} onChange={(v) => set("values", v)} placeholder="=group_size" /></Field>
      </>
    );
    case "ai": return <AiStep {...p} />;
    case "knowledge": return (
      <>
        <Starts value={d.start} onChange={(v) => set("start", v)} />
        <Field label="Look for"><Template value={d.query ?? ""} onChange={(v) => set("query", v)} placeholder="{{last}}" /></Field>
        <Toggle label="Say the best sentence" hint="Off: only store what was found, for a later step." value={d.say !== false} onChange={(v) => set("say", v)} />
        <Field label="Store what was found in"><VariableName value={d.var ?? ""} onChange={(v) => set("var", v)} /></Field>
        <Range label="How sure it must be" value={d.minScore ?? 0.35} onChange={(v) => set("minScore", v)} low="Answers more" high="Fewer mistakes" />
        <Field label="Only documents labelled" hint="Separate labels with commas. You set them on the Documents page."><Labels value={d.labels ?? []} onChange={(v) => set("labels", v)} /></Field>
      </>
    );
    case "api": return <ApiStep {...p} />;
    case "handoff": return (
      <>
        <Field label="Says while calling someone" hint="Empty uses the standard text for the language."><Words path={path("text")} value={d.text} rows={2} /></Field>
        <Field label="Note for your staff"><Template value={d.note ?? ""} onChange={(v) => set("note", v)} rows={2} placeholder="{{name}} asks about a group visit" /></Field>
        {(can.value.teams.length > 0 || d.team) && <Field label="Team"><Select value={d.team ?? ""} options={[["", "Anyone"], ...can.value.teams.map((t): [string, string] => [t, t])]} onChange={(v) => set("team", v)} /></Field>}
        <Field label="Give up after (seconds)" hint="If nobody has replied by then, the “Nobody replied” path is taken."><Num value={d.timeout ?? 120} min={10} max={86400} onChange={(v) => set("timeout", v)} /></Field>
        <Toggle label="Only during opening hours" hint="At other times the “Nobody replied” path is taken at once. Set the hours under “About this bot”." value={!!d.inHours} onChange={(v) => set("inHours", v)} />
      </>
    );
    case "end": return (
      <>
        <Field label="Says goodbye" hint="Optional."><Words path={path("text")} value={d.text} rows={2} /></Field>
        {flowOf(n) !== MAIN && <>
          <Toggle label="Go back to the flow that ran this one" hint="Off: the whole conversation ends here." value={!!d.back} onChange={(v) => set("back", v)} />
          {d.back && <Field label="Name of this way out" hint="Optional. The step that runs this flow gets a path of its own for each name, such as “booked” and “cancelled”."><Text value={d.exit ?? ""} onChange={(v) => set("exit", v)} /></Field>}
        </>}
        {!d.back && <Field label="In automations, counts as failed because" hint="Optional. Runs that end here are then listed as failed, for this reason."><Template value={d.failed ?? ""} onChange={(v) => set("failed", v)} placeholder="No rows for {{date}}" /></Field>}
      </>
    );
    default: return null;
  }
}

function StartStep({ d, set, doc }: Part) {
  return (
    <>
      <Field label="Starts">
        <Select value={d.on ?? ""} onChange={(v) => set("on", v)}
          options={[["", "Only when a step runs it"], ["phrases", "Whenever a visitor says something like…"], ["event", "When something happens elsewhere"], ["idle", "When the visitor has gone quiet"]]} />
      </Field>
      {d.on === "phrases" && <>
        <Field label="Phrases" hint="One per line, in every language of the bot. It listens for these during the whole conversation, such as “cancel”, “start over” or “talk to a person”.">
          <Lines rows={6} value={d.phrases ?? []} onChange={(v) => set("phrases", v)} placeholder={"I want to talk to a person\nಸಿಬ್ಬಂದಿಯೊಂದಿಗೆ ಮಾತನಾಡಬೇಕು"} />
        </Field>
      </>}
      {d.on === "event" && <Field label="Name of the event" hint={<>Another program sends it to <code>/api/v1/sessions/…/events</code> with an API key, such as a payment that went through. What it sends along is in <code>event</code>.</>}><Text value={d.event ?? ""} onChange={(v) => set("event", v.trim())} placeholder="payment_done" /></Field>}
      {d.on === "idle" && <Field label="After this many seconds of silence" hint="Only while the bot waits for an answer, and once per question."><Num value={d.after ?? 60} min={5} max={86400} onChange={(v) => set("after", v)} /></Field>}
      {!!d.on && <Toggle label="Afterwards, go back to where the visitor was" hint="The question they were at is asked again. Off: the conversation goes on from here." value={d.resume !== false} onChange={(v) => set("resume", v)} />}
      <p class="dim small">Drag from the dot to the first step of this flow. {doc.languages.length > 1 && "Texts go in every language, as in the main flow."}</p>
    </>
  );
}

export const EXPECTS: [string, string][] = [
  ["text", "Anything"], ["choice", "One of these choices"], ["choices", "Several of these choices"], ["yesno", "Yes or no"], ["number", "A number"], ["date", "A date"], ["time", "A time of day"], ["phone", "A phone number"], ["email", "An email address"],
  ["url", "A web address"], ["rating", "A rating"], ["file", "A picture or a file"], ["location", "A place on the map"],
];

/** The parts that a question on its own and a question in a form share. */
export function Answer({ d, path, set, doc }: Part) {
  const lists = Object.entries(doc.entities ?? {}).filter(([, e]) => e.name.trim()).map(([id, e]): [string, string] => [`entity:${id}`, `One of the list “${e.name}”`]);
  const kind = d.expect ?? "text";
  const picks = kind === "choice" || kind === "choices";
  return (
    <>
      <Field label="Expects"><Select value={kind} onChange={(v) => set("expect", v)} options={[...EXPECTS, ...lists]} /></Field>
      {picks && <>
        <Field label="Choices">
          <Rows<any> items={d.choices ?? []} blank={() => ({ id: uid(), label: {}, value: "", synonyms: [] })} add="Add a choice" onChange={(v) => set("choices", v)}>
            {(c: any, put, i) => <>
              <Words rows={1} path={path("choices", String(i), "label")} value={c.label} placeholder="Button text" />
              <details><summary class="small dim">Other words, picture and conditions</summary>
                <div class="stack tight" style="padding-top:8px">
                  <Lines rows={2} value={c.synonyms ?? []} onChange={(synonyms) => put({ synonyms })} placeholder={"Other words that mean this\none per line, in any language"} />
                  <Text value={c.value ?? ""} onChange={(value) => put({ value })} placeholder="Store this instead of the button text" />
                  <Words rows={1} path={path("choices", String(i), "note")} value={c.note} placeholder="A line under the button text" />
                  <Media kinds="image" value={c.image ?? ""} onChange={(image) => put({ image })} />
                  <Expression value={c.when ?? ""} onChange={(when) => put({ when })} placeholder="Only offered when… (age >= 60)" />
                </div>
              </details>
            </>}
          </Rows>
        </Field>
        <Field label="Shown as"><Select value={d.show ?? ""} onChange={(v) => set("show", v)} options={[["", "Buttons"], ["list", "A list"], ["cards", "Cards with pictures"]]} /></Field>
        <More label="Take the choices from a list">
          <Field label="List" hint={<>Rows that a Table or API step stored, such as <code>rows</code></>}><Expression value={d.list ?? ""} onChange={(v) => set("list", v)} placeholder="rows" /></Field>
          {d.list && <>
            <Field label="Column on the button" hint={doc.languages.length > 1 ? <>For other languages, add columns such as <code>{`${d.listLabel || "name"}_${doc.languages.find((l) => l !== doc.defaultLanguage) ?? "hi"}`}</code> to the table. What was shown is in <code>{`${d.var || "answer"}.label`}</code>.</> : undefined}><Text value={d.listLabel ?? ""} onChange={(v) => set("listLabel", v)} placeholder="title" /></Field>
            <Field label="Column to store" hint="Empty stores the whole row."><Text value={d.listValue ?? ""} onChange={(v) => set("listValue", v)} placeholder="id" /></Field>
            <Field label="Column under the button text"><Text value={d.listNote ?? ""} onChange={(v) => set("listNote", v)} placeholder="price" /></Field>
            <Field label="Column with the picture"><Text value={d.listImage ?? ""} onChange={(v) => set("listImage", v)} placeholder="picture" /></Field>
          </>}
        </More>
      </>}
      {kind === "rating" && <Field label="Shown as"><Select value={d.show ?? ""} onChange={(v) => set("show", v)} options={[["", "Stars"], ["faces", "Faces"], ["numbers", "Numbers"]]} /></Field>}
      {["number", "date", "time", "rating"].includes(kind) && (
        <div class="two">
          <Field label={kind === "rating" ? "Lowest" : "At least"}><Text value={d.min ?? ""} onChange={(v) => set("min", v)} placeholder={kind === "date" ? "=today()" : kind === "time" ? "10:00" : kind === "rating" ? "1" : "1"} /></Field>
          <Field label={kind === "rating" ? "Highest" : "At most"}><Text value={d.max ?? ""} onChange={(v) => set("max", v)} placeholder={kind === "date" ? '=add_days(today(), 60)' : kind === "time" ? "17:30" : kind === "rating" ? "5" : "50"} /></Field>
        </div>
      )}
      {kind === "file" && <Field label="Accepts"><Select value={d.accept ?? "image"} onChange={(v) => set("accept", v)} options={[["image", "Pictures only"], ["any", "Any file"]]} /></Field>}
      <Field label="Remember the answer as"><VariableName value={d.var ?? ""} onChange={(v) => set("var", v)} placeholder="name" /></Field>
      {kind === "text" && <Field label="Must match" hint="Optional regular expression, such as ^[0-9]{6}$ for a PIN code."><Text value={d.pattern ?? ""} onChange={(v) => set("pattern", v)} /></Field>}
      {kind === "text" && <Toggle label="The message that led here may be the answer" hint="When it has more than three words, such as “the lift is stuck on the second floor”. Not for names." value={!!d.fromMessage} onChange={(v) => set("fromMessage", v)} />}
      <Toggle label="May be skipped" value={!!d.optional} onChange={(v) => set("optional", v)} />
      <Field label="Says when the answer doesn't fit" hint="Empty uses the standard text for the language."><Words path={path("retry")} value={d.retry} rows={2} /></Field>
      <Field label="Asks again at most"><Num value={d.maxRetries ?? 2} min={0} max={20} onChange={(v) => set("maxRetries", v)} /></Field>
    </>
  );
}

/** Kinds of answers that can be told from everything else in a message. */
const CLEAR = /^(number|date|time|phone|email|choices?|entity:.*)$/;

function Question(p: Part) {
  return (
    <>
      <Field label="Asks"><Words path={p.path("text")} value={p.d.text} rows={2} placeholder="What is your name?" /></Field>
      <Answer {...p} />
      {CLEAR.test(p.d.expect ?? "text") && <Toggle label="Don't ask what the visitor has said already" hint="After “two seats for tomorrow”, a question for the day is passed." value={!!p.d.skipKnown} onChange={(v) => p.set("skipKnown", v)} />}
    </>
  );
}

function FormStep({ d, path, set, doc }: Part) {
  const [open, setOpen] = useState("");
  const fields: any[] = d.fields ?? [];
  const move = (i: number, by: number) => {
    const next = [...fields];
    [next[i], next[i + by]] = [next[i + by], next[i]];
    set("fields", next);
  };
  return (
    <>
      <Field label="Says first" hint="Optional."><Words path={path("text")} value={d.text} rows={2} placeholder="Let's book your visit." /></Field>
      <Field label="Questions" hint="Someone who writes “two tickets for Friday at five” has answered three of them, and is only asked for the rest.">
        <div class="stack tight">
          {fields.map((f, i) => {
            const at: Path = (...p) => path("fields", String(i), ...p);
            const put: Set = (key, value) => bot.change({ path: at(key), value });
            const name = pick(f.label, editing.value, doc) || f.var || pick(f.text, editing.value, doc) || "New question";
            return (
              <div class="fold" key={f.id || i}>
                <div class="row">
                  <button type="button" class="grow clip" aria-expanded={open === (f.id || String(i))} onClick={() => setOpen(open === (f.id || String(i)) ? "" : f.id || String(i))}><b class="clip">{name}</b> <span class="dim small">{EXPECTS.find((e) => e[0] === (f.expect ?? "text"))?.[1] ?? "One of a list"}</span></button>
                  <IconButton kind="bare" label="Up" disabled={!i} onClick={() => move(i, -1)}><ArrowUp size={14} /></IconButton>
                  <IconButton kind="bare" label="Down" disabled={i === fields.length - 1} onClick={() => move(i, 1)}><ArrowDown size={14} /></IconButton>
                </div>
                {open === (f.id || String(i)) && (
                  <div class="stack inner">
                    <Field label="Asks"><Words path={at("text")} value={f.text} rows={2} placeholder="How many people are coming?" /></Field>
                    <Field label="Short name" hint="Used when the answers are read back."><Words rows={1} path={at("label")} value={f.label} placeholder="People" /></Field>
                    <Answer d={f} path={at} set={put} doc={doc} />
                    <Field label="Only ask when" hint="Optional."><Expression value={f.when ?? ""} onChange={(v) => put("when", v)} placeholder='visit == "group"' /></Field>
                    <div><Button kind="bad" onClick={() => set("fields", fields.filter((_, j) => j !== i))}>Remove this question</Button></div>
                  </div>
                )}
              </div>
            );
          })}
          <div><Button onClick={() => { const id = uid(); set("fields", [...fields, { id, label: {}, text: {}, expect: "text", var: "", choices: [] }]); setOpen(id); }}>Add a question</Button></div>
        </div>
      </Field>
      <Toggle label="Read the answers back and ask whether they are right" value={!!d.confirm} onChange={(v) => set("confirm", v)} />
      <Toggle label="Let the AI model find answers in longer messages" hint={hasModel.value ? undefined : "No model is set up yet. Dates, numbers, times and choices are found without one."} value={!!d.useAi} onChange={(v) => set("useAi", v)} />
      <Field label="Also store all answers together in"><VariableName value={d.var ?? ""} onChange={(v) => set("var", v)} /></Field>
    </>
  );
}

function Topics({ d, path, set, doc }: Part) {
  const lists = Object.values(doc.entities ?? {}).map((e) => e.name).filter(Boolean);
  return (
    <>
      <Toggle label="Wait for a message first" hint="Off: sort the message that is already there." value={d.wait !== false} onChange={(v) => set("wait", v)} />
      {d.wait !== false && <>
        <Field label="Asks" hint="Optional."><Words path={path("text")} value={d.text} rows={2} placeholder="What would you like to know?" /></Field>
        <Field label="Suggestions" hint={d.suggest?.length ? "Shown as buttons. Pressing one says it." : undefined}><TextList path={path("suggest")} value={d.suggest ?? []} add="Suggest a question" placeholder="When are you open?" /></Field>
      </>}
      <Field label="Topics" hint={<>A few example phrases each, one per line. Typing mistakes and other word orders are understood.{can.value.meaning ? " Other wordings and languages are matched by meaning." : <> Install the “Meaning” model under Voice and models, and phrases in one language also match the others.</>}{lists.length > 0 && <> Write <code>@{lists[0]}</code> where a name from that list can stand.</>}</>}>
        <Rows<any> items={d.intents ?? []} min={1} blank={() => ({ id: uid(), label: "", phrases: [] })} add="Another topic" onChange={(v) => set("intents", v)}>
          {(t: any, put) => <>
            <Text value={t.label} onChange={(label) => put({ label })} placeholder="Opening hours" />
            <Lines value={t.phrases ?? []} onChange={(phrases) => put({ phrases })} placeholder={"when are you open\nopening times\nಯಾವಾಗ ತೆರೆಯುತ್ತದೆ"} />
          </>}
        </Rows>
      </Field>
      <Range label="How sure it must be" value={d.threshold ?? 0.55} onChange={(v) => set("threshold", v)} low="Matches more" high="Fewer mistakes" />
      <Toggle label="Ask the AI model when unsure" hint={hasModel.value ? undefined : "No model is set up yet. Topics work without one."} value={!!d.useAi} onChange={(v) => set("useAi", v)} />
    </>
  );
}

function AiStep({ d, path, set, doc }: Part) {
  const flows = Object.keys(doc.flows ?? {}).filter((f) => f !== MAIN);
  const chosen: string[] = d.flows ?? [];
  // Outside of the main flow it is seldom about what a visitor said last.
  const apart = flow.value !== MAIN;
  const passing = <>
    <Field label="Answers this" hint={LAST}><Template value={d.input ?? "{{last}}"} onChange={(v) => set("input", v)} /></Field>
    <Field label="Store the answer in"><VariableName value={d.var ?? ""} onChange={(v) => set("var", v)} /></Field>
  </>;
  return (
    <>
      {!hasModel.value && <p class="note small">No AI model is running yet. Until one is, this step quotes your documents. {isOwner.value && <a href="#/settings/ai">Set up a model</a>}</p>}
      <Field label="Instructions"><Template value={d.instructions ?? ""} onChange={(v) => set("instructions", v)} rows={4} placeholder="Explain exhibits to school children in two or three short sentences." /></Field>
      {apart && passing}
      <Starts value={d.start} onChange={(v) => set("start", v)} />
      <Toggle label="Use the documents" value={d.useKnowledge !== false} onChange={(v) => set("useKnowledge", v)} />
      {d.useKnowledge !== false && <Toggle label="Only answer from the documents" hint="When they don't have the answer, the “Couldn't answer” path is taken instead of guessing." value={!!d.grounded} onChange={(v) => set("grounded", v)} />}
      <Toggle label="Keep chatting" hint="Goes on answering until the visitor says goodbye." value={!!d.keepGoing} onChange={(v) => set("keepGoing", v)} />
      {d.keepGoing && <>
        <Field label="Also stop at these words" hint="Goodbyes in every language are already known."><Lines rows={2} value={(d.exits ?? []) as string[]} onChange={(v) => set("exits", v)} placeholder="back to menu" /></Field>
        <Field label="Suggestions"><TextList path={path("suggest")} value={d.suggest ?? []} add="Suggest a question" placeholder="Tell me about the steam engine" /></Field>
      </>}
      <Field label="Flows it may run" hint={flows.length ? "The model decides when to run them, from their names and descriptions, and tells the visitor the result." : "Add other flows to this bot, such as “Book a tour”, and the model can run them by itself."}>
        {flows.length > 0 && <div class="picks">{flows.map((f) => <button type="button" key={f} class={`btn ${chosen.includes(f) ? "on" : ""}`} aria-pressed={chosen.includes(f)} onClick={() => set("flows", chosen.includes(f) ? chosen.filter((x) => x !== f) : [...chosen, f])}>{flowName(doc, f)}</button>)}</div>}
      </Field>
      <Field label="Says when there is no answer" hint="Empty uses the standard text for the language."><Words path={path("fallback")} value={d.fallback} rows={2} /></Field>
      <Field label="Answer in parts" hint={d.results?.length ? <>The answer is then a value with these parts, such as <code>{`{{${d.var || "answer"}.${d.results[0].name || "city"}}}`}</code>, instead of a sentence.</> : "For sorting, summarising or finding something in a text: say what you want to know, and get exactly that."}><Params value={d.results ?? []} onChange={(v) => set("results", v)} add="Add a part" placeholder="mood" about="How the visitor feels" /></Field>
      <More>
        {!apart && passing}
        <ModelPick server={d.server ?? ""} model={d.model ?? ""} set={set} />
        <Field label="Longest answer (tokens)" hint="0 is automatic: for visitors what the bot's settings allow, otherwise 4000."><Num value={d.maxTokens ?? 0} min={0} max={64000} step={100} onChange={(v) => set("maxTokens", v)} /></Field>
        <Field label="Pictures to look at" hint="Optional. For models that can see: a picture that a visitor sent, or a list of them."><Expression value={d.pictures ?? ""} onChange={(v) => set("pictures", v)} placeholder="file" /></Field>
        <Toggle label="Say the answer" hint="Off: only store it, for a later step." value={d.say !== false} onChange={(v) => set("say", v)} />
        <Field label="Only documents labelled"><Labels value={d.labels ?? []} onChange={(v) => set("labels", v)} /></Field>
        <Field label="Passages to read from the documents"><Num value={d.top ?? 4} min={1} max={12} onChange={(v) => set("top", v)} /></Field>
        <Field label="Earlier messages to remember"><Num value={d.history ?? 8} min={0} max={40} onChange={(v) => set("history", v)} /></Field>
      </More>
    </>
  );
}

/** Which model a step or an agent uses. */
export function ModelPick({ server, model, set }: { server: string; model: string; set: Set }) {
  const several = can.value.connections.filter((c) => c.kind === "chat").length > 1 || !!server;
  return (
    <>
      {several && <Field label="Model server"><ConnectionPick kind="chat" value={server} none="The one chosen in Settings" onChange={(v) => set("server", v)} /></Field>}
      <Field label="Model" hint="Empty uses the one chosen in Settings."><ModelName server={server} value={model} onChange={(v) => set("model", v)} /></Field>
    </>
  );
}

const known: Record<string, string[]> = {};

/** A model by its name, with those that the server has to choose from. */
export function ModelName({ server, value, onChange }: { server: string; value: string; onChange: (v: string) => void }) {
  const [list, setList] = useState<string[]>(known[server] ?? []);
  const ask = () => { if (!known[server]) get(`/api/models/of?server=${encodeURIComponent(server)}`).then((r) => { known[server] = r; setList(r); }, () => {}); else setList(known[server]); };
  return <div onFocusCapture={ask}><Text value={value} onChange={(v) => onChange(v.trim())} list={`models-${server}`} placeholder="" /><datalist id={`models-${server}`}>{list.map((m) => <option key={m} value={m} />)}</datalist></div>;
}

function ApiStep({ d, set }: Part) {
  return (
    <>
      <Field label="Address">
        <div class="row">
          <div style="width:104px;flex:none"><Select aria-label="Method" value={d.method ?? "GET"} options={["GET", "POST", "PUT", "PATCH", "DELETE"].map((m): [string, string] => [m, m])} onChange={(v) => set("method", v)} /></div>
          <div class="grow"><Template secret value={d.url ?? ""} onChange={(v) => set("url", v)} placeholder="http://localhost:3000/shows?date={{date}}" /></div>
        </div>
      </Field>
      <Field label="Headers" hint={<>Keep passwords and keys under Settings, Keys and passwords, and use them as <code>{"{{secret.name}}"}</code>.</>}>
        <Rows<any> items={d.headers ?? []} blank={() => ({ name: "", value: "" })} add="Add a header" onChange={(v) => set("headers", v)}>
          {(h: any, put) => <><Text value={h.name} onChange={(name) => put({ name })} placeholder="Name" /><Template secret value={h.value} onChange={(value) => put({ value })} placeholder="Value" /></>}
        </Rows>
      </Field>
      {(d.method ?? "GET") !== "GET" && <Field label="Body" hint="Usually JSON. Variables are filled in safely."><Template secret value={d.body ?? ""} onChange={(v) => set("body", v)} rows={5} placeholder={'{ "name": "{{name}}" }'} /></Field>}
      <Field label="Keep from the answer" hint={<><code>=response.shows[0].time</code> reads JSON; <code>=status</code> is the result code.</>}><Assign items={d.save ?? []} onChange={(v) => set("save", v)} placeholder="=response.price" /></Field>
      <Field label="Give up after (seconds)"><Num value={d.timeout ?? 10} min={1} max={120} onChange={(v) => set("timeout", v)} /></Field>
    </>
  );
}

function CodeStep({ d, set }: Part) {
  return (
    <>
      <Field label="JavaScript" hint={<>Read and change <code>vars</code>; <code>last</code>, <code>lang</code> and <code>secret</code> are there too. What it returns is <code>result</code> below. It can't reach the network or files.</>}>
        <CodeBox value={d.code ?? ""} onChange={(v) => set("code", v)} />
      </Field>
      <Field label="Keep from the result"><Assign items={d.save ?? []} onChange={(v) => set("save", v)} placeholder="=result.total" /></Field>
      <Field label="Give up after (seconds)"><Num value={d.timeout ?? 5} min={1} max={30} onChange={(v) => set("timeout", v)} /></Field>
    </>
  );
}

/** A text box for code: Tab indents, lines are numbered, and mistakes are pointed out. */
export function CodeBox({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const [error, setError] = useState("");
  const numbers = useRef<HTMLPreElement>(null);
  const area = useRef<HTMLTextAreaElement>(null);
  useEffect(() => { const el = area.current; if (el && el.value !== value && document.activeElement !== el) el.value = value; }, [value]);
  useEffect(() => {
    if (!value.trim()) return setError("");
    const timer = setTimeout(() => post("/api/expression", { code: value }).then((r) => setError(r.error ?? ""), () => {}), 500);
    return () => clearTimeout(timer);
  }, [value]);
  const lines = value.split("\n").length;
  const key = (e: KeyboardEvent) => {
    const el = e.currentTarget as HTMLTextAreaElement;
    const put = (text: string) => { el.setRangeText(text, el.selectionStart, el.selectionEnd, "end"); onChange(el.value); e.preventDefault(); };
    if (e.key === "Tab" && !e.shiftKey) put("  ");
    if (e.key === "Enter") put(`\n${/^\s*/.exec(el.value.slice(0, el.selectionStart).split("\n").pop()!)![0]}${/[{[(]\s*$/.test(el.value.slice(0, el.selectionStart)) ? "  " : ""}`);
  };
  return (
    <div class="stack tight" style="gap:4px">
      <div class={`codebox ${error ? "wrong" : ""}`}>
        <pre ref={numbers} aria-hidden="true">{Array.from({ length: lines }, (_, i) => i + 1).join("\n")}</pre>
        <textarea ref={area} defaultValue={value} spellcheck={false} rows={Math.min(24, Math.max(8, lines + 1))} aria-label="JavaScript" placeholder={"vars.total = vars.adults * 95 + vars.children * 45;\nreturn { total: vars.total };"}
          onInput={(e) => onChange(e.currentTarget.value)} onKeyDown={key} onScroll={(e) => { if (numbers.current) numbers.current.scrollTop = e.currentTarget.scrollTop; }} />
      </div>
      {error && <span class="small err">{error}</span>}
    </div>
  );
}

function CallStep({ d, set, doc }: Part) {
  const info = doc.flows?.[d.flow];
  const values: any[] = d.values ?? [];
  const inputs = info?.inputs ?? [];
  const put = (name: string, value: string) => set("values", [...values.filter((v) => v.var !== name), { var: name, value }]);
  return (
    <>
      <Field label="Flow"><FlowPick doc={doc} value={d.flow ?? ""} onChange={(v) => set("flow", v)} /></Field>
      {d.flow && info && <div><Button onClick={() => { flow.value = d.flow; }}>Open {flowName(doc, d.flow)}</Button></div>}
      {info?.about && <p class="dim small">{info.about}</p>}
      {inputs.length > 0 && <Field label="Tell it">{inputs.map((i) => <Field key={i.name} label={i.name} hint={i.about}><Value value={values.find((v) => v.var === i.name)?.value ?? ""} onChange={(v) => put(i.name, v)} placeholder={`{{${i.name}}}`} /></Field>)}</Field>}
      {info && !inputs.length && <Field label="Set these first" hint="Optional. Variables are shared between flows anyway."><Assign items={values} onChange={(v) => set("values", v)} /></Field>}
      <Toggle label="Come back here afterwards" hint="Off: the conversation goes on in the other flow for good." value={d.back !== false} onChange={(v) => set("back", v)} />
    </>
  );
}

function LaterStep({ d, set, doc }: Part) {
  return (
    <>
      <Field label="Flow to start"><FlowPick doc={doc} value={d.flow ?? ""} onChange={(v) => set("flow", v)} /></Field>
      <Toggle label="Take it back instead" hint="Cancels a plan for the same flow, for example after the visitor has cancelled a booking." value={!!d.cancel} onChange={(v) => set("cancel", v)} />
      {!d.cancel && <>
        <Field label="When"><Select value={d.at ? "at" : "after"} options={[["after", "After some time"], ["at", "At a date and time that is known"]]} onChange={(v) => set("at", v === "at" ? "=visit_date" : "")} /></Field>
        {d.at ? <Field label="Date and time" hint={<>Such as <code>visit_date</code>, or <code>add_days(visit_date, -1)</code> for the day before</>}><Expression value={String(d.at).replace(/^=/, "")} onChange={(v) => set("at", `=${v.replace(/^=/, "")}`)} /></Field>
          : <div class="row"><div style="width:110px"><Num value={d.after ?? 1} min={0} max={10000} step={0.5} onChange={(v) => set("after", v)} /></div><Select aria-label="Unit" value={d.unit ?? "days"} options={[["minutes", "minutes"], ["hours", "hours"], ["days", "days"]]} onChange={(v) => set("unit", v)} /></div>}
        <p class="dim small">Reaches people on messaging channels at any time, and on web pages while the page is open. WhatsApp only lets a bot write freely within 24 hours of the visitor's last message.</p>
      </>}
    </>
  );
}

export const TESTS: [string, string][] = [["is", "is"], ["not", "is not"], ["contains", "contains"], ["less", "is less than"], ["atmost", "is at most"], ["more", "is more than"], ["atleast", "is at least"], ["empty", "is empty"], ["filled", "is filled in"]];

function TableStep({ d, set, doc }: Part) {
  const all = tables.value;
  const table = all.find((t) => t.id === d.table);
  const names = table?.columns.map((c) => c.name) ?? [];
  const op = d.op ?? "find";
  const missing = names.filter((n) => !d.values?.some((v: any) => v.var === n));
  // Most columns are called like the variable that goes into them.
  const fill = () => {
    const have = variables(doc);
    set("values", [...(d.values ?? []).filter((v: any) => v.var || v.value), ...missing.map((n) => ({ var: n, value: have.includes(n) ? `{{${n}}}` : "" }))]);
  };
  if (!all.length) return <p class="note small">This bot has no tables yet. <a href={`#/bot/${doc.id}/tables`}>Make one</a>, for timings, prices, bookings or anything else that comes in rows.</p>;
  return (
    <>
      <Field label="Table"><Select value={d.table ?? ""} options={all.map((t): [string, string] => [t.id, t.name])} onChange={(v) => set("table", v)} /></Field>
      <Field label="Does"><Select value={op} options={[["find", "Find rows"], ["add", "Add a row"], ["change", "Change rows"], ["remove", "Remove rows"], ["count", "Count rows"]]} onChange={(v) => set("op", v)} /></Field>
      {op !== "add" && (
        <Field label={op === "find" || op === "count" ? "Where" : "Which rows"} hint={d.filters?.length ? undefined : op === "remove" || op === "change" ? "Without a condition, no row is touched." : "Without a condition, all rows count."}>
          <Rows<any> items={d.filters ?? []} blank={() => ({ column: names[0] ?? "", is: "is", value: "" })} add="Add a condition" onChange={(v) => set("filters", v)}>
            {(f, put) => <>
              <div class="row"><Select aria-label="Column" value={f.column} options={["id", ...names].map((n): [string, string] => [n, n])} onChange={(column) => put({ column })} /><Select aria-label="Test" value={f.is ?? "is"} options={TESTS} onChange={(is) => put({ is })} /></div>
              {!["empty", "filled"].includes(f.is) && <Value value={f.value ?? ""} onChange={(value) => put({ value })} placeholder="{{date}} or =today()" />}
            </>}
          </Rows>
        </Field>
      )}
      {(op === "add" || op === "change") && <Field label="Values" hint={<>Start with <code>=</code> to calculate.</>}><Assign items={d.values ?? []} names={names} onChange={(v) => set("values", v)} placeholder="{{name}}" />{op === "add" && missing.length > 1 && <div><Button kind="bare" onClick={fill}>Fill in every column</Button></div>}</Field>}
      {op === "find" && <>
        <div class="two">
          <Field label="Sorted by"><Select value={d.sort ?? ""} options={[["", "As they are"], ...names.map((n): [string, string] => [n, n])]} onChange={(v) => set("sort", v)} /></Field>
          <Field label="At most"><Num value={d.top ?? 10} min={1} max={1000} onChange={(v) => set("top", v)} /></Field>
        </div>
        {d.sort && <Toggle label="Largest or latest first" value={!!d.descending} onChange={(v) => set("descending", v)} />}
      </>}
      <Field label="Store the result in" hint={op === "find" ? d.top === 1 ? <>One row: use <code>{`{{${d.var || "row"}.${names[0] ?? "column"}}}`}</code></> : <>A list of rows, for a question with choices or a “For each” step.</> : op === "add" ? "The new row, with its number in id." : "How many rows."}><VariableName value={d.var ?? ""} onChange={(v) => set("var", v)} /></Field>
    </>
  );
}

function EmailStep({ d, path, set }: Part) {
  return (
    <>
      {!can.value.mail && <p class="note small amber">No email account is set up, so this step takes the “Not sent” path. {isOwner.value && <a href="#/settings/email">Set one up</a>}</p>}
      <Field label="To"><Template value={d.to ?? ""} onChange={(v) => set("to", v)} placeholder="{{email}}" /></Field>
      <Field label="Subject"><Words rows={1} path={path("subject")} value={d.subject} placeholder="Your visit on {{date}}" /></Field>
      <Field label="Text"><Words rows={7} path={path("text")} value={d.text} placeholder={"Dear {{name}},\n\nwe look forward to your visit."} /></Field>
      <Toggle label="Written in Markdown" hint="Headings, lists, tables and links look like some." value={!!d.rich} onChange={(v) => set("rich", v)} />
      <Field label="Files to attach" hint={<>Optional. A file that a visitor sent or a File step made, such as <code>report</code>, or a list of them.</>}><Expression value={d.files ?? ""} onChange={(v) => set("files", v)} placeholder="report" /></Field>
      <Field label="Answers go to" hint="Optional."><Template value={d.replyTo ?? ""} onChange={(v) => set("replyTo", v)} placeholder="bookings@example.org" /></Field>
    </>
  );
}

/** What `{{last}}` is, wherever a model is told something. */
export const LAST = <><code>{"{{last}}"}</code> is what the visitor said last, or what started the automation.</>;

export const Starts = ({ value, onChange }: { value?: string; onChange: (v: string) => void }) => (
  <Field label="Starts">
    <Select value={value ?? "auto"} onChange={onChange}
      options={[["auto", "With the last message, if nothing answered it yet"], ["answer", "Always with the last message"], ["wait", "Always with a new message"]]} />
  </Field>
);
