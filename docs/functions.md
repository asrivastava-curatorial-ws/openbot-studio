# Formulas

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
| Choosing | `and or not` (also `&& \|\| !`), `open ? "Come in" : "Closed"`, `nickname \|\| name` |

Always there: `last` (what was said last), `lang`, `channel`, `open` (within opening hours) and `contact` (what
is remembered about this person). In automations `event` holds what started them. `secret.name` reads a key
from Settings, Passwords and keys. It only works in tools and in API, email, database and code steps, and never
reaches visitors, exports or the test panel.

## Text

| | | |
| --- | --- | --- |
| `lower(text)` | Small letters | `lower("Hampi")` gives `"hampi"` |
| `upper(text)` | Capital letters | `upper("hampi")` gives `"HAMPI"` |
| `title(text)` | A capital letter for every word | `title("steam engine hall")` gives `"Steam Engine Hall"` |
| `trim(text)` | Without the spaces around it | `trim("  dome ")` gives `"dome"` |
| `cut(text, letters)` | The beginning, up to so many letters | `cut("The dome opened in 1965", 9)` gives `"The dome…"` |
| `len(value)` | How many letters, entries or fields it has | `len("dome")` gives `4` |
| `replace(text, old, new)` | Puts one text in place of another | `replace("10-12", "-", " to ")` gives `"10 to 12"` |
| `replace_pattern(text, pattern, new)` | The same with a regular expression. `$1` is what was in its brackets | `replace_pattern("Hall 3", "(\w+) (\d)", "$2: $1")` gives `"3: Hall"` |
| `split(text, separator)` | Cuts a text into a list | `split("dome, hall", ",")` gives `["dome", "hall"]` |
| `join(list, separator)` | Makes one text of a list | `join(["dome", "hall"], ", ")` gives `"dome, hall"` |
| `lines(text)` | Its lines as a list, without empty ones | `lines("one\n\ntwo")` gives `["one", "two"]` |
| `contains(value, part)` | Whether a text has this part, or a list this entry. Case doesn't matter | `contains("Steam Engine", "engine")` gives `true` |
| `starts(text, beginning)` | Whether it starts with this | `starts("Hall 3", "hall")` gives `true` |
| `ends(text, end)` | Whether it ends with this | `ends("map.pdf", ".pdf")` gives `true` |
| `matches(text, pattern)` | Whether a regular expression fits | `matches("KA-01", "[A-Z]{2}-\d+")` gives `true` |
| `extract(text, pattern)` | What fits a regular expression first, or what is in its brackets | `extract("Invoice INV-204 of May", "INV-(\d+)")` gives `"204"` |
| `extract_all(text, pattern)` | Everything that fits | `extract_all("2 adults, 3 children", "\d+")` gives `["2", "3"]` |
| `pad(text, letters, fill)` | Fills it up at the front | `pad(7, 3, "0")` gives `"007"` |
| `slug(text)` | For file names and addresses | `slug("Steam & Power Hall")` gives `"steam-power-hall"` |
| `text(value)` | Any value as text | `text(12.5)` gives `"12.5"` |

## Numbers

| | | |
| --- | --- | --- |
| `number(value)` | The number in a text, or nothing | `number("42")` gives `42` |
| `round(number, places)` | Rounds. Without places, to a whole number | `round(3.14159, 2)` gives `3.14` |
| `floor(number)` | The whole number below | `floor(3.9)` gives `3` |
| `ceil(number)` | The whole number above | `ceil(3.1)` gives `4` |
| `abs(number)` | Without its sign | `abs(-5)` gives `5` |
| `min(a, b, …)` | The smallest of several numbers | `min(3, 8)` gives `3` |
| `max(a, b, …)` | The largest of several numbers | `max(3, 8)` gives `8` |
| `format_number(number, places, "in")` | With commas. `"in"` sets them the Indian way | `format_number(1234567.5, 2, "in")` gives `"12,34,567.50"` |

## Dates and times

| | | |
| --- | --- | --- |
| `today()` | Today's date, such as 2026-12-23 |  |
| `now()` | The time of day, such as 14:30 |  |
| `hour()` | The hour, from 0 to 23 |  |
| `weekday()` | The day of the week: 1 is Monday, 7 is Sunday |  |
| `stamp()` | Date, time and zone, such as 2026-12-23T14:30:00+05:30 |  |
| `weekday_of(date)` | The day of the week of a date | `weekday_of("2026-12-25")` gives `5` |
| `add_days(date, days)` | A date so many days later, or earlier with a minus | `add_days("2026-12-30", 3)` gives `"2027-01-02"` |
| `days_until(date)` | How many days there are until then |  |
| `add_time(date, count, unit)` | Adds minutes, hours, days, weeks, months or years | `add_time("2026-01-31", 1, "month")` gives `"2026-02-28"` |
| `between(from, to, unit)` | How much time lies between two dates | `between("2026-12-23 10:00", "2026-12-23 12:30", "hours")` gives `2.5` |
| `format(date, pattern)` | Writes a date by a pattern: `d MMMM yyyy`, `EEE dd.MM.`, `h:mm a` | `format("2026-12-25 14:05", "d MMM yyyy, h:mm a")` gives `"25 Dec 2026, 2:05 pm"` |
| `read_date(text)` | Reads a date as emails, feeds and services write it | `read_date("2026-12-25")` gives `"2026-12-25"` |
| `unix(date)` | Seconds since 1970, of a date or of now | `unix("2026-01-01T00:00:00Z")` gives `1767225600` |
| `from_unix(seconds)` | The date and time of such a number | `len(from_unix(1767225600))` gives `16` |
| `utc(date)` | The same moment as services write it, such as 2026-12-23T09:00:00Z | `utc("2026-12-25T10:00:00+05:30")` gives `"2026-12-25T04:30:00Z"` |

## Lists

| | | |
| --- | --- | --- |
| `len(list)` | How many entries it has | `len([4, 5, 6])` gives `3` |
| `item(list, number)` | One entry. 1 is the first, -1 the last | `item(["a", "b", "c"], -1)` gives `"c"` |
| `first(list, count)` | The first so many | `first([4, 5, 6], 2)` gives `[4, 5]` |
| `filter(list, rule)` | Keeps the entries that fit. `it` is the entry, and `i` its number | `filter([4, 9, 2], it > 3)` gives `[4, 9]` |
| `map(list, value)` | Makes something of every entry | `map([1, 2], it * 10)` gives `[10, 20]` |
| `find(list, rule)` | The first entry that fits | `find([{"n": 1}, {"n": 5}], it.n > 3)` gives `{"n": 5}` |
| `any(list, rule)` | Whether one of them fits | `any([1, 5], it > 4)` gives `true` |
| `all(list, rule)` | Whether all of them fit | `all([1, 5], it > 4)` gives `false` |
| `count(list, rule)` | How many fit | `count([1, 5, 7], it > 4)` gives `2` |
| `sort(list, column)` | In order, by a column if there is one | `sort([3, 1, 2])` gives `[1, 2, 3]` |
| `sort_by(list, value, down)` | In order of anything worked out. `true` puts the largest first | `sort_by(["ccc", "a", "bb"], len(it), true)` gives `["ccc", "bb", "a"]` |
| `reverse(list)` | The other way round | `reverse([1, 2])` gives `[2, 1]` |
| `unique(list)` | Without doubles | `unique(["a", "b", "a"])` gives `["a", "b"]` |
| `column(rows, name)` | One column of the rows as a list | `column([{"n": 1}, {"n": 2}], "n")` gives `[1, 2]` |
| `where(rows, name, value)` | The rows with this value in a column | `where([{"d": "Mon"}, {"d": "Tue"}], "d", "Tue")` gives `[{"d": "Tue"}]` |
| `sum(list, column)` | Adds up | `sum([{"n": 2}, {"n": 3}], "n")` gives `5` |
| `average(list, column)` | The mean | `average([2, 4])` gives `3` |
| `smallest(list, column)` | The smallest value: a number, a date or a text | `smallest(["2026-03-01", "2026-01-15"])` gives `"2026-01-15"` |
| `largest(list, column)` | The largest value | `largest([2, 9, 4])` gives `9` |
| `group(rows, column)` | The rows by the values of a column | `keys(group([{"d": "Mon"}, {"d": "Tue"}, {"d": "Mon"}], "d"))` gives `["Mon", "Tue"]` |
| `push(list, value)` | With one more entry at the end | `push([1, 2], 3)` gives `[1, 2, 3]` |
| `chunk(list, size)` | Cuts it into lists of this size | `chunk([1, 2, 3], 2)` gives `[[1, 2], [3]]` |
| `flat(lists)` | Makes one list of several | `flat([[1], [2, 3]])` gives `[1, 2, 3]` |
| `range(from, to)` | The numbers from one to another | `range(1, 4)` gives `[1, 2, 3, 4]` |
| `each(value, path)` | Everything at a path, where `*` stands for every entry | `each({"days": [{"max": 28}, {"max": 30}]}, "days.*.max")` gives `[28, 30]` |

## Objects

| | | |
| --- | --- | --- |
| `keys(object)` | The names of its fields | `keys({"a": 1, "b": 2})` gives `["a", "b"]` |
| `values(object)` | What is in its fields | `values({"a": 1, "b": 2})` gives `[1, 2]` |
| `entries(object)` | A list with `key` and `value` | `entries({"a": 1})` gives `[{"key": "a", "value": 1}]` |
| `from_entries(list)` | The way back | `from_entries([{"key": "a", "value": 1}])` gives `{"a": 1}` |
| `merge(a, b, …)` | Puts objects or lists together. Later fields win | `merge({"a": 1}, {"b": 2})` gives `{"a": 1, "b": 2}` |
| `pick(value, name, …)` | Only these fields, of an object or of every row | `pick({"a": 1, "b": 2}, "a")` gives `{"a": 1}` |
| `omit(value, name, …)` | All but these fields | `omit({"a": 1, "b": 2}, "a")` gives `{"b": 2}` |

## Choosing

| | | |
| --- | --- | --- |
| `if(condition, then, else)` | One of two values | `if(12 < 18, "child", "adult")` gives `"child"` |
| `default(value, otherwise)` | Something else when there is nothing | `default("", "none")` gives `"none"` |
| `empty(value)` | Whether there is nothing in it | `empty([])` gives `true` |
| `kind(value)` | `text`, `number`, `yesno`, `list`, `object` or `nothing` | `kind([1])` gives `"list"` |

## Files and formats

| | | |
| --- | --- | --- |
| `json(value)` | As JSON | `json({"a": 1})` gives `"{\"a\":1}"` |
| `read_json(text)` | The value in JSON | `read_json("[1, 2]")` gives `[1, 2]` |
| `csv(rows)` | Rows as CSV | `csv([{"a": 1, "b": "x"}])` gives `"a,b\r\n1,x\r\n"` |
| `read_csv(text)` | CSV as rows. The first line has the names | `read_csv("a,b\n1,x")` gives `[{"a": 1, "b": "x"}]` |
| `read_xml(text)` | XML as fields and lists | `read_xml("<show><name>Dome</name></show>").show.name` gives `"Dome"` |
| `read_feed(text)` | The entries of an RSS or Atom feed | `len(read_feed("<rss><channel><item><title>New</title></item></channel></rss>"))` gives `1` |
| `html(markdown)` | Markdown as a web page | `html("**New**")` gives `"<p><strong>New</strong></p>"` |
| `plain(html)` | The text of a web page | `plain("<p>Open <b>today</b></p>")` gives `"Open today"` |
| `select(html, selector, attribute)` | Everything a CSS selector finds on a web page | `select("<ul><li>Dome</li><li>Hall</li></ul>", "li")` gives `["Dome", "Hall"]` |
| `encode(text)` | For a part of an address | `encode("steam & power")` gives `"steam%20%26%20power"` |
| `decode(text)` | The way back | `decode("steam%20power")` gives `"steam power"` |
| `base64(text)` | As Base64 | `base64("dome")` gives `"ZG9tZQ=="` |
| `read_base64(text)` | The way back | `read_base64("ZG9tZQ==")` gives `"dome"` |
| `hash(text, "sha256")` | A fingerprint: sha256, sha512, sha1 or md5 |  |
| `sign(text, key, "sha256", "hex")` | The signature (HMAC) that some services ask for |  |
