import { ArrowDown, ArrowUp, Download, FileUp, Plus, Search, Settings2, Table2, Trash2 } from "lucide-preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { bot } from "../lib/doc";
import { call, get, post, put } from "../lib/net";
import type { Bot, Column, Entity, Table } from "../lib/types";
import { attempt, Button, confirm, count, Dialog, Field, IconButton, pickFile, Select, Text, toast, uid } from "../lib/ui";
import { LanguageTabs, Lines, Rows, Words } from "./fields";
import { save, tables } from "./state";
import { readCsv } from "./wording";

export async function loadTables(id: string) {
  const list = await get(`/api/bots/${id}/tables`).catch(() => null);
  if (list && bot.id === id) tables.value = list;
}

const KINDS: [string, string][] = [["text", "Text"], ["number", "Number"], ["date", "Date"], ["time", "Time"], ["yesno", "Yes or no"], ["image", "Picture address"], ["link", "Link"]];

export function Tables({ doc }: { doc: Bot }) {
  const [open, setOpen] = useState("");
  const [making, make] = useState(false);
  const all = tables.value;
  const lists = Object.entries(doc.entities ?? {});
  const table = all.find((t) => t.id === open) ?? (!open.startsWith("list:") ? all[0] : undefined);
  const list = open.startsWith("list:") ? open.slice(5) : !all.length ? lists[0]?.[0] : undefined;
  const addList = () => {
    const id = uid();
    bot.change({ path: ["entities", id], value: { name: `list${lists.length + 1}`, values: [{ value: "", label: {}, words: [] }] } });
    setOpen(`list:${id}`);
  };
  return (
    <div class="settings">
      <nav aria-label="Tables and lists">
        <b class="small dim">Tables</b>
        {all.map((t) => <button type="button" key={t.id} class={table?.id === t.id && !list ? "on" : ""} onClick={() => setOpen(t.id)}><Table2 size={15} /><span class="clip grow">{t.name}</span><small>{t.rows}</small></button>)}
        <button type="button" onClick={() => make(true)}><Plus size={15} />New table</button>
        <b class="small dim" style="margin-top:14px">Lists of names</b>
        {lists.map(([id, e]) => <button type="button" key={id} class={list === id ? "on" : ""} onClick={() => setOpen(`list:${id}`)}><span class="dim">@</span><span class="clip grow">{e.name || "unnamed"}</span><small>{e.values?.length ?? 0}</small></button>)}
        <button type="button" onClick={addList}><Plus size={15} />New list</button>
      </nav>
      {list && doc.entities?.[list] ? <ListPage key={list} doc={doc} id={list} e={doc.entities[list]} onGone={() => setOpen("")} /> : table ? <Grid key={table.id} doc={doc} table={table} onGone={() => setOpen("")} /> : (
        <main class="page">
          <h1>Tables and lists</h1>
          <p>A table holds anything that comes in rows: show timings, prices, bookings, feedback. Flows find, add and change rows with the Table step, and your colleagues edit them here like a spreadsheet.</p>
          <p>A list holds names that visitors may say, such as exhibits or halls, with their other spellings in every language. Topics then understand “where is the @exhibit” for all of them at once.</p>
          <div class="row wrap"><Button kind="go" onClick={() => make(true)}><Plus size={15} />New table</Button><Button onClick={addList}><Plus size={15} />New list</Button></div>
        </main>
      )}
      {making && <NewTable doc={doc} onClose={(id) => { make(false); if (id) { loadTables(doc.id); setOpen(id); } }} />}
    </div>
  );
}

function NewTable({ doc, onClose }: { doc: Bot; onClose: (id?: string) => void }) {
  const [name, setName] = useState("");
  const [columns, setColumns] = useState<Column[]>([{ name: "name", kind: "text" }]);
  const [file, setFile] = useState<File>();
  const [busy, setBusy] = useState(false);
  const run = async () => {
    setBusy(true);
    const done = await attempt(post(`/api/bots/${doc.id}/tables`, { name: name || file?.name.replace(/\.\w+$/, "") || "Table", columns: file ? [] : columns.filter((c) => c.name.trim()) }));
    if (done && file) await attempt(post(`/api/bots/${doc.id}/tables/${done.id}/csv`, file));
    setBusy(false);
    if (done) onClose(done.id);
  };
  return (
    <Dialog title="New table" onClose={() => onClose()} footer={<><Button onClick={() => onClose()}>Cancel</Button><Button kind="go" busy={busy} onClick={run}>Create table</Button></>}>
      <Field label="Name"><Text value={name} onChange={setName} autoFocus placeholder="Shows" /></Field>
      {file ? <div class="row"><span class="grow clip">Filled from {file.name}</span><Button onClick={() => setFile(undefined)}>Start empty instead</Button></div> : <>
        <Field label="Columns"><Rows items={columns} min={1} blank={(): Column => ({ name: "", kind: "text" })} add="Add a column" onChange={setColumns}>{(c, set) => <div class="row"><Text value={c.name} onChange={(v) => set({ name: v })} placeholder="price" /><Select aria-label="Kind" value={c.kind} options={KINDS} onChange={(kind) => set({ kind })} /></div>}</Rows></Field>
        <div><Button onClick={async () => { const [f] = await pickFile(".csv,text/csv"); if (f) setFile(f); }}><FileUp size={15} />Or fill it from a CSV file</Button></div>
      </>}
    </Dialog>
  );
}

const PAGE = 100;

function Grid({ doc, table, onGone }: { doc: Bot; table: Table; onGone: () => void }) {
  const [query, setQuery] = useState("");
  const [sort, setSort] = useState<{ by: string; down: boolean }>({ by: "", down: false });
  const [take, setTake] = useState(PAGE);
  const [data, setData] = useState<{ columns: Column[]; rows: any[]; total: number }>();
  const [chosen, choose] = useState<number[]>([]);
  const [shaping, shape] = useState(false);
  const base = `/api/bots/${doc.id}/tables/${table.id}`;
  const load = async () => {
    const r = await attempt(get(`${base}/rows?q=${encodeURIComponent(query)}&sort=${encodeURIComponent(sort.by)}&descending=${sort.down}&count=${take}`));
    if (r) setData(r);
  };
  useEffect(() => { const t = setTimeout(load, query ? 250 : 0); return () => clearTimeout(t); }, [query, sort, take, table.columns.map((c) => c.name + c.kind).join()]);
  useEffect(() => {
    let timer = 0;
    // Bots and colleagues change rows too.
    const f = (m: any) => { if (m.t === "rows" && m.bot === doc.id && m.table === table.id) { clearTimeout(timer); timer = window.setTimeout(load, 300); } };
    bot.heard.add(f);
    return () => { bot.heard.delete(f); clearTimeout(timer); };
  }, [table.id, query, sort, take]);
  const set = async (row: any, name: string, value: unknown) => {
    setData((d) => d && { ...d, rows: d.rows.map((r) => (r.id === row.id ? { ...r, [name]: value } : r)) });
    await attempt(post(`${base}/rows`, { id: row.id, [name]: value }));
  };
  const add = async () => { if (await attempt(post(`${base}/rows`, {}))) { setQuery(""); setSort({ by: "id", down: true }); } };
  const bring = async () => {
    const [f] = await pickFile(".csv,text/csv");
    if (!f) return;
    const fresh = data?.total ? await confirm(`Replace the ${data.total} rows that are there?`, "Choose Replace to start over with the file. Cancel adds the file's rows below the present ones.", "Replace") : false;
    const r = await attempt(post(`${base}/csv${fresh ? "?replace=true" : ""}`, f));
    if (r) toast(`${count(r.added ?? r.rows ?? 0, "row")} added.`);
    loadTables(doc.id);
    load();
  };
  const drop = async () => {
    if (!(await confirm(`Delete ${count(chosen.length, "row")}?`, "This can't be undone.", "Delete"))) return;
    if (await attempt(call("DELETE", `${base}/rows`, { ids: chosen }))) { choose([]); load(); loadTables(doc.id); }
  };
  const columns = data?.columns ?? table.columns;
  return (
    <main class="page wide">
      <div class="row wrap">
        <h1 class="grow">{table.name}</h1>
        {chosen.length > 0 && <Button kind="bad" onClick={drop}><Trash2 size={15} />Delete {chosen.length}</Button>}
        <Button onClick={() => shape(true)}><Settings2 size={15} />Columns</Button>
        <Button onClick={bring}><FileUp size={15} />Import CSV</Button>
        <Button onClick={() => save(`${base}/csv`)}><Download size={15} />Export CSV</Button>
        <Button kind="go" onClick={add}><Plus size={15} />Add a row</Button>
      </div>
      <div class="searchbox"><Search size={16} /><Text value={query} onChange={(v) => { setQuery(v); setTake(PAGE); }} placeholder="Search in rows" aria-label="Search in rows" /></div>
      <div class="gridbox">
        <table class="grid">
          <thead><tr>
            <th class="tick"><input type="checkbox" aria-label="Choose all" checked={!!data?.rows.length && chosen.length === data.rows.length} onChange={(e) => choose(e.currentTarget.checked ? data!.rows.map((r) => r.id) : [])} /></th>
            {["id", ...columns.map((c) => c.name)].map((n) => <th key={n}><button type="button" onClick={() => setSort({ by: n, down: sort.by === n && !sort.down })}>{n}{sort.by === n && (sort.down ? <ArrowDown size={12} /> : <ArrowUp size={12} />)}</button></th>)}
          </tr></thead>
          <tbody>
            {data?.rows.map((r) => (
              <tr key={r.id} class={chosen.includes(r.id) ? "on" : ""}>
                <td class="tick"><input type="checkbox" aria-label={`Choose row ${r.id}`} checked={chosen.includes(r.id)} onChange={(e) => choose(e.currentTarget.checked ? [...chosen, r.id] : chosen.filter((x) => x !== r.id))} /></td>
                <td class="dim num">{r.id}</td>
                {columns.map((c) => <td key={c.name}><Cell kind={c.kind} value={r[c.name]} label={`${c.name}, row ${r.id}`} onChange={(v) => set(r, c.name, v)} /></td>)}
              </tr>
            ))}
          </tbody>
        </table>
        {data && !data.rows.length && <p class="empty">{query ? "No row has that." : "No rows yet."}</p>}
      </div>
      {data && <p class="dim small">{count(data.total, "row")}{data.total > data.rows.length && <> <button type="button" class="linkish" onClick={() => setTake(take + 400)}>Show more</button></>}</p>}
      {shaping && <Shape base={base} table={table} columns={columns} onClose={(gone) => { shape(false); loadTables(doc.id); gone ? onGone() : load(); }} />}
    </main>
  );
}

function Cell({ kind, value, label, onChange }: { kind: string; value: any; label: string; onChange: (v: unknown) => void }) {
  const ref = useRef<any>(null);
  const text = value === null || value === undefined ? "" : typeof value === "object" ? JSON.stringify(value) : String(value);
  useEffect(() => { if (ref.current && document.activeElement !== ref.current) ref.current.value = text; }, [text]);
  if (kind === "yesno") return <input type="checkbox" checked={value === true} aria-label={label} onChange={(e) => onChange(e.currentTarget.checked)} />;
  const save = (e: any) => { if (e.currentTarget.value !== text) onChange(e.currentTarget.value); };
  const key = (e: KeyboardEvent) => {
    if (e.key === "Escape") { (e.currentTarget as HTMLInputElement).value = text; (e.currentTarget as HTMLElement).blur(); }
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      const cell = (e.currentTarget as HTMLElement).closest("td")!;
      cell.closest("tr")!.nextElementSibling?.children[cell.cellIndex]?.querySelector<HTMLElement>("input, textarea")?.focus();
      (e.currentTarget as HTMLElement).blur();
    }
  };
  const common: any = { ref, defaultValue: text, "aria-label": label, onBlur: save, onKeyDown: key, dir: "auto" };
  return kind === "text" ? <textarea {...common} rows={1} /> : <input {...common} type={kind === "date" ? "date" : kind === "time" ? "time" : "text"} inputMode={kind === "number" ? "decimal" : undefined} class={kind === "number" ? "num" : ""} />;
}

function Shape({ base, table, columns, onClose }: { base: string; table: Table; columns: Column[]; onClose: (gone?: boolean) => void }) {
  const [name, setName] = useState(table.name);
  const [list, setList] = useState<(Column & { was: string })[]>(columns.map((c) => ({ ...c, was: c.name })));
  const lost = columns.filter((c) => !list.some((l) => l.was === c.name));
  const run = async () => {
    if (lost.length && !(await confirm(`Remove ${lost.map((c) => c.name).join(", ")}?`, "Everything in these columns is deleted from every row.", "Remove"))) return;
    if (await attempt(put(base, { name, columns: list.filter((c) => c.name.trim()) }), "Saved.")) onClose();
  };
  return (
    <Dialog title="Name and columns" onClose={() => onClose()} footer={<>
      <Button kind="bad" onClick={async () => { if (await confirm(`Delete the table ${table.name}?`, `Its ${count(table.rows, "row")} are deleted too, and steps that use it stop working.`, "Delete") && await attempt(call("DELETE", base))) onClose(true); }}>Delete the table</Button><span class="grow" /><Button onClick={() => onClose()}>Cancel</Button><Button kind="go" onClick={run}>Save</Button></>}>
      <Field label="Name"><Text value={name} onChange={setName} /></Field>
      <Field label="Columns"><Rows items={list} min={1} blank={() => ({ name: "", kind: "text", was: "" })} add="Add a column" onChange={setList}>{(c, set) => <div class="row"><Text value={c.name} onChange={(v) => set({ name: v })} /><Select aria-label="Kind" value={c.kind} options={KINDS} onChange={(kind) => set({ kind })} /></div>}</Rows></Field>
    </Dialog>
  );
}

/** Names that visitors may say, with their other spellings. */
function ListPage({ doc, id, e, onGone }: { doc: Bot; id: string; e: Entity; onGone: () => void }) {
  const [query, setQuery] = useState("");
  const values = e.values ?? [];
  const put = (v: unknown, ...p: string[]) => bot.change({ path: ["entities", id, ...p], value: v });
  const q = query.trim().toLowerCase();
  const shown = values.map((v, i) => ({ v, i })).filter(({ v }) => !q || [v.value, ...Object.values(v.label ?? {}), ...(v.words ?? [])].some((x) => x?.toLowerCase().includes(q)));
  const bring = async () => {
    const [f] = await pickFile(".csv,.txt,text/csv");
    if (!f) return;
    const rows = readCsv(await f.text()).map((r) => r.map((c) => c.trim()).filter(Boolean)).filter((r) => r.length);
    put([...values.filter((v) => Object.values(v.label ?? {}).some(Boolean)), ...rows.map((r) => ({ value: "", label: { [doc.defaultLanguage]: r[0] }, words: r.slice(1) }))], "values");
    toast(`${count(rows.length, "name")} added.`);
  };
  return (
    <main class="page">
      <div class="row wrap"><h1 class="grow">@{e.name || "unnamed"}</h1><Button onClick={bring}><FileUp size={15} />Add from a file</Button><Button kind="bad" onClick={async () => { if (await confirm(`Delete @${e.name}?`, "Topics and questions that use it stop understanding these names. Undo on the flow page brings it back.", "Delete")) { put(undefined); onGone(); } }}><Trash2 size={15} />Delete</Button></div>
      <Field label="Name" hint={<>Topics write it as <code>@{e.name || "exhibit"}</code>, and what was said is stored in the variable <code>{e.name || "exhibit"}</code>.</>}><Text value={e.name} onChange={(v) => put(v.replace(/[^\p{L}\p{N}_]/gu, "_"), "name")} placeholder="exhibit" /></Field>
      <LanguageTabs doc={doc} part={e} />
      {values.length > 12 && <div class="searchbox"><Search size={16} /><Text value={query} onChange={setQuery} placeholder="Search" aria-label="Search" /></div>}
      <div class="names">
        {shown.map(({ v, i }) => (
          <div class="rowbox" key={i}>
            <div class="grow three">
              <Field label="Name"><Words rows={1} path={["entities", id, "values", String(i), "label"]} value={v.label} placeholder="Steam engine" /></Field>
              <Field label="Also called, in any language"><Lines rows={2} value={v.words ?? []} onChange={(w) => put(w, "values", String(i), "words")} placeholder={"the old locomotive\nಉಗಿ ಯಂತ್ರ"} /></Field>
              <Field label="Stored as"><Text value={v.value ?? ""} onChange={(x) => put(x, "values", String(i), "value")} placeholder="its name" /></Field>
            </div>
            <IconButton kind="bare" label="Remove" onClick={() => put(values.filter((_, j) => j !== i), "values")}><Trash2 size={14} /></IconButton>
          </div>
        ))}
      </div>
      <div><Button onClick={() => put([...values, { value: "", label: {}, words: [] }], "values")}><Plus size={14} />Add a name</Button></div>
    </main>
  );
}
