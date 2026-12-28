// Writes ui/src/fonts.css: one font for the interface, and one for every script the built-in languages
// are written in. Browsers load a file only when a page has letters from its range.
// Usage: node tools/fonts.mjs
import { readFileSync, writeFileSync } from "node:fs";

const root = new URL("../ui/", import.meta.url);
const SCRIPTS = "devanagari kannada bengali tamil telugu gujarati gurmukhi malayalam oriya sinhala ol-chiki meetei-mayek arabic hebrew thai lao khmer myanmar ethiopic georgian armenian".split(" ");

const title = (s) => s.replace(/(^|-)(\w)/g, (_, d, c) => (d ? " " : "") + c.toUpperCase());
const range = (pack, part) => JSON.parse(readFileSync(new URL(`node_modules/@fontsource/${pack}/unicode.json`, root)))[part].replaceAll(",", ", ");
const face = (family, pack, part, weight) =>
  `@font-face { font-family: "${family}"; font-weight: ${weight}; font-display: swap; src: url("@fontsource/${pack}/files/${pack}-${part}-${weight}-normal.woff2") format("woff2"); unicode-range: ${range(pack, part)}; }`;

const out = ["/* Made by tools/fonts.mjs. Only woff2: every browser that can run this reads it. */"];
for (const part of ["latin", "latin-ext", "vietnamese", "cyrillic", "cyrillic-ext", "greek"]) for (const w of [400, 500, 700]) out.push(face("JetBrains Mono", "jetbrains-mono", part, w));
for (const s of SCRIPTS) for (const w of [400, 700]) out.push(face(`Noto Sans ${title(s)}`, `noto-sans-${s}`, s, w));
for (const w of [400, 700]) out.push(face("Noto Serif Tibetan", "noto-serif-tibetan", "tibetan", w));
out.push(face("Noto Nastaliq Urdu", "noto-nastaliq-urdu", "arabic", 400));
const families = ["JetBrains Mono", ...SCRIPTS.map((s) => `Noto Sans ${title(s)}`), "Noto Serif Tibetan"].map((f) => `"${f}"`).join(", ");
out.push(`:root { --font: ${families}, "Noto Sans", "Noto Sans CJK SC", system-ui, monospace; }`);
out.push("/* Readers of Urdu and Kashmiri expect the hanging style, which needs taller lines. */");
out.push(':lang(ur), :lang(ks), :lang(pnb), :lang(skr) { --font: "JetBrains Mono", "Noto Nastaliq Urdu", "Noto Sans Arabic", system-ui, monospace; font-family: var(--font); line-height: 2.1; }');
writeFileSync(new URL("src/fonts.css", root), out.join("\n") + "\n");
