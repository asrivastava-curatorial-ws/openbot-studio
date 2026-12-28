import type { ReadonlySignal } from "@preact/signals";
import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import type { Look } from "../lib/types";

export type Mood = "idle" | "listening" | "thinking" | "speaking";

export const FACE = {
  skin: { label: "Skin", options: { "#f1c9a5": "Light", "#d9a171": "Tan", "#b97a4b": "Brown", "#8a5633": "Deep brown", "#5d3822": "Dark" } },
  hair: { label: "Hair colour", options: { "#1b1512": "Black", "#4a2f1d": "Brown", "#9a9a9a": "Grey", "#e9e6e0": "White" } },
  style: { label: "Hair", options: { short: "Short", bob: "Bob", bun: "Bun", long: "Long", none: "None" } },
  hat: { label: "Headwear", options: { none: "None", peta: "Turban", cap: "Guide's cap", scarf: "Headscarf" } },
  beard: { label: "Facial hair", options: { none: "None", moustache: "Moustache", beard: "Beard" } },
  glasses: { label: "Glasses", options: { none: "None", round: "Round", square: "Square" } },
  outfit: { label: "Clothes", options: { shirt: "Shirt", kurta: "Kurta", coat: "Lab coat", saree: "Saree" } },
} as const;

const DEFAULT: Record<string, string> = { skin: "#b97a4b", hair: "#1b1512", style: "short", hat: "none", beard: "none", glasses: "none", outfit: "kurta" };

/** A drawn face whose mouth follows the voice. */
function Face({ look, mood, level }: { look: Look; mood: Mood; level: ReadonlySignal<number> }) {
  const f = { ...DEFAULT, ...look.face };
  const root = useRef<SVGSVGElement>(null);
  const moodRef = useRef(mood);
  moodRef.current = mood;
  // Several faces can be on one page, so each needs its own clip shape.
  const clip = useMemo(() => `mouth-${Math.random().toString(36).slice(2)}`, []);
  useEffect(() => {
    const svg = root.current!;
    const part = (n: string) => svg.querySelector<SVGElement>(`[data-p=${n}]`)!;
    const [mouth, lips, teeth, tongue, lids, eyes, head, brows] = ["mouth", "lips", "teeth", "tongue", "lids", "eyes", "head", "brows"].map(part);
    const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;
    let frame = 0;
    let open = 0;
    let blinkAt = performance.now() + 1500;
    let gaze = [0, 0];
    let gazeAt = 0;
    let seen = [0, 0];
    const draw = (now: number) => {
      frame = requestAnimationFrame(draw);
      const m = moodRef.current;
      open += ((m === "speaking" ? level.value : 0) - open) * 0.5;
      // Louder is wider open; the width breathes a little so vowels differ.
      const w = 17 + (m === "speaking" ? 3 * Math.sin(now / 130) * open : 0) + (m === "listening" ? 1 : 0);
      const h = open * 17;
      const smile = 5 - open * 3;
      const shape = `M${100 - w} 132 Q100 ${132 + smile - h * 0.25} ${100 + w} 132 Q100 ${133 + smile + h * 1.7} ${100 - w} 132Z`;
      mouth.setAttribute("d", shape);
      lips.setAttribute("d", shape);
      teeth.setAttribute("opacity", String(Math.min(1, open * 3)));
      tongue.setAttribute("opacity", String(Math.max(0, open * 2.4 - 0.7)));
      const since = now - blinkAt;
      const shut = since > 0 && since < 150 ? 1 - Math.abs(since - 75) / 75 : 0;
      if (since > 150) blinkAt = now + 2200 + Math.random() * 3800;
      lids.setAttribute("transform", `translate(0 ${92 * (1 - shut)}) scale(1 ${shut})`);
      if (now > gazeAt) {
        gaze = m === "thinking" ? [3, -4] : m === "idle" ? [(Math.random() - 0.5) * 5, (Math.random() - 0.5) * 2] : [0, 0];
        gazeAt = now + 900 + Math.random() * 2600;
      }
      seen = seen.map((v, i) => v + (gaze[i] - v) * 0.12);
      eyes.setAttribute("transform", `translate(${seen[0]} ${seen[1]})`);
      brows.setAttribute("transform", `translate(0 ${m === "listening" ? -3 : m === "thinking" ? -2 : -open * 2})`);
      const sway = calm ? 0 : Math.sin(now / 1700) * 1.2 + (m === "speaking" ? Math.sin(now / 420) * 1.4 : 0) + (m === "listening" ? 3 : 0);
      const nod = calm ? 0 : Math.sin(now / 1300) * 0.9;
      head.setAttribute("transform", `translate(0 ${nod}) rotate(${sway} 100 170)`);
    };
    frame = requestAnimationFrame(draw);
    return () => cancelAnimationFrame(frame);
  }, []);
  const shade = `color-mix(in srgb, ${f.skin} 82%, #5a2d14)`;
  const lip = `color-mix(in srgb, ${f.skin} 55%, #a03440)`;
  const cloth = look.accent || "#2f81f7";
  const covered = f.hat === "scarf";
  return (
    <svg ref={root} viewBox="0 0 200 220" class="face" aria-hidden="true">
      <path d="M22 220c4-34 32-46 78-46s74 12 78 46z" fill={f.outfit === "coat" ? "#eef1f4" : cloth} />
      {f.outfit === "kurta" && <><path d="M86 172l14 12 14-12 4 6-18 16-18-16z" fill="#fff" opacity=".85" /><path d="M100 194v26" stroke="#fff" stroke-width="2" opacity=".6" /></>}
      {f.outfit === "shirt" && <path d="M80 174l20 20 20-20 8 6-20 26-8-10-8 10-20-26z" fill="#fff" opacity=".9" />}
      {f.outfit === "coat" && <><path d="M84 172l16 22 16-22 10 6-20 42H94l-20-42z" fill={cloth} /><path d="M74 178l20 42M126 178l-20 42" stroke="#c9d1d9" stroke-width="2" fill="none" /></>}
      {f.outfit === "saree" && <path d="M44 184c30-6 62 8 88 36H60c-14 0-22-22-16-36z" fill="#fff" opacity=".35" />}
      <g data-p="head">
        {!covered && f.style === "long" && <path d="M44 96c0-46 26-66 56-66s56 20 56 66c0 40 4 66-8 82H52c-12-16-8-42-8-82z" fill={f.hair} />}
        {!covered && f.style === "bob" && <path d="M46 96c0-46 24-66 54-66s54 20 54 66c0 30-4 46-14 50H60c-10-4-14-20-14-50z" fill={f.hair} />}
        {!covered && f.style === "bun" && <circle cx="100" cy="24" r="17" fill={f.hair} />}
        <path d="M86 150h28v28c-8 9-20 9-28 0z" fill={shade} />
        {!covered && <><ellipse cx="51" cy="104" rx="8" ry="12" fill={shade} /><ellipse cx="149" cy="104" rx="8" ry="12" fill={shade} /></>}
        <path d="M52 92c0-34 20-52 48-52s48 18 48 52c0 42-22 70-48 70s-48-28-48-70z" fill={f.skin} />
        {f.beard === "beard" && <path d="M54 108c2 38 22 58 46 58s44-20 46-58c-6 12-14 14-22 12-8-3-16-3-24-3s-16 0-24 3c-8 2-16 0-22-12z" fill={f.hair} />}
        <g fill="#fff"><ellipse cx="80" cy="98" rx="10" ry="8.500" /><ellipse cx="120" cy="98" rx="10" ry="8.500" /></g>
        <g data-p="eyes"><g fill="#2b1a12"><circle cx="80" cy="98.500" r="5" /><circle cx="120" cy="98.500" r="5" /></g><g fill="#fff"><circle cx="82" cy="96.500" r="1.600" /><circle cx="122" cy="96.500" r="1.600" /></g></g>
        <g data-p="lids" fill={shade}><rect x="68" y="88" width="24" height="20" rx="9" /><rect x="108" y="88" width="24" height="20" rx="9" /></g>
        <g data-p="brows" stroke={f.hair === "#e9e6e0" ? "#b8b2a8" : f.hair} stroke-width="4" stroke-linecap="round" fill="none"><path d="M69 84q11-6 21-2" /><path d="M110 82q10-4 21 2" /></g>
        <path d="M100 100q-6 14-3 17t8 0" stroke={shade} stroke-width="3" fill="none" stroke-linecap="round" />
        <clipPath id={clip}><path data-p="mouth" d="M83 132Q100 137 117 132Q100 138 83 132Z" /></clipPath>
        <g clip-path={`url(#${clip})`}><rect x="70" y="120" width="60" height="50" fill="#5b1a22" /><rect data-p="teeth" x="84" y="126" width="32" height="9" rx="3" fill="#fff" opacity="0" /><ellipse data-p="tongue" cx="100" cy="154" rx="13" ry="9" fill="#d9626b" opacity="0" /></g>
        <path data-p="lips" stroke={lip} stroke-width="3" stroke-linejoin="round" fill="none" />
        {f.beard === "moustache" && <path d="M76 126c6-9 18-9 24-3 6-6 18-6 24 3-8 3-16 2-24-1-8 3-16 4-24 1z" fill={f.hair} />}
        {f.glasses === "round" && <g fill="none" stroke="#1f2937" stroke-width="3"><circle cx="80" cy="98" r="15" /><circle cx="120" cy="98" r="15" /><path d="M95 97q5-3 10 0M65 95l-13-3M135 95l13-3" /></g>}
        {f.glasses === "square" && <g fill="none" stroke="#1f2937" stroke-width="3"><rect x="64" y="86" width="32" height="24" rx="4" /><rect x="104" y="86" width="32" height="24" rx="4" /><path d="M96 96h8M64 94l-12-2M136 94l12-2" /></g>}
        {!covered && f.style !== "none" && f.hat === "none" && <path d={f.style === "short" ? "M50 92c-4-40 20-62 50-62s54 22 50 62c-4-16-10-26-18-30-18 8-46 8-62-4-10 8-16 18-20 34z" : "M50 96c-2-42 20-64 50-64s52 22 50 64c-6-22-18-36-40-42-18 6-46 14-60 42z"} fill={f.hair} />}
        {f.hat === "peta" && <><path d="M46 78c-4-40 24-60 54-60s58 20 54 60c-16-12-36-17-54-17s-38 5-54 17z" fill="#f4efe2" /><path d="M46 78c16-14 36-18 54-18s38 4 54 18l-2-13C136 52 118 48 100 48s-36 4-52 17z" fill="#d4a017" /><path d="M60 40c22-14 58-14 80 0M54 54c28-16 64-16 92 0" stroke="#d9d0b8" stroke-width="2.500" fill="none" /></>}
        {f.hat === "cap" && <><path d="M50 72c0-30 22-44 50-44s50 14 50 44z" fill={cloth} /><path d="M46 72c30-10 78-10 108 0 4 6 2 9-4 9-28-8-72-8-100 0-6 0-8-3-4-9z" fill="#0d1117" opacity=".75" /></>}
        {covered && <path d="M100 26c36 0 58 26 58 66 0 44-14 76-58 90-44-14-58-46-58-90 0-40 22-66 58-66zm0 22c-26 0-42 18-42 48 0 34 18 58 42 58s42-24 42-58c0-30-16-48-42-48z" fill={cloth} fill-rule="evenodd" />}
      </g>
    </svg>
  );
}

function Model({ url, mood, level }: { url: string; mood: Mood; level: ReadonlySignal<number> }) {
  const box = useRef<HTMLDivElement>(null);
  const moodRef = useRef(mood);
  moodRef.current = mood;
  const [problem, setProblem] = useState("");
  useEffect(() => {
    let stop: (() => void) | undefined;
    let gone = false;
    // The 3D code is large, so it is only fetched for bots that use a 3D avatar.
    import("./vrm").then((m) => m.show(box.current!, url, () => moodRef.current, () => level.value))
      .then((f) => { if (gone) f(); else stop = f; })
      .catch((e) => { console.error(e); setProblem("The 3D avatar couldn't be shown."); });
    return () => { gone = true; stop?.(); };
  }, [url]);
  return <div ref={box} class="vrm">{problem && <span class="dim small">{problem}</span>}</div>;
}

export function Avatar({ look, mood, level, media, large }: { look: Look; mood: Mood; level: ReadonlySignal<number>; media: (ref: string) => string; large?: boolean }) {
  const a = look.avatar || "🤖";
  if (a === "face") return <Face look={look} mood={mood} level={level} />;
  if (a.startsWith("vrm:")) return large ? <Model url={media(`asset:${a.slice(4)}`)} mood={mood} level={level} /> : <span class="emoji">🧑</span>;
  // A picture or emoji swells a little with the voice.
  const pulse = { transform: `scale(${1 + level.value * 0.12})` };
  if (a.startsWith("asset:")) return <img src={media(a)} alt="" class="photo" style={pulse} />;
  return <span class="emoji" style={pulse}>{a}</span>;
}
