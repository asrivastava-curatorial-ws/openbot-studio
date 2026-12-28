#!/usr/bin/env python3
"""Fills the language files in crates/core/lang with what Unicode knows about each language.

    python3 build.py --cldr DIR [--phrases phrases] [CODE ...]

DIR holds the unpacked npm packages cldr-core, cldr-localenames-full, cldr-numbers-full,
cldr-dates-full, cldr-misc-full and cldr-rbnf. Needs PyICU for number words.

Names, scripts, alphabets, months, weekdays and number words come from Unicode CLDR (Unicode licence).
The phrases a bot says itself, and the words for yes, no and goodbye, are not in CLDR. An AI model wrote
the first version of most of them; they live in the language files, marked `draft` until a speaker has read
them, and new ones start in `phrases/*.txt`. Running this again never changes them.
"""
import argparse, json, os, random, re, unicodedata

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "../../crates/core/lang")
KEYS = json.load(open(os.path.join(OUT, "en.json"), encoding="utf-8"))["strings"].keys()
# These come from smalltalk.txt.
SMALL = ("hello", "welcome", "bye", "more")
# Said when people meet and when they part.
BOTH = {"it": ["ciao"], "hu": ["szia", "sziasztok"], "cs": ["čau", "ahoj"], "sk": ["čau", "ahoj"], "de": ["servus"], "hr": ["bok"],
        "bs": ["ćao", "selam"], "sr": ["ћао", "ćao"], "lv": ["čau"], "fr": ["salut"], "ro": ["salut"], "sl": ["živjo"], "sat": ["ᱡᱚᱦᱟᱨ"], "vi": ["chào"]}

ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
ap.add_argument("--cldr", required=True)
ap.add_argument("--phrases", default=os.path.join(HERE, "phrases"))
ap.add_argument("codes", nargs="*")
args = ap.parse_args()


def load(*parts):
    path = os.path.join(args.cldr, *parts)
    return json.load(open(path, encoding="utf-8")) if os.path.exists(path) else None


LIKELY = load("cldr-core/supplemental/likelySubtags.json")["supplemental"]["likelySubtags"]
META = load("cldr-core/scriptMetadata.json")["scriptMetadata"]
ENGLISH = load("cldr-localenames-full/main/en/languages.json")["main"]["en"]["localeDisplayNames"]["languages"]
# What Unicode calls some languages is not what their speakers or these files do.
NAMES = {"bn": "Bengali", "nb": "Norwegian", "or": "Odia", "mni": "Manipuri (Meitei)", "ckb": "Kurdish (Sorani)", "ku": "Kurdish (Kurmanji)", "zh": "Chinese (Simplified)", "zh-Hant": "Chinese (Traditional)", "yue": "Cantonese", "fil": "Filipino", "ks": "Kashmiri", "sd": "Sindhi", "ny": "Chichewa", "raj": "Rajasthani", "hne": "Chhattisgarhi"}
# Where Unicode's own data is mistaken, uses a calendar nobody dates a visit with, or has nothing.
FIXES = {
    "si": {"dates": {"months": ["ජනවාරි", "පෙබරවාරි", "මාර්තු", "අප්‍රේල්", "මැයි", "ජූනි", "ජූලි", "අගෝස්තු", "සැප්තැම්බර්", "ඔක්තෝබර්", "නොවැම්බර්", "දෙසැම්බර්"]}},
    # Ten digits, so that voices can at least read numbers digit by digit.
    "mni": {"numbers": {"words": ["ফুন", "অমা", "অনি", "অহুম", "মরি", "মঙা", "তরুক", "তরেৎ", "নীপান", "মাপন"]}},
    "brx": {"numbers": {"words": ["लाथिख'", "से", "नै", "थाम", "ब्रै", "बा", "द'", "स्नि", "दाइन", "गु"]}},
    "raj": {"dates": {"months": ["जनवरी", "फरवरी", "मार्च", "अप्रैल", "मई", "जून", "जुलाई", "अगस्त", "सितंबर", "अक्टूबर", "नवंबर", "दिसंबर"], "days": ["सोमवार", "मंगळवार", "बुधवार", "बिस्पतवार", "सुकरवार", "सनीवार", "रविवार"], "near": ["काल", "आज", "काल सुबै|आवती काल", "परसूं"], "units": ["दिन", "हफ्तो", "महीनो", "साल"], "order": "dmy", "long": "{d} {month} {y}", "am": ["सुबै"], "pm": ["दोपारी", "सिंझ्या", "रात"]}},
    "hne": {"dates": {"months": ["जनवरी", "फरवरी", "मार्च", "अप्रैल", "मई", "जून", "जुलाई", "अगस्त", "सितंबर", "अक्टूबर", "नवंबर", "दिसंबर"], "days": ["सोमवार", "मंगलवार", "बुधवार", "बिरस्पत", "सुकरवार", "सनीचर", "इतवार"], "near": ["काली", "आज", "काली बिहनिया|अवइया काली", "परनदिन"], "units": ["दिन", "हफ्ता", "महीना", "बछर"], "order": "dmy", "long": "{d} {month} {y}", "am": ["बिहनिया"], "pm": ["मंझनिया", "संझा", "रात"]}},
    "sa": {"dates": {"months": ["जनवरी", "फेब्रुवरी", "मार्च", "एप्रिल", "मई", "जून", "जुलै", "अगस्त", "सितम्बर", "अक्टूबर", "नवम्बर", "डिसेम्बर"], "short": []}},
    "mn": {"dates": {"months": [f"{w} сар|{w} сарын" for w in ("нэгдүгээр", "хоёрдугаар", "гуравдугаар", "дөрөвдүгээр", "тавдугаар", "зургаадугаар", "долоодугаар", "наймдугаар", "есдүгээр", "аравдугаар", "арван нэгдүгээр", "арван хоёрдугаар")], "short": [f"{n}-р сар|{n}-р сарын|{n} сар|{n} сарын" for n in range(1, 13)]}},
    "yo": {"dates": {"long": "{d} {month} {y}"}},
    "lt": {"dates": {"long": "{y} m. {month} {d} d."}},
    "fr": {"numbers": {"more": [["cent", 100], ["cents", 100], ["mille", 1000], ["million", 1000000], ["millions", 1000000], ["milliard", 1000000000], ["milliards", 1000000000]]}},
    "ny": {"dates": {"months": ["Januwale", "Febuluwale", "Malichi", "Epulo", "Mayi", "Juni", "Julayi", "Ogasiti", "Seputembala", "Okutobala", "Novembala", "Disembala"], "days": ["Lolemba", "Lachiwiri", "Lachitatu", "Lachinayi", "Lachisanu", "Loweruka", "Lamlungu"], "near": ["dzulo", "lero", "mawa", "mkucha"], "units": ["tsiku", "sabata", "mwezi", "chaka"], "order": "dmy", "long": "{d} {month} {y}"}},
    "ht": {"dates": {"months": ["janvye", "fevriye", "mas", "avril", "me", "jen", "jiyè", "out", "septanm", "oktòb", "novanm", "desanm"], "days": ["lendi", "madi", "mèkredi", "jedi", "vandredi", "samdi", "dimanch"], "near": ["yè", "jodi a", "demen", "apre demen"], "units": ["jou", "semèn", "mwa", "ane"], "order": "dmy", "long": "{d} {month} {y}", "am": ["maten"], "pm": ["apremidi", "aswè"]}},
    "la": {"dates": {"months": ["Ianuarii", "Februarii", "Martii", "Aprilis", "Maii", "Iunii", "Iulii", "Augusti", "Septembris", "Octobris", "Novembris", "Decembris"], "short": ["Ian", "Feb", "Mart", "Apr", "Mai", "Iun", "Iul", "Aug", "Sept", "Oct", "Nov", "Dec"], "days": ["dies Lunae", "dies Martis", "dies Mercurii", "dies Iovis", "dies Veneris", "dies Saturni", "dies Solis"], "near": ["heri", "hodie", "cras", "perendie"], "units": ["dies", "hebdomada", "mensis", "annus"], "order": "dmy", "long": "{d} {month} {y}", "am": ["mane"], "pm": ["vesperi"]}},
    "tcy": {"dates": {"months": ["ಜನವರಿ", "ಫೆಬ್ರವರಿ", "ಮಾರ್ಚ್", "ಏಪ್ರಿಲ್", "ಮೇ", "ಜೂನ್", "ಜುಲೈ", "ಆಗಸ್ಟ್", "ಸೆಪ್ಟೆಂಬರ್", "ಅಕ್ಟೋಬರ್", "ನವೆಂಬರ್", "ಡಿಸೆಂಬರ್"], "days": ["ಸೋಮಾರ", "ಅಂಗಾರೆ", "ಬುದಾರ", "ಗುರುವಾರ", "ಶುಕ್ರಾರ", "ಶನಿವಾರ", "ಐತಾರ"], "near": ["ಕೋಡೆ", "ಇನಿ", "ಎಲ್ಲೆ", "ಎಲ್ಲಂಜಿ"], "units": ["ದಿನ", "ವಾರ", "ತಿಂಗೊಳು", "ವರ್ಸೊ"], "order": "dmy", "long": "{d} {month} {y}", "am": ["ಕಾಂಡೆ"], "pm": ["ಮಧ್ಯಾನ್ನ", "ಬಯ್ಯ"]}},
}
SCRIPTS = {"raj": "Deva", "hne": "Deva", "mni": "Beng", "ks": "Arab", "sd": "Arab", "sat": "Olck", "pa": "Guru", "zh": "Hans", "zh-Hant": "Hant", "yue": "Hant", "ku": "Latn", "ckb": "Arab", "sr": "Cyrl", "uz": "Latn", "az": "Latn", "bs": "Latn", "mn": "Cyrl", "ha": "Latn", "ms": "Latn"}
NATIVE = {"mni": "মৈতৈলোন্", "bho": "भोजपुरी", "mai": "मैथिली", "doi": "डोगरी", "brx": "बर'", "sat": "ᱥᱟᱱᱛᱟᱲᱤ", "kok": "कोंकणी", "sa": "संस्कृतम्", "ks": "کٲشُر", "sd": "سنڌي", "zh": "简体中文", "zh-Hant": "繁體中文", "yue": "粵語", "tl": "Tagalog", "fil": "Filipino", "ckb": "کوردیی ناوەندی", "ku": "Kurdî", "nb": "Norsk", "la": "Latina", "ht": "Kreyòl ayisyen", "ny": "Chichewa", "ka": "ქართული", "tn": "Setswana", "st": "Sesotho", "ts": "Xitsonga", "gn": "Avañe'ẽ", "hne": "छत्तीसगढ़ी", "tcy": "ತುಳು", "raj": "राजस्थानी"}


# Languages whose voices know only letters, so that every number has to be spelt out exactly.
SPELLED = {"bg", "et", "hr", "ga", "mt"}
INDIAN = {"bn", "gu", "mr", "ta", "te", "ml", "pa", "or", "ur", "ne", "sa", "hi", "kn", "as", "si"}


def main(kind, code, name):
    for c in (code, code.split("-")[0]):
        data = load(kind, "main", c, name)
        if data:
            return data["main"][c]
    return None


def dig(d, *keys):
    for k in keys:
        d = d.get(k) if isinstance(d, dict) else None
    return d


def real(value):
    """CLDR marks what it doesn't know, and copies English where a language has nothing."""
    return value if value and "∅" not in value else ""


def script(code):
    if code in SCRIPTS:
        return SCRIPTS[code]
    parts = (LIKELY.get(code) or LIKELY.get(code.split("-")[0]) or "").split("-")
    return parts[1] if len(parts) > 1 else ""


def native(code):
    if code in NATIVE:
        return NATIVE[code]
    names = main("cldr-localenames-full", code, "languages.json")
    name = dig(names, "localeDisplayNames", "languages", code) or ""
    return name[:1].upper() + name[1:]


def alphabet(code):
    chars = dig(main("cldr-misc-full", code, "characters.json"), "characters", "exemplarCharacters") or ""
    out = set()
    # A set such as [a à b {ch} क-ह]: ranges, clusters in braces and escapes.
    for m in re.finditer(r"\{([^}]*)\}|(.)-(.)|\\u([0-9A-Fa-f]{4})|(.)", chars.strip("[]").replace(" ", "")):
        cluster, a, b, esc, one = m.groups()
        if a:
            out.update(chr(c) for c in range(ord(a), ord(b) + 1))
        else:
            out.update(cluster or (chr(int(esc, 16)) if esc else one))
    out |= {c for x in out for c in unicodedata.normalize("NFC", x)}
    letters = "".join(sorted(c for c in out if ord(c) > 127 and c.isalpha()))
    return letters if len(letters) < 200 else ""


def dates(code):
    cal = dig(main("cldr-dates-full", code, "ca-gregorian.json"), "dates", "calendars", "gregorian")
    if not cal:
        return None
    ar = lambda d, keys: [real(d.get(k, "")) for k in keys] if d else []
    m = cal["months"]
    months = ar(m["format"]["wide"], map(str, range(1, 13)))
    if not months or months[0] in ("M01", "Mo1"):
        return None
    alone = ar(m["stand-alone"]["wide"], map(str, range(1, 13)))
    short = ar(m["format"]["abbreviated"], map(str, range(1, 13)))
    # Months take another form beside a day in some languages; people use both.
    short = [" ".join(dict.fromkeys([s.rstrip(".")])) if s != w else "" for s, w in zip(short, months)]
    short = [s or (a if a != w else "") for s, a, w in zip(short, alone, months)]
    week = ("mon", "tue", "wed", "thu", "fri", "sat", "sun")
    days = ar(cal["days"]["format"]["wide"], week)
    fields = dig(main("cldr-dates-full", code, "dateFields.json"), "dates", "fields") or {}
    near = [real(dig(fields, "day", f"relative-type-{n}") or "") for n in ("-1", "0", "1", "2")]
    units = [real(dig(fields, u, "displayName") or "") for u in ("day", "week", "month", "year")]
    if code != "en" and near[1].lower() == "today":
        near, units = [], []
    p = cal["dayPeriods"]["format"]["wide"]
    am = [p.get(k, "") for k in ("am", "morning1", "morning2")]
    pm = [p.get(k, "") for k in ("pm", "afternoon1", "afternoon2", "evening1", "evening2", "night1")]
    clean = lambda ws: list(dict.fromkeys(w for w in ws if w and w.lower() not in ("am", "pm")))
    fmt = lambda f: f if isinstance(f, str) else f.get("_value", "")
    shape = fmt(cal["dateFormats"]["short"])
    order = "".join(c for c in re.sub(r"[^dMy]", "", re.sub(r"'[^']*'", "", shape)).lower() if True)
    order = "".join(dict.fromkeys(order)) or "dmy"
    if code == "en":
        order = "dmy"  # Most of the world's English speakers put the day first. 12/25 is understood too.
    long = re.sub(r"'([^']*)'", r"\1", fmt(cal["dateFormats"]["long"]))
    if code == "en":
        long = "d MMMM y"
    if "MMMM" in long or "LLLL" in long:
        long = re.sub(r"M{4}|L{4}", "{month}", long)
    long = re.sub(r"(?<![{a-z])M{1,2}(?![a-z])", "{m}", long)
    long = re.sub(r"(?<![{a-zA-Z])d{1,2}(?![a-z])", "{d}", long)
    long = re.sub(r"(?<![{a-zA-Z])y{1,4}(?![a-z])", "{y}", long)
    long = re.sub(r"\s*G+\s*", " ", long).strip()
    if "{d}" not in long or "{y}" not in long:
        long = "{d} {month} {y}"
    if not all(ord(c) < 128 for c in long) and re.search(r"[GE]", long):
        long = "{d} {month} {y}"
    return {"months": months, "short": short, "days": days, "near": near, "units": units, "order": order if order in ("dmy", "mdy", "ymd") else "dmy", "long": long, "am": clean(am), "pm": clean(pm)}


def spellout(code):
    """Unicode's rules for the number words of a language, and the names of the sets in them."""
    import icu

    for c in ({"nb": "no"}.get(code, code), code.split("-")[0]):
        path = os.path.join(args.cldr, "cldr-rbnf/rbnf", c.replace("-", "_") + "-SpelloutRules.txt")
        if os.path.exists(path):
            rules = open(path, encoding="utf-8").read()
            f = icu.RuleBasedNumberFormat(rules, icu.Locale(c))
            return rules, f, [f.getRuleSetName(i) for i in range(f.getNumberOfRuleSetNames())]
    return None


def speller(code):
    rules, f, sets = spellout(code) or (None, None, None)
    if not f:
        return None
    want = ("%spellout-cardinal", "%spellout-cardinal-masculine", "%spellout-cardinal-neuter", "%spellout-cardinal-common", "%spellout-numbering")
    pick = next((w for w in want if w in sets), None)
    if not pick:
        return None
    f.setDefaultRuleSet(pick)
    body = rules.split(pick + ":", 1)[1]
    body = re.split(r"\n%", body)[0]
    # `[ >>|x]` means "x when nothing follows", which older libraries print as it stands.
    endings = [(int(m[1].replace(",", "")), m[2]) for m in re.finditer(r"^\s*([\d,]+)(?:/\d+)?>*:[^\n]*\[[^\]\n]*\|([^\]\n]*)\]", body, re.M)]

    def say(n):
        text = re.sub(r"\|[^\s|]*", "", f.format(n)).replace("\u00ad", "").replace("\u200b", "")
        size = max((b for b, _ in endings if b <= n), default=0)
        whole = n >= 20 and size and n % (10 ** (len(str(size)) - 1)) == 0
        if whole and (n < 100 or n % 100 == 0):
            text += next(e for b, e in endings if b == size)
        return text.strip()

    return say


SCALES = (1000, 100_000, 1_000_000, 10_000_000, 1_000_000_000)


def compose(n, w):
    """The number as the engine puts it together, to check it against Unicode's own rules."""
    if n < 100:
        return w["words"][n]
    parts = []
    for s in w["scales"]:
        count, n = divmod(n, s["value"])
        if not count:
            continue
        j = 1 if n else 0
        if count == 1:
            parts.append(s["one"][j])
        elif s.get("each") and count < 100:
            parts.append(s["each"][count - 2][j])
        else:
            form = s["few"] if s.get("few") and count % 10 in (2, 3, 4) and count % 100 not in (12, 13, 14) else s["many"]
            parts.append(compose(count, w) + " " + form[j])
    if n >= 100:
        parts.append(w["hundreds" if n % 100 == 0 else "hundredsJoined"][n // 100 - 1])
        n %= 100
    if n:
        parts.append(w["words"][n])
    return " ".join(parts)


def larger(say, words):
    """Hundreds and the units above them, alone and with more to follow, taken from whole numbers."""
    def before(n, rest):
        """What stands before `rest` in the name of n + rest."""
        text = say(n + rest)
        return text[: -len(words[rest])].strip(" -") if text.endswith(words[rest]) else None

    hundreds = [say(h * 100) for h in range(1, 10)]
    joined = [before(h * 100, 25) or before(h * 100, 1) or hundreds[h - 1] for h in range(1, 10)]
    out = {"words": words, "hundreds": hundreds, "hundredsJoined": joined, "scales": []}
    lakhs = "lakh" in say.kind
    for value in reversed(SCALES):
        if (value in (100_000, 10_000_000)) != lakhs and value not in (1000,):
            continue
        both = lambda n: [say(n), before(n, 25) or say(n)]
        after = lambda k: [t[len(words[k]):].strip(" -") if t.startswith(words[k]) else None for t in both(k * value)]
        many, few = after(25), after(3)
        scale = {"value": value, "one": both(value)}
        odd = None in many or None in after(7) or after(7) != many and lakhs or None in after(2) or None in few
        if None in many and "each" not in say.kind:
            return {}
        scale["many"] = many if None not in many else both(value)
        if odd and "each" in say.kind:
            scale["each"] = [both(k * value) for k in range(2, 100)]
        elif few != many and None not in few:
            scale["few"] = few
        out["scales"].append(scale)
    said = say(1.5)
    if said.startswith(words[1]) and said.endswith(words[5]):
        out["point"] = said[len(words[1]): -len(words[5])].strip()
    return out


def numbers(code):
    say = speller(code)
    if not say:
        return None
    say.kind = (["lakh"] if code in INDIAN else []) + (["each"] if code in INDIAN | SPELLED else [])
    words = [say(n) for n in range(100)]
    if len(set(words)) < 90 or any(re.search(r"\d", w) for w in words):
        return None
    more = {}
    one, two, five = words[1], words[2], words[5]
    for scale in (100, 1000, 10_000, 100_000, 1_000_000, 10_000_000, 1_000_000_000):
        for n, lead in ((1, one), (2, two), (5, five)):
            text = say(n * scale)
            for w in (lead, lead.split()[-1]):
                if text.startswith(w + " "):
                    text = text[len(w) + 1:]
            head = text.split()
            # A scale made of smaller ones ("hundred thousand") adds up by itself.
            if len(head) == 1 and head[0] not in words and head[0] not in more:
                more[head[0]] = scale if n == 1 or text != say(n * scale) else n * scale
    # Voices for these scripts read digits themselves.
    if script(code) in ("Hans", "Hant", "Jpan", "Kore", "Thai", "Laoo", "Khmr", "Mymr"):
        return {"words": words, "more": [[w, v] for w, v in more.items()]}
    big = larger(say, words)
    if not big:
        return {"words": words, "more": [[w, v] for w, v in more.items()]}
    pack = {**big, "more": [[w, v] for w, v in more.items()]}
    plain = lambda t: re.sub(r"[\s-]+", "", t)
    rng = random.Random(7)
    tries = [rng.randrange(100, 10 ** rng.randint(3, 7)) for _ in range(400)]
    wrong = [n for n in tries if plain(compose(n, big)) != plain(say(n))]
    if len(wrong) > 130 and "each" not in say.kind:
        # Put together so differently that wrong numbers would be read out. Its voices read digits.
        return {"words": words, "more": pack["more"]}
    if len(wrong) > 40:
        print(f"  {code}: {len(wrong)} of 400 numbers differ from Unicode's, such as {compose(wrong[0], big)} for {say(wrong[0])}")
    return pack


# Cases nobody uses to choose something or to name a day.
RARE = re.compile("plural|dative|instrumental|locative|prepositional|abessive|ablative|adessive|allative|elative|[^a-z]essive|illative|inessive|translative|partitive|vocative|financial")


def ordinals(code):
    """First, second, third: for choosing one of a list, and for days of the month."""
    _, f, sets = spellout(code) or (None, None, [])
    found = {}
    for name in [s for s in sets if "ordinal" in s and not RARE.search(s)]:
        for n in range(1, 32):
            text = cyrillic(re.sub(r"\|[^\s|]*", "", f.format(n, name)).replace("\u00ad", "").replace("\u200b", "").strip())
            if len(text) > 1 and not re.search(r"\d", text):
                found.setdefault(text.casefold(), [text, n])
    for value, words in spoken(code):
        if value[0] == "n" or value == "last":
            for w in words.split(","):
                found.setdefault(w.strip().casefold(), [w.strip(), -1 if value == "last" else int(value[1:])])
    return list(found.values())


def spoken(code):
    """The lines for a language in numbers.txt."""
    text = open(os.path.join(HERE, "numbers.txt"), encoding="utf-8").read()
    m = re.search(rf"^== {re.escape(code)}\n(.*?)(?=^== |\Z)", text, re.S | re.M)
    return [line.split(":", 1) for line in m[1].strip().split("\n")] if m else []


def cyrillic(text):
    """Unicode's Belarusian numbers hold a few Latin letters."""
    return text.replace("дзi", "дзі").replace("iн", "ін")


def forms(code, pack):
    """Adds the other forms of numbers: by gender and case from Unicode, and those in numbers.txt."""
    found = []
    _, f, sets = spellout(code) or (None, None, [])
    for name in sets:
        if "cardinal" not in name and name != "%spellout-numbering" or "financial" in name:
            continue
        for n in range(1, 11 if code == "fi" else 21):
            text = cyrillic(re.sub(r"\|[^\s|]*", "", f.format(n, name)).replace("\u00ad", "").replace("\u200b", "").strip())
            if len(text) > 1 and not re.search(r"\d", text):
                found.append((text, n))
    for value, words in spoken(code):
        if value == "x":
            stems, ends = words.split("+")
            for stem in stems.split(","):
                stem, n = stem.strip().rsplit("x", 1)
                found += [(stem + end.strip(), int(n)) for end in ends.split(",")]
        elif value.isdigit():
            found += [(w.strip(), int(value)) for w in words.split(",")]
    numbers = {"words": [], **(pack["numbers"] or {})}
    # The Korean four is also a yes.
    have = {w.casefold() for w in [*numbers["words"], *(w for w, _ in numbers.get("more", [])), *pack["yes"], *pack["no"]]}
    more = list(numbers.get("more", []))
    for w, n in found:
        if w.casefold() not in have:
            have.add(w.casefold())
            more.append([w, n])
    nth = ordinals(code)
    names = {w.casefold() for w, _ in nth} if code == "en" else set()
    more = [m for m in more if m[0].casefold() not in names]
    return {**numbers, "more": more, "nth": nth} if more or nth else pack["numbers"]


def phrases(code):
    """Reads a new language's phrases: `key: text` lines, and lists separated by commas."""
    for name in sorted(os.listdir(args.phrases)) if os.path.isdir(args.phrases) else []:
        text = open(os.path.join(args.phrases, name), encoding="utf-8").read()
        m = re.search(rf"^== {re.escape(code)}\b[^\n]*\n(.*?)(?=^== |\Z)", text, re.S | re.M)
        if not m:
            continue
        # The strings stand in the order of en.json, one per line, then the four lists.
        rows = [r.strip() for r in m[1].strip().split("\n") if r.strip()]
        keys = [k for k in KEYS if k not in SMALL]
        if len(rows) != len(keys) + 4:
            raise SystemExit(f"{name}: {code} has {len(rows)} lines instead of {len(keys) + 4}")
        lists = [[w.strip() for w in re.split(r"[,،、]", r) if w.strip()] for r in rows[len(keys):]]
        return {"strings": dict(zip(keys, rows)), "yes": lists[0], "no": lists[1], "exit": lists[2], "filler": lists[3], "draft": True}
    return None


def smalltalk(code, pack):
    """Greetings and thanks. What was corrected in a language file stays."""
    text = open(os.path.join(HERE, "smalltalk.txt"), encoding="utf-8").read()
    m = re.search(rf"^{re.escape(code)} \| (.*)$", text, re.M)
    if not m:
        return
    greet, thank, *said = [part.strip() for part in m[1].split(" | ")]
    for key, words in (("greet", greet), ("thank", thank)):
        pack[key] = pack.get(key) or [w.strip() for w in words.split(", ")]
    for key, words in zip(SMALL, said, strict=True):
        pack["strings"][key] = pack["strings"].get(key) or words
    pack["exit"] += [w for w in BOTH.get(code, []) if w not in pack["exit"]]


def write(pack):
    path = os.path.join(OUT, pack["code"] + ".json")
    one = lambda v: json.dumps(v, ensure_ascii=False)
    lines = []
    for k, v in pack.items():
        if v in ("", [], None, False):
            continue
        if k == "strings" or k == "dates":
            body = ",\n".join(f"    {one(a)}: {one(b)}" for a, b in v.items() if b not in ("", []))
            lines.append(f"  {one(k)}: {{\n{body}\n  }}")
        elif k == "numbers":
            part = lambda b: "[\n" + ",\n".join("      " + one({x: y for x, y in s.items() if y}) for s in b) + "\n    ]"
            body = ",\n".join(f"    {one(a)}: {part(b) if a == 'scales' else one(b)}" for a, b in v.items() if b not in ("", []))
            lines.append(f"  {one(k)}: {{\n{body}\n  }}")
        else:
            lines.append(f"  {one(k)}: {one(v)}")
    open(path, "w", encoding="utf-8").write("{\n" + ",\n".join(lines) + "\n}\n")


def known():
    out = [f[:-5] for f in os.listdir(OUT) if f.endswith(".json")]
    for name in os.listdir(args.phrases) if os.path.isdir(args.phrases) else []:
        out += re.findall(r"^== (\S+)", open(os.path.join(args.phrases, name), encoding="utf-8").read(), re.M)
    return sorted(set(out))


for code in args.codes or known():
    path = os.path.join(OUT, code + ".json")
    old = json.load(open(path, encoding="utf-8")) if os.path.exists(path) else {}
    said = old if old.get("strings") else phrases(code)
    if not said:
        print(code, "has no phrases yet")
        continue
    sc = script(code)
    pack = {"code": code, "name": NAMES.get(code) or old.get("name") or ENGLISH.get(code) or code, "native": old.get("native") or native(code), "script": sc}
    pack["rtl"] = dig(META, sc, "rtl") == "YES"
    pack["draft"] = said.get("draft", False)
    pack["alphabet"] = alphabet(code)
    pack["strings"] = {k: said["strings"].get(k, "") for k in KEYS}
    for k in ("yes", "no", "exit", "greet", "thank", "filler"):
        pack[k] = said.get(k, [])
    smalltalk(code, pack)
    pack["dates"] = {**(dates(code) or {}), **{k: v for k, v in (old.get("dates") or {}).items() if k in ("near", "am", "pm", "clock")}} or None
    count, mine = numbers(code) or {}, old.get("numbers") or {}
    if mine.get("crore"):
        mine.pop("scales", None)
        # Written by hand and tried with real voices. Other spellings are understood too.
        have = set(mine["words"]) | {w for w, _ in mine["more"]}
        mine["more"] += [[w, i] for i, w in enumerate(count.get("words", [])) if w not in have]
        count = {}
    pack["numbers"] = {**count, **mine} or None
    for part, fix in FIXES.get(code, {}).items():
        pack[part] = {**(pack[part] or {}), **fix}
    if code == "lo" and pack["numbers"]:
        # Unicode's Lao numbers hold a few Thai words.
        lao = json.dumps(pack["numbers"], ensure_ascii=False)
        for thai, word in (("ศูนย์", "ສູນ"), ("ร้อย", "ຮ້ອຍ"), ("พัน", "ພັນ"), ("หมื่น", "ໝື່ນ"), ("แสน", "ແສນ"), ("ล้าน", "ລ້ານ"), ("สิบ", "ສິບ")):
            lao = lao.replace(thai, word)
        pack["numbers"] = json.loads(lao)
    if sc == "Cyrl" and pack["numbers"]:
        pack["numbers"] = json.loads(cyrillic(json.dumps(pack["numbers"], ensure_ascii=False)))
    pack["numbers"] = forms(code, pack)
    pack["letters"] = old.get("letters")
    write(pack)
    d = pack["dates"] or {}
    print(code, pack["name"], pack["native"], sc, "rtl" if pack["rtl"] else "", "| months" if d else "| no months", (d.get("months") or [""])[0], d.get("order", ""), d.get("long", ""), "| numbers" if (pack["numbers"] or {}).get("words") else "| no numbers", str((pack["numbers"] or {}).get("more", ""))[:90])
