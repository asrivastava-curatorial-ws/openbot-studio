# Automations

An automation is a flow or an agent that works without a visitor. Each run is kept with what every step was
given and what came of it.

Make the work as a flow of its own (the list at the top left of the canvas), then open **Automate**, **New
automation**, and choose what starts it. **Run it now** tries it with the draft; it starts by itself as soon as
it is switched on and the bot is published.

| Starts | `event` holds |
| --- | --- |
| At a time of day, on chosen weekdays | `date`, `time` |
| Every so many minutes, or by a cron rule | `date`, `time` |
| When someone fills in a web form | `lang`, and `by` for colleagues. The questions are what the flow needs to know. |
| When another program calls (webhook) | `body`, `query`, `headers`, `method` |
| When an email arrives | `from`, `name`, `subject`, `text`, `files` |
| When a row of a table is added, changed or removed | `row`, `change` |
| When an RSS or Atom feed has something new | `items`, `item` |
| When a file appears in a folder | `file.path`, `file.name`, `file.size` |
| When a conversation is over | `text`, `messages`, `vars`, `lang`, `channel`, `started`, `seconds` |
| When another run has failed | `name`, `error`, `run` |

An agent or an AI step works on the event, unless you write something else into what it is told, and answers
once. Questions to visitors have nobody to answer them; use **Ask for approval** to ask a colleague.

A conversation is over when its flow comes to the end, a caller hangs up, someone walks away from a kiosk, or
nobody has written for some time, which you choose. If they come back later, the automation starts again with
what is new.

What is there already when an automation is switched on, such as old emails or the entries of a feed, is left
alone. Times follow the bot's own time zone, set under *About this bot*.

![A run with its result and every step](run.png)

## Steps for data

| Step | |
| --- | --- |
| Call an API, Use a tool | Asks or tells other systems. See [Agents and tools](agents.md). |
| Work on a list | Filters, sorts, groups, joins, reshapes, and removes doubles |
| Several at once | Runs a flow for every entry of a list, or several flows, at the same time |
| For each | Goes through a list one by one |
| Table, Ask a database | The bot's own tables, or PostgreSQL, MySQL, MariaDB and SQLite |
| File | Reads PDF, Word, Excel, CSV, JSON and text files, and makes CSV, Excel, JSON, web pages and text |
| Ask for approval | Waits until a colleague has decided, in the inbox or with the link in an email |
| Wait | Some minutes or days, until a time, or until another program calls |
| Run code | JavaScript in a sandbox |
| Answer the caller | What a calling program gets, and with which status |

What a step finds is stored in a variable, and the next ones use it in a [formula](functions.md). The flow's
result is the variable named under its *Name and details*.

The database connection decides whether flows may only read. In a query, write `:name` where a value goes:
values travel separately, so nothing that someone writes can change the query.

## While you build

Press **Run** beside **Test** to run the flow on the canvas. Every step then shows what went in, what came out and
how long it took. Choose a step and press **Use it as the example answer**, and it gives that answer from then on
while you try things out, without asking the service again. Published runs never use examples.

**Run over a list** runs a flow once for each row of a CSV file or a table, and gives the rows back with the
results beside them: for sorting a hundred letters, or for checking a flow against many examples.

## When something fails

- Under *Settings of this step* a step can try again, some seconds apart.
- The exit **Failed** leads on when all tries were in vain. When it leads nowhere, the run fails.
- An automation that starts **When another run has failed** can tell you, by email or in a chat.
- Whoever gets the result by email also hears of a failure.
- On the page of a run, **Run again** repeats it with the same event.

OpenBot may be stopped at any time. Runs that were waiting go on afterwards. One that was in the middle of a
step is marked as failed, because nobody can know how far the step had come.

## Limits

A run has 500 steps at most, and one run may start others up to five deep. More than one at a time of the same
automation has to be allowed on its page; others wait for their turn. Folders and web addresses have to be
allowed by an owner in Settings, Safety. Runs are kept as long as conversations, and those of drafts for a week.

## Examples

**New bot** shows them under *Automations*. Each has sample data, tests, and a note on the canvas that says how to
try it.

| | |
| --- | --- |
| Visit requests | A web form in four languages, checked against the bookings, decided by a colleague, answered by email |
| Daily feedback report | Groups yesterday's feedback, lets the model sum it up, and sends it every evening |
| Message sorter | Other programs send a message and get back its topic, urgency and a summary |
| Invoice reader | Reads PDF invoices into a table; large ones wait for approval |
| List cleaner | Tidies names, phone numbers and dates, removes doubles, and makes an Excel file |
| Announcements in many languages | Translates one text into six languages side by side, and makes a page of it |
| Space news | Follows a news feed and rewrites what is new in plain words |
| Website monitor | Looks at your websites every ten minutes and writes only when something changes |
| Weather notice | Asks for the forecast each morning and decides whether the garden is open. The bot tells visitors who ask. |

## From n8n and Dify

**Import** on the first page opens workflows from n8n (.json) and apps from Dify (.yml). Steps keep their names
and places, and formulas are translated where they have a counterpart. What is left to do is listed, and stays
as a note on the canvas: keys, nodes for services that need a tool, and code in Python.

Two things work differently here. n8n runs a step once for every item it is given; here a list stays together,
and "For each", "Several at once" or "Work on a list" go through it. And branches that ran side by side run one
after the other, unless you put them into "Several at once".
