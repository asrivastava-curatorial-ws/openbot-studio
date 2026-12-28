// One message: words with light formatting, pictures, sound, video, files, links and sources.
import { Download, ExternalLink, FileText, ThumbsDown, ThumbsUp } from "lucide-preact";
import { useEffect, useState } from "preact/hooks";
import type { Href, Message } from "../lib/types";
import { locale } from "./Ask";

/** Light formatting for replies: headings, bold, italics, code, links, lists and line breaks. Never raw
 *  HTML. Kiosks have no way back from another website, so there links are only text. */
export function Rich({ text, links }: { text: string; links: boolean }) {
  const inline = (line: string): any[] =>
    line.split(/(\*\*[^*]+\*\*|~~[^~]+~~|(?<![\w*])[*_][^*_\s][^*_]*[*_](?![\w*])|`[^`]+`|\[[^\]]+\]\((?:https?:|mailto:|tel:|\/api\/v1\/files\/)[^\s)]+\)|https?:\/\/[^\s<>()]+[^\s<>().,!?;:])/g).map((part, i) => {
      if (!part) return part;
      if (/^\*\*.+\*\*$/s.test(part)) return <b key={i}>{part.slice(2, -2)}</b>;
      if (/^~~.+~~$/s.test(part)) return <s key={i}>{part.slice(2, -2)}</s>;
      if (/^`.+`$/s.test(part)) return <code key={i}>{part.slice(1, -1)}</code>;
      const named = /^\[([^\]]+)\]\((.+)\)$/.exec(part);
      if (named) return links ? <a key={i} href={named[2]} target="_blank" rel="noopener noreferrer">{named[1]}</a> : named[1];
      if (/^[*_].+[*_]$/s.test(part)) return <em key={i}>{part.slice(1, -1)}</em>;
      if (/^https?:\/\//.test(part)) return links ? <a key={i} href={part} target="_blank" rel="noopener noreferrer">{part}</a> : part;
      return part;
    });
  return <>{text.split("\n").filter((l, i, all) => l.trim() || all[i - 1]?.trim()).map((l, i) => {
    const [, mark, rest] = /^\s*([-*•]|\d+[.)])\s+(.*)/.exec(l) ?? [];
    const head = /^#{1,4}\s+(.*)/.exec(l);
    return mark ? <div key={i} class="item" data-mark={/\d/.test(mark) ? mark : "•"}>{inline(rest)}</div> : head ? <div key={i}><b>{inline(head[1])}</b></div> : <div key={i}>{inline(l)}</div>;
  })}</>;
}

/** 2026-12-25 and 15:30 as people write them. */
export function plain(text: string, lang: string) {
  const day = /^(\d{4})-(\d\d)-(\d\d)$/.exec(text);
  const time = /^(\d\d):(\d\d)$/.exec(text);
  const show = (d: Date, o: Intl.DateTimeFormatOptions) => new Intl.DateTimeFormat(locale(lang), { calendar: "gregory", ...o }).format(d);
  return day ? show(new Date(+day[1], +day[2] - 1, +day[3]), { dateStyle: "long" }) : time ? show(new Date(2026, 0, 1, +time[1], +time[2]), { timeStyle: "short" }) : text;
}

/** A square code that phones can read, for screens whose links nobody can take along. */
function Scan({ url }: { url: string }) {
  const [code, setCode] = useState<{ n: number; d: string }>();
  useEffect(() => {
    let gone = false;
    import("../lib/qr").then((m) => { if (!gone) setCode(m.qr(url)); });
    return () => { gone = true; };
  }, [url]);
  return code ? <svg class="qr" viewBox={`0 0 ${code.n} ${code.n}`} role="img" aria-label={url}><rect width={code.n} height={code.n} fill="#fff" /><path d={code.d} fill="#000" /></svg> : null;
}

const ending = (ref: string) => /\.(\w{2,5})(?:[?#]|$)/.exec(ref)?.[1]?.toLowerCase() ?? "";
function Media({ m, src }: { m: Message; src: string }) {
  const kind = /^(audio|video|file):/.exec(m.image!)?.[1] ?? (["mp3", "ogg", "wav", "m4a", "flac"].includes(ending(src)) ? "audio" : ["mp4", "webm", "ogv"].includes(ending(src)) ? "video" : "image");
  if (kind === "audio") return <audio controls preload="metadata" src={src} aria-label={m.alt} />;
  if (kind === "video") return <video controls playsInline preload="metadata" src={src} aria-label={m.alt} />;
  if (kind === "file") return <a class="file" href={src} target="_blank" rel="noopener noreferrer" download><FileText size={18} aria-hidden="true" /><span>{m.alt || (m.role === "user" ? m.text : "") || "File"}</span><Download size={15} aria-hidden="true" /></a>;
  return <img src={src} alt={m.alt ?? ""} />;
}

interface Props {
  m: Message; lang: string; kiosk: boolean; sources: boolean; feedback: boolean;
  s: (key: string) => string; media: (ref: string) => string; onRate: (id: string, up: boolean) => void;
}

export function Said({ m, lang, kiosk, sources, feedback, s, media, onRate }: Props) {
  // A file the visitor sent is named by its link already.
  const words = m.role === "user" ? (m.image?.startsWith("file:") ? "" : plain(m.text, lang)) : m.text;
  return (
    <div class={`msg ${m.role} ${m.image && !words && !m.links?.length ? "bare" : ""}`} lang={m.lang || undefined} dir="auto">
      {m.image && <Media m={m} src={media(m.image)} />}
      {words && <Rich text={words} links={!kiosk} />}
      {!!m.links?.length && <Links list={m.links} kiosk={kiosk} />}
      {sources && !!m.sources?.length && (
        <details class="sources">
          <summary><FileText size={13} aria-hidden="true" /> {s("sources")}</summary>
          {m.sources.map((x, i) => <p key={i}><b>{x.name}{x.page ? `, ${x.page}` : ""}</b><br />{x.text}</p>)}
        </details>
      )}
      {feedback && m.answer && !m.live && (m.rating ? <div class="rate">{s("thanks")}</div> : (
        <div class="rate"><span>{s("helpful")}</span>
          <button type="button" aria-label={s("yes")} title={s("yes")} onClick={() => onRate(m.id, true)}><ThumbsUp size={15} /></button>
          <button type="button" aria-label={s("no")} title={s("no")} onClick={() => onRate(m.id, false)}><ThumbsDown size={15} /></button>
        </div>
      ))}
    </div>
  );
}

function Links({ list, kiosk }: { list: Href[]; kiosk: boolean }) {
  if (kiosk) return <div class="codes">{list.map((l) => <figure key={l.url}><Scan url={l.url} /><figcaption>{l.label}</figcaption></figure>)}</div>;
  return <div class="links">{list.map((l) => <a key={l.url + l.label} href={l.url} target={/^https?:/.test(l.url) ? "_blank" : undefined} rel="noopener noreferrer">{l.label}{/^https?:/.test(l.url) && <ExternalLink size={13} aria-hidden="true" />}</a>)}</div>;
}
