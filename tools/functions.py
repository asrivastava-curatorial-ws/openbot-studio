#!/usr/bin/env python3
"""Writes docs/functions.md from crates/core/src/functions.json, which the studio shows as well.

A test in crates/core/src/funcs.rs keeps that file true: every function has to be in it, and every
example has to give what it says.
"""

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
INTRO = """# Formulas

A formula stands after `=` in a field for values, or inside `{{…}}` in any text. The studio offers names
while you type, and shows what comes out with the values of the last test.

```
=price * people
=if(age < 12, "free", "95 rupees")
={school: name, seats: people + 2}
Dear {{title(name)}}, see you on {{format(day, "d MMMM")}}!
```

| | |
| --- | --- |
| Values | `"text"` or `'text'`, `12.5`, `true`, `[1, 2]`, `{name: "Asha", seats: 2}`, `{...visitor, seats: 3}` |
| Parts | `show.name`, `rows[0].name` (the first is 0), `visitor["first name"]` |
| Sums | `+ - * / %`, where `+` also joins texts |
| Comparing | `== != < <= > >=`, `contains`, `in`, `matches`, whatever the case of the letters |
| Choosing | `and or not` (also `&& \\|\\| !`), `open ? "Come in" : "Closed"`, `nickname \\|\\| name` |

Always there: `last` (what was said last), `lang`, `channel`, `open` (within opening hours) and `contact` (what
is remembered about this person). In automations `event` holds what started them. `secret.name` reads a key
from Settings, Passwords and keys. It only works in tools and in API, email, database and code steps, and never
reaches visitors, exports or the test panel.
"""


def cell(text):
    return str(text).replace("|", "\\|").replace("\n", " ")


out = [INTRO]
for group in json.loads((ROOT / "crates/core/src/functions.json").read_text()):
    out.append(f"\n## {group['group']}\n\n| | | |\n| --- | --- | --- |\n")
    for f in group["list"]:
        example = ""
        if "try" in f and "gives" in f:
            example = f"`{cell(f['try'])}` gives `{cell(json.dumps(f['gives'], ensure_ascii=False))}`"
        out.append(f"| `{cell(f['form'])}` | {cell(f['about'])} | {example} |\n")
(ROOT / "docs/functions.md").write_text("".join(out))
