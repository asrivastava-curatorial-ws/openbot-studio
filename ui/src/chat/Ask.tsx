// What stands under the last message while the bot waits: buttons, cards, a calendar, stars…
import { Check, ChevronLeft, ChevronRight, MapPin, Paperclip } from "lucide-preact";
import { useEffect, useState } from "preact/hooks";
import type { Choice, Waiting } from "../lib/types";

interface Props {
  wait: Waiting;
  lang: string;
  s: (key: string) => string;
  media: (ref: string) => string;
  onChoose: (id: string) => void;
  onSay: (text: string) => void;
  onFile: () => void;
  onPlace: () => void;
}

export function Ask({ wait, lang, s, media, onChoose, onSay, onFile, onPlace }: Props) {
  const { expect, choices } = wait;
  const rich = wait.show === "cards" || (!!wait.show || choices.length > 0) && choices.some((c) => c.image);
  const skip = wait.optional && !choices.some((c) => c.id === "skip") && <button type="button" class="quiet" onClick={() => onChoose("skip")}>{s("skip")}</button>;
  return (
    <>
      {expect === "choices" ? <Several key={choices.map((c) => c.id).join()} choices={choices} rich={rich} media={media} label={s("done")} onDone={(ids) => onChoose(ids.join(","))} skip={skip} />
        : choices.length > 0 && (rich ? <div class="cards">{choices.map((c) => <Card key={c.id} c={c} media={media} onClick={() => onChoose(c.id)} />)}</div>
          : <div class={`choices ${wait.show === "list" ? "column" : ""}`}>{choices.map((c) => <button type="button" key={c.id} onClick={() => onChoose(c.id)}><span>{c.label}</span>{c.note && <small>{c.note}</small>}</button>)}</div>)}
      {expect === "date" && <Calendar lang={lang} min={wait.min} max={wait.max} onPick={onSay} />}
      {expect === "time" && <Clock lang={lang} min={wait.min} max={wait.max} label={s("done")} onPick={onSay} />}
      {expect === "rating" && <Rating show={wait.show} min={Number(wait.min) || 1} max={Number(wait.max) || 5} onPick={(n) => onSay(String(n))} />}
      {expect === "file" && <div class="choices"><button type="button" onClick={onFile}><Paperclip size={16} aria-hidden="true" /><span>{s("attach")}</span></button></div>}
      {expect === "location" && "geolocation" in navigator && <div class="choices"><button type="button" onClick={onPlace} aria-label="Location"><MapPin size={18} aria-hidden="true" /></button></div>}
      {!!wait.suggest?.length && <div class="choices">{wait.suggest.map((t) => <button type="button" class="soft" key={t} onClick={() => onSay(t)}><span>{t}</span></button>)}</div>}
      {skip && expect !== "choices" && <div class="choices">{skip}</div>}
    </>
  );
}

function Card({ c, media, onClick, on }: { c: Choice; media: (ref: string) => string; onClick: () => void; on?: boolean }) {
  return (
    <button type="button" class={`card ${on ? "on" : ""}`} aria-pressed={on} onClick={onClick}>
      {c.image && <img src={media(c.image)} alt="" loading="lazy" />}
      <span><b>{c.label}</b>{c.note && <small>{c.note}</small>}</span>
      {on && <i class="tick"><Check size={14} /></i>}
    </button>
  );
}

function Several({ choices, rich, media, label, onDone, skip }: { choices: Choice[]; rich: boolean; media: (ref: string) => string; label: string; onDone: (ids: string[]) => void; skip: any }) {
  const [on, set] = useState<string[]>([]);
  const flip = (id: string) => set(on.includes(id) ? on.filter((x) => x !== id) : [...on, id]);
  return (
    <>
      <div class={rich ? "cards" : "choices"}>
        {choices.map((c) => rich ? <Card key={c.id} c={c} media={media} on={on.includes(c.id)} onClick={() => flip(c.id)} />
          : <button type="button" key={c.id} class={on.includes(c.id) ? "on" : ""} aria-pressed={on.includes(c.id)} onClick={() => flip(c.id)}>{on.includes(c.id) && <Check size={15} aria-hidden="true" />}<span>{c.label}</span>{c.note && <small>{c.note}</small>}</button>)}
      </div>
      <div class="choices"><button type="button" class="on" disabled={!on.length} onClick={() => onDone(on)}>{label}</button>{skip}</div>
    </>
  );
}

const iso = (d: Date) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
const from = (text?: string) => { const m = /^(\d{4})-(\d\d)-(\d\d)/.exec(text ?? ""); return m ? new Date(+m[1], +m[2] - 1, +m[3]) : undefined; };
/** What the browser knows about a language's dates, the way the visitor's own country writes them;
 *  the site's own language when it knows nothing. */
export const locale = (lang: string) => {
  try {
    const own = navigator.languages?.find((l) => l.toLowerCase().startsWith(`${lang.toLowerCase()}-`));
    return Intl.DateTimeFormat.supportedLocalesOf([own ?? lang, lang])[0] ?? undefined;
  } catch {
    return undefined;
  }
};

/** A month to choose a day from, large enough for fingers, in the visitor's language. */
function Calendar({ lang, min, max, onPick }: { lang: string; min?: string; max?: string; onPick: (date: string) => void }) {
  const [first, last] = [from(min), from(max)];
  const today = new Date();
  const [month, setMonth] = useState(() => { const d = first && first > today ? first : last && last < today ? last : today; return new Date(d.getFullYear(), d.getMonth(), 1); });
  const where = locale(lang);
  const options = { calendar: "gregory" } as const;
  let start = 1;
  try {
    const info = new Intl.Locale(where ?? "en") as any;
    start = (info.getWeekInfo?.() ?? info.weekInfo)?.firstDay ?? 1;
  } catch { /* Monday */ }
  const lead = (month.getDay() - start + 7) % 7;
  const days = new Date(month.getFullYear(), month.getMonth() + 1, 0).getDate();
  const move = (n: number) => new Date(month.getFullYear(), month.getMonth() + n, 1);
  const name = new Intl.DateTimeFormat(where, { ...options, weekday: "narrow" });
  const full = new Intl.DateTimeFormat(where, { ...options, dateStyle: "full" });
  const number = new Intl.NumberFormat(where, { useGrouping: false });
  const can = (d: Date) => !(first && d < first) && !(last && d > last);
  return (
    <div class="calendar">
      <div class="month">
        <button type="button" aria-label="←" disabled={!!first && month <= first} onClick={() => setMonth(move(-1))}><ChevronLeft size={18} class="flip" /></button>
        <b aria-live="polite">{new Intl.DateTimeFormat(where, { ...options, month: "long", year: "numeric" }).format(month)}</b>
        <button type="button" aria-label="→" disabled={!!last && move(1) > last} onClick={() => setMonth(move(1))}><ChevronRight size={18} class="flip" /></button>
      </div>
      <div class="days">
        {/* 4 January 2026 was a Sunday. */}
        {[0, 1, 2, 3, 4, 5, 6].map((i) => <span key={i} aria-hidden="true">{name.format(new Date(2026, 0, 4 + ((start + i) % 7)))}</span>)}
        {Array.from({ length: lead }, (_, i) => <i key={`e${i}`} />)}
        {Array.from({ length: days }, (_, i) => {
          const d = new Date(month.getFullYear(), month.getMonth(), i + 1);
          return <button type="button" key={i} class={iso(d) === iso(today) ? "today" : ""} disabled={!can(d)} aria-label={full.format(d)} onClick={() => onPick(iso(d))}>{number.format(i + 1)}</button>;
        })}
      </div>
    </div>
  );
}

function Clock({ lang, min, max, label, onPick }: { lang: string; min?: string; max?: string; label: string; onPick: (time: string) => void }) {
  const minutes = (t: string | undefined, other: number) => { const m = /^(\d\d?):(\d\d)/.exec(t ?? ""); return m ? +m[1] * 60 + +m[2] : other; };
  const [low, high] = [minutes(min, 0), minutes(max, 24 * 60 - 1)];
  const hours = Array.from({ length: 24 }, (_, h) => h).filter((h) => h * 60 + 59 >= low && h * 60 <= high);
  const [hour, setHour] = useState(() => { const now = new Date().getHours(); return hours.includes(now) ? now : hours[0] ?? 0; });
  const parts = Array.from({ length: 12 }, (_, i) => i * 5).filter((m) => hour * 60 + m >= low && hour * 60 + m <= high);
  const [minute, setMinute] = useState(0);
  useEffect(() => { if (!parts.includes(minute)) setMinute(parts[0] ?? 0); }, [hour]);
  const show = new Intl.DateTimeFormat(locale(lang), { hour: "numeric" });
  const two = new Intl.NumberFormat(locale(lang), { minimumIntegerDigits: 2 });
  return (
    <div class="clock" dir="ltr">
      <select aria-label="Hour" value={hour} onChange={(e) => setHour(Number(e.currentTarget.value))}>{hours.map((h) => <option key={h} value={h}>{show.format(new Date(2026, 0, 1, h))}</option>)}</select>
      <b>:</b>
      <select aria-label="Minutes" value={minute} onChange={(e) => setMinute(Number(e.currentTarget.value))}>{parts.map((m) => <option key={m} value={m}>{two.format(m)}</option>)}</select>
      <button type="button" class="ok" onClick={() => onPick(`${String(hour).padStart(2, "0")}:${String(minute).padStart(2, "0")}`)}>{label}</button>
    </div>
  );
}

const FACES = ["😞", "🙁", "😐", "🙂", "😀"];
function Rating({ show, min, max, onPick }: { show?: string; min: number; max: number; onPick: (n: number) => void }) {
  const [over, setOver] = useState(0);
  const all = Array.from({ length: Math.min(11, Math.max(2, max - min + 1)) }, (_, i) => min + i);
  const face = (i: number) => FACES[Math.round((i / (all.length - 1)) * 4)];
  return (
    <div class={`rating ${show || "stars"}`} role="group" onPointerLeave={() => setOver(0)}>
      {all.map((n, i) => (
        <button type="button" key={n} aria-label={String(n)} class={!show && over >= n ? "on" : ""} onPointerEnter={() => setOver(n)} onFocus={() => setOver(n)} onClick={() => onPick(n)}>
          {show === "faces" ? face(i) : show === "numbers" ? n : <svg width="1.900em" height="1.900em" viewBox="0 0 24 24" aria-hidden="true"><path d="M12 2.500l2.900 6 6.600.900-4.800 4.600 1.200 6.500L12 17.300l-5.900 3.200 1.200-6.500L2.500 9.400l6.600-.900z" stroke="currentColor" stroke-width="1.500" stroke-linejoin="round" /></svg>}
        </button>
      ))}
    </div>
  );
}
