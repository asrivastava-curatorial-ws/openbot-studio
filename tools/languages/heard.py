#!/usr/bin/env python3
"""Writes crates/server/languages.json: every language the speech recogniser was trained on.

    python3 heard.py --list lang_ids.py --iso iso6393.js --cldr DIR

`lang_ids.py` comes from Omnilingual ASR (its `supported_langs`, such as `hin_Deva`), `iso6393.js` from
the npm package iso-639-3, and DIR is the same as for build.py. A language that has a file in
crates/core/lang is left out: it needs no adding.
"""
import argparse, json, os, re, unicodedata

HERE = os.path.dirname(os.path.abspath(__file__))
ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
ap.add_argument("--list", required=True)
ap.add_argument("--iso", required=True)
ap.add_argument("--cldr", required=True)
args = ap.parse_args()

js = open(args.iso, encoding="utf-8").read()
iso = {}
for block in re.findall(r"\{([^{}]*iso6393:[^{}]*)\}", js):
    field = lambda k: (re.search(rf"\b{k}: (?:'((?:[^'\\]|\\.)*)'|\"([^\"]*)\")", block) or [None, None, None])
    name = field("name")
    one = field("iso6391")
    iso[field("iso6393")[1]] = ((name[1] or name[2] or "").replace("\\'", "'"), one[1] or "")

load = lambda p: json.load(open(p, encoding="utf-8")) if os.path.exists(p) else None
likely = load(f"{args.cldr}/cldr-core/supplemental/likelySubtags.json")["supplemental"]["likelySubtags"]
english = load(f"{args.cldr}/cldr-localenames-full/main/en/languages.json")["main"]["en"]["localeDisplayNames"]["languages"]
packs = {f[:-5] for f in os.listdir(f"{HERE}/../../crates/core/lang")}
# The same languages under codes that differ from the ones our files use.
SAME = {"cmn": "zh", "zho": "zh", "nob": "nb", "nno": "nb", "nor": "nb", "npi": "ne", "ory": "or", "arb": "ar", "pes": "fa", "swh": "sw", "azj": "az", "zsm": "ms", "tgl": "fil", "gom": "kok", "kmr": "ku", "khk": "mn", "uzn": "uz", "plt": "mg", "pbt": "ps", "als": "sq", "lvs": "lv", "ekk": "et", "gaz": "om", "hau": "ha", "snd": "sd", "kas": "ks", "sat": "sat", "ckb": "ckb"}


def native(code):
    data = load(f"{args.cldr}/cldr-localenames-full/main/{code}/languages.json")
    names = data["main"][code]["localeDisplayNames"]["languages"] if data else {}
    name = names.get(code, "")
    return name[:1].upper() + name[1:] if name and name != english.get(code) else ""


rows, seen = [], {}
for item in re.findall(r'"([a-z]{3})_([A-Z][a-z]{3})"', open(args.list, encoding="utf-8").read()):
    three, script = item
    name, two = iso.get(three, (three, ""))
    code = SAME.get(three) or two or three
    seen.setdefault(code, []).append((script, name))
for code, forms in sorted(seen.items()):
    usual = (likely.get(code) or "").split("-")[1:2]
    first = next((f for f in forms if usual and f[0] == usual[0]), forms[0])
    for script, name in forms:
        if (script, name) == first and code in packs:
            continue
        own = code if (script, name) == first else f"{code}-{script}"
        if own in packs or (own != code and script in ("Hans", "Hant")):
            continue
        plain = re.sub(r" \((?:individual language|macrolanguage)\)", "", name)
        rows.append({"code": own, "name": plain + ("" if own == code else f" ({script})"), "native": native(code) if own == code else "", "script": script})
for r in rows:
    if not r["native"]:
        del r["native"]
rows.sort(key=lambda r: unicodedata.normalize("NFD", r["name"]).encode("ascii", "ignore").lower())
out = f"{HERE}/../../crates/server/languages.json"
open(out, "w", encoding="utf-8").write("[\n" + ",\n".join(json.dumps(r, ensure_ascii=False) for r in rows) + "\n]\n")
print(len(rows), "languages,", os.path.getsize(out), "bytes;", len({c for c in seen if c in packs}), "more have files:", sorted(packs - set(seen)))
