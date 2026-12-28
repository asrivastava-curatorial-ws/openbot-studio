import { Activity, Download } from "lucide-preact";
import { useState } from "preact/hooks";
import { get } from "../lib/net";
import type { Bot } from "../lib/types";
import { Button, Select, useLoad } from "../lib/ui";
import { Bars, Days, Figure, Hours, short, Stat, whole } from "./charts";
import { flowName, flowOf, KINDS } from "./nodes";
import { go, languageName, saveText, selected, traffic } from "./state";

export const CHANNELS: Record<string, string> = { page: "Page", widget: "Website button", kiosk: "Kiosk", api: "API", phone: "Phone", test: "Test" };
export const channelName = (c: string) => CHANNELS[c] ?? c.replace(/(^|-)(\w)/g, (_, s, x) => (s ? " " : "") + x.toUpperCase());

interface Data { from: string; days: number; totals: Record<string, Record<string, number>>; daily: Record<string, number[]>; before: Record<string, number>; waiting: number; contacts: number }
const sum = (m?: Record<string, number>) => Object.values(m ?? {}).reduce((a, b) => a + b, 0);

/** How the published bot is doing. */
export function Results({ doc }: { doc: Bot }) {
  const [days, setDays] = useState("30");
  const [data] = useLoad<Data>(() => get(`/api/bots/${doc.id}/stats?days=${days}`), [doc.id, days]);
  if (!data) return null;
  const t = data.totals;
  const [starts, messages, misses, goals, handoffs] = [sum(t.start), sum(t.message), sum(t.miss), sum(t.goal), sum(t.handoff)];
  const [ups, downs] = [t.rating?.up ?? 0, t.rating?.down ?? 0];
  const b = data.before;
  const understood = messages ? 1 - Math.min(1, misses / messages) : undefined;
  const before = b.message ? 1 - Math.min(1, (b.miss ?? 0) / b.message) : undefined;
  const hours = Array.from({ length: 24 }, (_, i) => t.hour?.[String(i)] ?? t.hour?.[String(i).padStart(2, "0")] ?? 0);
  const show = (id: string) => { selected.value = [id]; go(`/bot/${doc.id}/flow`); };
  const stepName = (id: string) => { const n = doc.nodes[id]; return n ? `${n.title || KINDS[n.type].name}${flowOf(n) === "main" ? "" : ` (${flowName(doc, flowOf(n))})`}` : ""; };
  const steps = Object.entries(t.step ?? {}).filter(([id]) => doc.nodes[id] && doc.nodes[id].type !== "start").map(([id, value]) => ({ name: stepName(id), value, onClick: () => show(id) }));
  const list = (m: Record<string, number> | undefined, name: (k: string) => string) => Object.entries(m ?? {}).filter(([k]) => k).map(([k, value]) => ({ name: name(k), value }));
  const rows = (l: { name: string; value: number }[]) => [...l].sort((x, y) => y.value - x.value).map((x) => [x.name, x.value]);
  const [runs, failures] = [sum(t.run), t.run?.failed ?? 0];
  // Tokens are counted as "model|in" and "model|out".
  const models = [...new Set(Object.keys(t.tokens ?? {}).map((k) => k.slice(0, k.lastIndexOf("|"))))].map((m) => ({ name: m || "model", in: t.tokens[`${m}|in`] ?? 0, out: t.tokens[`${m}|out`] ?? 0 })).sort((x, y) => y.in + y.out - x.in - x.out);
  const tokens = sum(t.tokens);
  const used = [...new Set([...Object.keys(t.tool ?? {}), ...Object.keys(t.toolfail ?? {})])].map((k) => ({ name: k, value: (t.tool?.[k] ?? 0) + (t.toolfail?.[k] ?? 0), failed: t.toolfail?.[k] ?? 0 }));
  const dates = (v: number[]): (string | number)[][] => v.map((n, i) => [new Date(Date.parse(`${data.from}T00:00:00`) + i * 86_400_000).toLocaleDateString(), n]);
  const [channels, langs, results] = [list(t.channel, channelName), list(t.lang, languageName), list(t.goal, (k) => k)];
  const csv = () => {
    const line = (k: string) => data.daily[k] ?? [];
    const day = (i: number) => new Date(Date.parse(`${data.from}T00:00:00Z`) + i * 86_400_000).toISOString().slice(0, 10);
    const kinds = ["start", "message", "miss", "goal", "handoff", "run", "tokens"];
    saveText(`${doc.id}-results.csv`, [["day", "conversations", "messages", "not understood", "results", "handed over", "runs", "tokens"].join(","), ...Array.from({ length: data.days }, (_, i) => [day(i), ...kinds.map((k) => line(k)[i] ?? 0)].join(","))].join("\r\n"), "text/csv");
  };
  return (
    <main class="page wide">
      <div class="row wrap">
        <h1 class="grow">Results</h1>
        <div style="width:170px"><Select aria-label="Period" value={days} options={[["7", "Last 7 days"], ["30", "Last 30 days"], ["90", "Last 90 days"], ["365", "Last 12 months"]]} onChange={setDays} /></div>
        <Button onClick={csv}><Download size={15} />Save as CSV</Button>
        <Button onClick={() => { traffic.value = { days: data.days, wires: t.wire ?? {}, steps: t.step ?? {} }; go(`/bot/${doc.id}/flow`); }}><Activity size={15} />Show on the flow</Button>
      </div>
      {!starts && !runs && <p class="note">No conversations or runs in this time. Only the published bot is counted, never tests.</p>}
      <div class="stats">
        <Stat label="Conversations" value={short(starts)} now={starts} before={b.start} />
        <Stat label="Messages" value={short(messages)} now={messages} before={b.message} />
        <Stat label="Understood" value={understood === undefined ? "–" : `${Math.round(understood * 100)}%`} now={understood} before={before} hint="Messages that matched a topic, an answer or a document" />
        <Stat label="Results counted" value={short(goals)} now={goals} before={b.goal} hint="From “Count a result” steps" />
        <Stat label="Handed to a person" value={short(handoffs)} now={handoffs} before={b.handoff} good="down" />
        {ups + downs > 0 && <Stat label="Found it helpful" value={`${Math.round((ups / (ups + downs)) * 100)}%`} hint={`${ups} of ${ups + downs} answers that were rated`} />}
        <Stat label="People remembered" value={short(data.contacts)} />
        {runs > 0 && <Stat label="Runs" value={short(runs)} now={runs} before={b.run} hint="Of automations, flows and agents that work without a visitor" />}
        {runs > 0 && <Stat label="Runs that failed" value={failures ? `${short(failures)} (${Math.max(1, Math.round((failures / runs) * 100))}%)` : "0"} />}
        {tokens > 0 && <Stat label="Tokens" value={short(tokens)} now={tokens} before={b.tokens} good="down" hint="Read and written by language models" />}
      </div>
      {(!!b.start || !!b.run) && <p class="dim small" style="margin-top:-12px">Arrows compare with the {data.days} days before.</p>}
      {(starts > 0 || !runs) && <Figure title="Conversations per day" head={["Day", "Conversations"]} rows={dates(data.daily.start ?? [])}>
        <Days from={data.from} values={data.daily.start ?? Array(data.days).fill(0)} unit="Conversations" />
      </Figure>}
      {runs > 0 && <Figure title="Runs per day" note={failures > 0 ? <a href={`#/bot/${doc.id}/runs`}>Look at those that failed</a> : undefined} head={["Day", "Runs"]} rows={dates(data.daily.run ?? [])}><Days from={data.from} values={data.daily.run ?? Array(data.days).fill(0)} unit="Runs" /></Figure>}
      {(used.length > 0 || models.length > 0) && <div class="figures">
        {used.length > 0 && <Figure title="Tools that agents used" note={used.some((u) => u.failed) ? `Failed: ${used.filter((u) => u.failed).map((u) => `${u.name} ${whole(u.failed)}`).join(", ")}` : undefined} head={["Tool", "Times", "Failed"]} rows={[...used].sort((x, y) => y.value - x.value).map((u) => [u.name, u.value, u.failed])}><Bars list={used} unit="Times" /></Figure>}
        {models.length > 0 && <Figure title="Tokens by model" head={["Model", "Read", "Written"]} rows={models.map((m) => [m.name, m.in, m.out])}><Bars list={models.map((m) => ({ name: m.name, value: m.in + m.out }))} unit="Tokens" /></Figure>}
      </div>}
      {(starts > 0 || !runs) && <div class="figures">
        <Figure title="Where they write from" head={["Channel", "Conversations"]} rows={rows(channels)}><Bars list={channels} unit="Conversations" /></Figure>
        <Figure title="Languages" head={["Language", "Conversations"]} rows={rows(langs)}><Bars list={langs} unit="Conversations" /></Figure>
        <Figure title="Time of day" note="In this computer's time." head={["Hour", "Messages"]} rows={hours.map((v, i) => [`${String(i).padStart(2, "0")}:00`, v])}><Hours values={hours} unit="Messages" /></Figure>
        <Figure title="Results" note={results.length ? undefined : "Add a “Count a result” step where something worth counting happens, such as a booking."} head={["Result", "Times"]} rows={rows(results)}>{results.length > 0 && <Bars list={results} unit="Times" />}</Figure>
      </div>}
      <Splits doc={doc} t={t} />
      <Figure title="Most visited steps" head={["Step", "Visits"]} rows={rows(steps)}><Bars list={steps} most={10} unit="Visits" /></Figure>
      {misses > 0 && <p>{whole(misses)} messages weren't understood. <a href={`#/bot/${doc.id}/improve`}>Teach the bot what they mean</a></p>}
    </main>
  );
}

/** How likely a difference between two shares is by chance alone. */
function chance(a: number, na: number, b: number, nb: number) {
  const p = (a + b) / (na + nb);
  const se = Math.sqrt(p * (1 - p) * (1 / na + 1 / nb));
  if (!se) return 1;
  const z = Math.abs(a / na - b / nb) / se;
  // The normal curve's tail, by Abramowitz and Stegun 26.2.17.
  const k = 1 / (1 + 0.2316419 * z);
  return 2 * (Math.exp((-z * z) / 2) / Math.sqrt(2 * Math.PI)) * (k * (0.31938153 + k * (-0.356563782 + k * (1.781477937 + k * (-1.821255978 + k * 1.330274429)))));
}

function Splits({ doc, t }: { doc: Bot; t: Data["totals"] }) {
  const splits = Object.values(doc.nodes).filter((n) => n.type === "split");
  if (!splits.length) return null;
  return (
    <>{splits.map((n) => {
      const ways = (n.data?.ways ?? []).map((w: any) => ({ label: w.label || "Way", id: w.id, visitors: t.wire?.[`${n.id}.${w.id}`] ?? 0 }));
      const goals = [...new Set(Object.keys(t.won ?? {}).filter((k) => k.startsWith(`${n.id}.`)).map((k) => k.slice(k.indexOf("|") + 1)))];
      const won = (w: any, g: string) => t.won?.[`${n.id}.${w.id}|${g}`] ?? 0;
      return (
        <section class="figure" key={n.id}>
          <h2>{n.title || "Split"}: which way did better?</h2>
          {!goals.length ? <p class="dim small">No results counted after this split yet.</p> : goals.map((g) => {
            const best = [...ways].filter((w) => w.visitors).sort((a, b) => won(b, g) / b.visitors - won(a, g) / a.visitors);
            const p = best.length > 1 ? chance(won(best[0], g), best[0].visitors, won(best[1], g), best[1].visitors) : 1;
            return (
              <div class="stack tight" key={g}>
                <h3>{g}</h3>
                <table class="values"><thead><tr><th>Way</th><th class="num">Visitors</th><th class="num">Results</th><th class="num">Share</th></tr></thead>
                  <tbody>{ways.map((w: any) => <tr key={w.id}><td>{w.label}</td><td class="num">{whole(w.visitors)}</td><td class="num">{whole(won(w, g))}</td><td class="num">{w.visitors ? `${((won(w, g) / w.visitors) * 100).toFixed(1)}%` : "–"}</td></tr>)}</tbody></table>
                {best.length > 1 && <p class="dim small">{p < 0.05 ? `“${best[0].label}” does better, and chance alone would rarely show such a difference (p = ${p.toFixed(3)}).` : "The difference could still be chance. Let it run longer before you decide."}</p>}
              </div>
            );
          })}
        </section>
      );
    })}</>
  );
}
