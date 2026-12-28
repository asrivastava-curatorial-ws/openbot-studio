// The few charts the studio needs. One hue for amounts, words in the text colour, a table behind each.
import type { ComponentChildren } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";

export const whole = (n: number) => Math.round(n).toLocaleString();
export const short = (n: number) => (n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 10_000 ? `${(n / 1000).toFixed(n >= 100_000 ? 0 : 1)}K` : whole(n));

/** A number with how it moved against the days before. `good` says which way is welcome. */
export function Stat({ label, value, now, before, good = "up", hint }: { label: string; value: string; now?: number; before?: number; good?: "up" | "down"; hint?: string }) {
  const change = now !== undefined && before ? Math.round(((now - before) / before) * 100) : undefined;
  const better = change === undefined || change === 0 ? "" : change > 0 === (good === "up") ? "good" : "bad";
  return (
    <div class="stat" title={hint}>
      <span class="dim small">{label}</span>
      <b>{value}</b>
      <span class={`small delta ${better}`}>{change === undefined ? " " : change === 0 ? "Same as before" : `${change > 0 ? "▲" : "▼"} ${Math.abs(change)}%`}</span>
    </div>
  );
}

/** A chart with its title, and the same numbers as a table for whoever prefers or needs them. */
export function Figure({ title, note, rows, head, children }: { title: string; note?: ComponentChildren; head: string[]; rows: (string | number)[][]; children: ComponentChildren }) {
  const [table, setTable] = useState(false);
  return (
    <section class="figure">
      <div class="row"><h2 class="grow">{title}</h2><button type="button" class="linkish small" aria-pressed={table} onClick={() => setTable(!table)}>{table ? "Show the chart" : "Show as a table"}</button></div>
      {note && <p class="dim small">{note}</p>}
      {table ? <div class="tablebox"><table class="values"><thead><tr>{head.map((h) => <th key={h}>{h}</th>)}</tr></thead><tbody>{rows.map((r, i) => <tr key={i}>{r.map((c, j) => <td key={j} class={typeof c === "number" ? "num" : ""}>{typeof c === "number" ? whole(c) : c}</td>)}</tr>)}</tbody></table></div> : children}
    </section>
  );
}

function useWidth(): [{ current: HTMLDivElement | null }, number] {
  const ref = useRef<HTMLDivElement>(null);
  const [w, setW] = useState(600);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const see = new ResizeObserver(() => setW(el.clientWidth || 600));
    see.observe(el);
    return () => see.disconnect();
  }, []);
  return [ref, w];
}

/** Clean steps for an axis: 0, 5, 10 or 0, 200, 400. */
export function ticks(max: number, count = 4): number[] {
  if (max <= 0) return [0, 1];
  const raw = max / count;
  const size = 10 ** Math.floor(Math.log10(raw));
  const step = Math.max(1, [1, 2, 2.5, 5, 10].map((m) => m * size).find((s) => s >= raw && (s >= 1 || max < 1))!);
  const out = [];
  for (let t = 0; t < max + step * 0.999; t += step) out.push(Math.round(t));
  return [...new Set(out)];
}

/** One amount per day. */
export function Days({ from, values, unit }: { from: string; values: number[]; unit: string }) {
  const [ref, w] = useWidth();
  const [on, setOn] = useState<number>();
  const [H, L, R, T, B] = [210, 44, 14, 12, 24];
  const marks = ticks(Math.max(...values, 1));
  const top = marks.at(-1)!;
  const n = values.length;
  const x = (i: number) => L + (n === 1 ? (w - L - R) / 2 : (i / (n - 1)) * (w - L - R));
  const y = (v: number) => T + (1 - v / top) * (H - T - B);
  const date = (i: number) => new Date(Date.parse(`${from}T00:00:00`) + i * 86_400_000);
  const line = values.map((v, i) => `${i ? "L" : "M"}${x(i).toFixed(1)} ${y(v).toFixed(1)}`).join("");
  const every = Math.max(1, Math.ceil(n / Math.max(2, Math.floor((w - L - R) / 88))));
  const find = (e: PointerEvent) => {
    const r = (e.currentTarget as Element).getBoundingClientRect();
    setOn(Math.max(0, Math.min(n - 1, Math.round(((e.clientX - r.left - L) / (w - L - R)) * (n - 1)))));
  };
  const key = (e: KeyboardEvent) => {
    if (e.key === "ArrowRight") setOn(Math.min(n - 1, (on ?? -1) + 1));
    else if (e.key === "ArrowLeft") setOn(Math.max(0, (on ?? n) - 1));
    else return;
    e.preventDefault();
  };
  const best = values.indexOf(Math.max(...values));
  return (
    <div class="plot" ref={ref}>
      <svg width={w} height={H} tabIndex={0} role="img" aria-label={`${unit} per day. Most on ${date(best).toLocaleDateString()}: ${values[best]}.`}
        onPointerMove={find} onPointerDown={find} onPointerLeave={() => setOn(undefined)} onBlur={() => setOn(undefined)} onKeyDown={key}>
        {marks.map((t) => <g key={t}><line x1={L} x2={w - R} y1={y(t)} y2={y(t)} class={t ? "gridline" : "base"} /><text x={L - 8} y={y(t) + 4} text-anchor="end">{short(t)}</text></g>)}
        {values.map((_, i) => (n - 1 - i) % every === 0 && <text key={i} x={x(i)} y={H - 6} text-anchor={i === n - 1 && n > 1 ? "end" : i === 0 ? "start" : "middle"}>{date(i).toLocaleDateString(undefined, { day: "numeric", month: "short" })}</text>)}
        {n > 1 && <path d={`${line}L${x(n - 1)} ${y(0)}L${x(0)} ${y(0)}Z`} class="wash" />}
        {n > 1 ? <path d={line} class="stroke" /> : <circle cx={x(0)} cy={y(values[0])} r="5" class="dot" />}
        {on !== undefined && <><line x1={x(on)} x2={x(on)} y1={T} y2={y(0)} class="hair" /><circle cx={x(on)} cy={y(values[on])} r="5" class="dot" /></>}
      </svg>
      {on !== undefined && <div class="tip" style={`left:${Math.min(Math.max(x(on), 70), w - 80)}px;top:0`}><b>{whole(values[on])}</b> {unit.toLowerCase()}<br /><span class="dim">{date(on).toLocaleDateString(undefined, { weekday: "short", day: "numeric", month: "short" })}</span></div>}
    </div>
  );
}

/** Amounts by hour of the day. */
export function Hours({ values, unit }: { values: number[]; unit: string }) {
  const [ref, w] = useWidth();
  const [on, setOn] = useState<number>();
  const [H, L, R, T, B] = [170, 44, 8, 10, 22];
  const marks = ticks(Math.max(...values, 1), 3);
  const top = marks.at(-1)!;
  const band = (w - L - R) / 24;
  const bar = Math.min(24, Math.max(3, band - 2));
  const y = (v: number) => T + (1 - v / top) * (H - T - B);
  return (
    <div class="plot" ref={ref}>
      <svg width={w} height={H} role="img" aria-label={`${unit} by hour of the day`} onPointerLeave={() => setOn(undefined)}>
        {marks.map((t) => <g key={t}><line x1={L} x2={w - R} y1={y(t)} y2={y(t)} class={t ? "gridline" : "base"} /><text x={L - 8} y={y(t) + 4} text-anchor="end">{short(t)}</text></g>)}
        {values.map((v, i) => {
          const [x, h] = [L + i * band + (band - bar) / 2, y(0) - y(v)];
          const r = Math.min(4, h, bar / 2);
          return (
            <g key={i} tabIndex={0} role="img" aria-label={`${i}:00, ${v}`} onPointerEnter={() => setOn(i)} onFocus={() => setOn(i)} onBlur={() => setOn(undefined)}>
              <rect x={L + i * band} y={T} width={band} height={H - T - B} fill="transparent" />
              {v > 0 && <path d={`M${x} ${y(0)}V${y(v) + r}Q${x} ${y(v)} ${x + r} ${y(v)}H${x + bar - r}Q${x + bar} ${y(v)} ${x + bar} ${y(v) + r}V${y(0)}Z`} class={`bar ${on === i ? "on" : ""}`} />}
              {i % (w < 520 ? 6 : 3) === 0 && <text x={L + (i + 0.5) * band} y={H - 5} text-anchor="middle">{String(i).padStart(2, "0")}</text>}
            </g>
          );
        })}
      </svg>
      {on !== undefined && <div class="tip" style={`left:${Math.min(Math.max(L + (on + 0.5) * band, 70), w - 80)}px;top:0`}><b>{whole(values[on])}</b> {unit.toLowerCase()}<br /><span class="dim">{String(on).padStart(2, "0")}:00 to {String((on + 1) % 24).padStart(2, "0")}:00</span></div>}
    </div>
  );
}

export interface Bar { name: string; value: number; note?: string; onClick?: () => void }
/** Ranked amounts, largest first. */
export function Bars({ list, most = 8, unit }: { list: Bar[]; most?: number; unit: string }) {
  const [all, setAll] = useState(false);
  const sorted = [...list].sort((a, b) => b.value - a.value);
  const top = Math.max(1, sorted[0]?.value ?? 1);
  const total = sorted.reduce((n, b) => n + b.value, 0) || 1;
  if (!sorted.length) return <p class="dim">Nothing yet.</p>;
  return (
    <div class="bars">
      {sorted.slice(0, all ? undefined : most).map((b) => (
        <div class="barrow" key={b.name} title={`${b.name}: ${whole(b.value)} ${unit.toLowerCase()}, ${Math.round((b.value / total) * 100)}%${b.note ? `. ${b.note}` : ""}`}>
          {b.onClick ? <button type="button" class="linkish clip" onClick={b.onClick}>{b.name}</button> : <span class="clip" dir="auto">{b.name}</span>}
          <span class="track"><i style={`width:${(b.value / top) * 100}%`} /></span>
          <span class="num">{whole(b.value)}</span>
        </div>
      ))}
      {sorted.length > most && <button type="button" class="linkish small" onClick={() => setAll(!all)}>{all ? "Show fewer" : `Show all ${sorted.length}`}</button>}
    </div>
  );
}
