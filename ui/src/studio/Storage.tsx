import { CornerLeftUp, Folder, FolderPlus, HardDrive } from "lucide-preact";
import { useEffect, useState } from "preact/hooks";
import { bot } from "../lib/doc";
import { get, post } from "../lib/net";
import { attempt, Button, Dialog, Field, mb, Text, toast, useLoad } from "../lib/ui";
import { jobs } from "./state";

type Kind = "projects" | "models";
const ABOUT: Record<Kind, [string, string]> = {
  projects: ["Projects", "Bots, documents, conversations and accounts. Back this folder up."],
  models: ["Models", "Downloaded speech and voice models. Large, but they can be downloaded again."],
};

/** The two folders, with a way to change each. */
export function Folders({ repair, onChange }: { repair?: boolean; onChange?: () => void }) {
  const [info, reload] = useLoad<any>(() => get("/api/storage"));
  const [changing, change] = useState<Kind | null>(null);
  useEffect(() => {
    const f = (m: any) => { if (m.t === "storage" || m.t === "models") reload(); };
    bot.heard.add(f);
    return () => { bot.heard.delete(f); };
  }, []);
  if (!info) return null;
  return (
    <>
      <div class="panel">
        {(["projects", "models"] as Kind[]).map((k) => {
          const job = jobs.value[`storage-${k}`];
          const running = job?.state === "running";
          return (
            <div class="stack tight" key={k}>
              <div class="row"><HardDrive size={16} /><b class="grow">{ABOUT[k][0]}</b><Button disabled={running} onClick={() => change(k)}>Change folder</Button></div>
              <code class="path">{info[k].path}</code>
              <p class="dim small">{ABOUT[k][1]} {info[k].available ? `${mb(info[k].size)} used, ${mb(info[k].free)} free.` : ""}</p>
              {!info[k].available && info.chosen && <p class="err small">This folder isn't available. Connect its drive, or choose another folder.</p>}
              {running && <div class="row"><div class="bar grow"><i style={`width:${job.total ? (job.done / job.total) * 100 : 2}%`} /></div><span class="small dim">Copying and checking, {mb(job.done)} of {mb(job.total)}</span></div>}
              {job?.state === "failed" && <p class="err small lines">Nothing was changed. {job.error}</p>}
            </div>
          );
        })}
      </div>
      {changing && <ChangeFolder kind={changing} info={info} repair={repair} onClose={(done) => { change(null); reload(); if (done) onChange?.(); }} />}
    </>
  );
}

function ChangeFolder({ kind, info, repair, onClose }: { kind: Kind; info: any; repair?: boolean; onClose: (done?: boolean) => void }) {
  const [at, setAt] = useState<any>();
  const [to, setTo] = useState("");
  const [plan, setPlan] = useState<any>();
  const [fresh, setFresh] = useState("");
  const [busy, setBusy] = useState(false);
  const open = async (path: string) => {
    const r = await attempt(get(`/api/storage/browse?path=${encodeURIComponent(path)}`));
    if (r) { setAt(r); setTo(r.path); }
  };
  useEffect(() => { open(""); }, []);
  useEffect(() => {
    setPlan(undefined);
    if (!to.trim() || repair) return;
    const timer = setTimeout(async () => setPlan(await attempt(post("/api/storage/plan", { kind, to: to.trim() }))), 250);
    return () => clearTimeout(timer);
  }, [to]);
  const join = (name: string) => `${at.path}${at.path.endsWith(at.separator) ? "" : at.separator}${name}`;
  const go = async (mode: "move" | "fresh") => {
    setBusy(true);
    const ok = repair ? await attempt(post("/api/storage/repair", { [kind]: to.trim() })) : await attempt(post("/api/storage/move", { kind, to: to.trim(), mode }));
    setBusy(false);
    if (ok) { if (!repair) toast(mode === "move" && !plan?.reuse ? "Moving. You can keep working elsewhere." : "Folder changed."); onClose(true); }
  };
  const empty = info[kind].size < 200_000;
  return (
    <Dialog title={`Change the ${kind} folder`} onClose={() => onClose()}
      footer={<><Button onClick={() => onClose()}>Cancel</Button>
        {repair ? <Button kind="go" busy={busy} disabled={!to.trim()} onClick={() => go("fresh")}>Use this folder</Button>
          : plan && !plan.problem && (plan.reuse ? <Button kind="go" busy={busy} onClick={() => go("fresh")}>Use what is there</Button>
            : <>{!empty && <Button busy={busy} onClick={() => go("fresh")}>Start empty there</Button>}<Button kind="go" busy={busy} onClick={() => go("move")}>{empty ? "Use this folder" : "Move everything there"}</Button></>)}</>}>
      <Field label="Folder"><Text value={to} onChange={setTo} placeholder="/projects/OpenBot-Studio" /></Field>
      {at && <>
        <div class="picks">{Object.entries(at.places).map(([name, p]) => <Button key={name} onClick={() => open(p as string)}>{name}</Button>)}</div>
        <div class="folders" role="listbox" aria-label="Folders">
          {at.parent && <button type="button" onClick={() => open(at.parent)}><CornerLeftUp size={15} />Up</button>}
          {at.folders.map((f: string) => <button type="button" key={f} onClick={() => open(join(f))}><Folder size={15} />{f}</button>)}
          {!at.folders.length && <span class="dim small" style="padding:8px 10px">No folders in here.</span>}
        </div>
        <div class="row"><Text value={fresh} onChange={setFresh} placeholder="Name of a new folder" onEnter={() => fresh.trim() && setTo(join(fresh.trim()))} /><Button disabled={!fresh.trim()} onClick={() => setTo(join(fresh.trim()))}><FolderPlus size={15} />New folder</Button></div>
      </>}
      {plan?.problem && <p class="note red">{plan.problem}</p>}
      {plan && !plan.problem && <p class="note">{plan.reuse ? "OpenBot has used this folder before. Its contents are taken over as they are, and the current folder stays where it is."
        : empty ? `There is ${mb(plan.free)} free here.`
        : `${mb(plan.size)} are copied and every file is checked. Only then are the old ones removed. ${mb(plan.free)} free here. “Start empty there” leaves the old folder alone.`}</p>}
    </Dialog>
  );
}

export function StoragePage() {
  return (
    <>
      <h1>Storage</h1>
      <p class="dim">Choose where OpenBot keeps its files. Everything moves with the folder, and nothing is deleted until the copy has been checked.</p>
      <Folders />
      <p class="dim small">From a terminal: <code>openbot-server storage --projects /path/to/projects --models /path/to/models</code></p>
    </>
  );
}
