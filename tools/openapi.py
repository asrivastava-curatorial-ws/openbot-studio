#!/usr/bin/env python3
"""Writes crates/server/openapi.json, the description of the API that /api/openapi.json serves.

Usage: python3 tools/openapi.py
A server test fails when an address is missing here, or described but gone.
"""
import json
import pathlib

S = {"type": "string"}
N = {"type": "number"}
I = {"type": "integer"}
B = {"type": "boolean"}
ANY = {}


def obj(required=(), **fields):
    out = {"type": "object", "properties": fields}
    return out | ({"required": list(required)} if required else {})


def arr(of):
    return {"type": "array", "items": of}


def says(schema, text):
    return ({"allOf": [schema]} if "$ref" in schema else dict(schema)) | {"description": text}


def ref(name):
    return {"$ref": f"#/components/schemas/{name}"}


def one_of(*values):
    return {"type": "string", "enum": list(values)}


ROLES = {"visitor": None, "operator": "an operator", "editor": "an editor", "owner": "the owner"}
paths = {}


def op(method, path, tag, summary, *, who="editor", query=None, body=None, sample=None, ok=None, about="", kind="application/json", gives="application/json", needs=True):
    """One call. `body` and `ok` are schemas; `kind` and `gives` are the types of files."""
    d = {"tags": [tag], "summary": summary, "operationId": f"{method} {path}".replace("/api/", "").replace("/", "-").replace("{", "").replace("}", "").replace(" ", "-")}
    if ROLES[who]:
        about = f"{about} Needs {ROLES[who]}.".strip()
    if about:
        d["description"] = about
    places = [p.split("}")[0] for p in path.split("{")[1:]]
    names = {"bot": "The bot's id, as in its address.", "flow": "The flow's id, which the studio shows in its details.", "agent": "The agent's id, as in the studio's address.", "id": "", "n": "The version's number in the history.", "code": "A language code, such as `kn`.", "name": "The backup's file name."}
    params = [{"name": p, "in": "path", "required": True, "schema": S} | ({"description": names[p]} if names.get(p) else {}) for p in places]
    for name, (schema, text) in (query or {}).items():
        params.append({"name": name, "in": "query", "schema": schema, "description": text})
    if params:
        d["parameters"] = params
    if body is not None:
        content = {"schema": body if kind == "application/json" else {"type": "string", "format": "binary"}}
        if sample is not None:
            content["example"] = sample
        d["requestBody"] = {"required": needs, "content": {kind: content}}
    good = {"description": "Done."}
    if ok is not None:
        good = {"description": "OK", "content": {gives: {"schema": ok if gives == "application/json" else {"type": "string", "format": "binary"}}}}
    d["responses"] = {"200": good, "4XX": {"$ref": "#/components/responses/Problem"}}
    if who == "visitor":
        d["security"] = []
    paths.setdefault(path, {})[method] = d


DONE = obj(ok=B)
REPLY = ref("Reply")
TALK = "Conversations"

# ---- Talking to bots -----------------------------------------------------------------------------

op("get", "/api/v1/bots", TALK, "Bots that are published", who="visitor", ok=arr(obj(id=S, name=S, description=S, languages=arr(S))))
op("get", "/api/v1/bots/{bot}", TALK, "What a client needs to show a bot", who="visitor", query={"draft": (B, "The draft instead of the published version. Needs an editor.")},
   ok=obj(id=S, name=S, languages=arr(obj(code=S, name=S, native=S, listen=B, speak=B)), look={"type": "object"}, kiosk={"type": "object"}, strings={"type": "object"}))
op("get", "/api/v1/bots/{bot}/button", TALK, "How the button on websites looks", who="visitor", ok={"type": "object"})
op("get", "/api/v1/bots/{bot}/media/{id}", TALK, "A picture, sound or video of the bot", who="visitor", ok={}, gives="application/octet-stream")
op("post", "/api/v1/bots/{bot}/sessions", TALK, "Start a conversation", who="visitor", needs=False,
   body=obj(lang=says(S, "The language to begin in. Otherwise the bot's first one."), vars=says({"type": "object"}, "Starting values, such as `{\"hall\": \"B\"}`."),
            channel=says(S, "`page`, `widget` or `kiosk`. Anything else is counted as `api`."), quiet=says(B, "The bot waits for the first message instead of greeting."),
            visitor=says(S, "Who this is: the `visitor` that an earlier conversation returned, or, with an API key, an id of your own. The bot then remembers them."), name=S,
            draft=says(B, "Talk to the draft. Needs an editor.")),
   sample={"lang": "kn", "vars": {"hall": "B"}}, ok=REPLY)
op("get", "/api/v1/sessions/{id}", TALK, "The conversation so far", who="visitor", ok=obj(session=S, messages=arr(ref("Message"))))
op("post", "/api/v1/sessions/{id}/messages", TALK, "Say something", who="visitor",
   about="Send one of `text`, `choice` (the id of a button; several with commas), `lang`, or `lat` and `lon`. With `Accept: text/event-stream` the events arrive one by one, as the reply is written.",
   body=obj(text=S, choice=S, lang=S, lat=N, lon=N), sample={"text": "When are you open?"}, ok=REPLY)
op("post", "/api/v1/sessions/{id}/audio", TALK, "Say something aloud", who="visitor", about="The body is a WAV file. The answer also has `heard`: what was understood.", body=ANY, kind="audio/wav", ok=REPLY)
op("post", "/api/v1/sessions/{id}/files", TALK, "Send a picture or document", who="visitor", about="The body is the file, up to 20 MB.", query={"name": (S, "The file's name.")}, body=ANY, kind="application/octet-stream", ok=REPLY)
op("post", "/api/v1/sessions/{id}/rating", TALK, "Say whether an answer helped", who="visitor", body=obj(["id", "up"], id=says(S, "The message's id."), up=B), sample={"id": "m4", "up": True}, ok=DONE)
op("post", "/api/v1/sessions/{id}/events", TALK, "Tell the conversation that something happened", who="operator", about="Starts the bot's flow for this event, for example once a payment has gone through.",
   body=obj(["event"], event=S, data=says(ANY, "Becomes the variable `event`.")), sample={"event": "paid", "data": {"amount": 100}}, ok=REPLY)
op("post", "/api/v1/sessions/{id}/speech", TALK, "Read a sentence aloud", who="visitor", body=obj(["text"], text=S, lang=S), sample={"text": "ನಮಸ್ಕಾರ", "lang": "kn"}, ok={}, gives="audio/wav")
op("get", "/api/v1/sessions/{id}/ws", TALK, "The same as a WebSocket", who="visitor",
   about="Send `{\"t\": \"start\"}`, `{\"t\": \"text\", \"text\": …}`, `{\"t\": \"choice\", \"id\": …}`, `{\"t\": \"lang\", \"lang\": …}`, `{\"t\": \"place\", \"lat\": …, \"lon\": …}`, `{\"t\": \"rate\", \"id\": …, \"up\": …}`, `{\"t\": \"stop\"}` to interrupt, or a WAV file as a binary message. The first message received is `hello`, with the history; then come events.")
op("get", "/api/v1/files/{id}", TALK, "A file from a conversation", who="visitor", ok={}, gives="application/octet-stream")

# ---- Flows and agents by themselves ----------------------------------------------------------------

AUTO = "Automations and agents"
RUN = ref("Run")
TOLD = dict(event=says(ANY, "What happened, for the variable `event`."), wait=says(B, "`false` answers at once with the run's id. Otherwise the answer comes when it is finished, or after five minutes."), draft=says(B, "The draft instead of the published version. Needs an editor."))
op("post", "/api/v1/bots/{bot}/flows/{flow}/run", AUTO, "Run a flow", who="operator", needs=False, body=obj(inputs=says({"type": "object"}, "What the flow needs to know, by name."), **TOLD), sample={"inputs": {"city": "Mysuru"}}, ok=RUN)
op("post", "/api/v1/bots/{bot}/agents/{agent}/run", AUTO, "Give an agent a task", who="operator", body=obj(["task"], task=says(S, "What it has to do, with everything it needs to know."), **TOLD), sample={"task": "Sum up what visitors complained about this week."}, ok=RUN)
op("post", "/api/v1/bots/{bot}/flows/{flow}/many", AUTO, "Run a flow for every row of a list", who="operator", about="Give `rows`, `csv` or the id of a `table`, up to 10,000 rows. They aren't kept as runs.",
   body=obj(rows=arr({"type": "object"}), csv=S, table=S, names=says({"type": "object"}, "Which column goes to which input, where the names differ."), atOnce=says(I, "How many at the same time, up to 32."), draft=B), sample={"rows": [{"text": "Hello"}, {"text": "ನಮಸ್ಕಾರ"}]},
   ok=obj(rows=says(arr({"type": "object"}), "Each row, with what the flow gave added to it."), csv=S, failed=I, tokens=arr(I)))
op("get", "/api/v1/bots/{bot}/runs/{id}", AUTO, "What came of a run", who="operator", ok=RUN)
op("get", "/api/bots/{bot}/runs", AUTO, "Runs, the latest first", who="operator", query={"state": (one_of("waiting", "running", "deciding", "done", "failed", "stopped"), ""), "routine": (S, "Only those that this automation started."), "flow": (S, ""), "agent": (S, ""), "draft": (B, ""), "before": (I, "Started before this moment, for reading on."), "count": (I, "How many at most: 100 if you don't say, up to 1,000.")}, ok=arr(RUN))
op("get", "/api/bots/{bot}/runs/{id}", AUTO, "A run with every step", who="operator", ok=RUN)
op("post", "/api/bots/{bot}/runs/{id}/stop", AUTO, "Stop a run", who="operator", ok=DONE)
op("post", "/api/bots/{bot}/run", AUTO, "Try an automation, a flow or an agent now", about="Uses the draft, unless `live` is set. Without an `event`, an automation gets an example of what would start it.", body=obj(routine=S, flow=S, agent=S, task=S, event=ANY, values={"type": "object"}, again=says(S, "A run's id, to run the same once more."), live=B), sample={"routine": "daily"}, ok=obj(run=S))
op("get", "/api/bots/{bot}/routines", AUTO, "When automations start next, and how they went last", who="operator", ok={"type": "object"})
op("post", "/api/bots/{bot}/agents/draft", AUTO, "Write an agent from a description", about="Needs a language model.", body=obj(["wish"], wish=S), sample={"wish": "Take bookings for guided tours."}, ok=obj(agent=says({"type": "object"}, "Not saved yet."), offers=says(arr({"type": "object"}), "Ready-made tools it could use.")))
op("get", "/api/bots/{bot}/agents/{agent}/tools", AUTO, "What an agent may use, by the names its model knows", ok=arr(obj(name=S, label=S, about=S, schema={"type": "object"})))
op("post", "/api/bots/{bot}/prompt", AUTO, "Improve instructions", about="Needs a language model.", body=obj(["text"], text=S, wish=says(S, "What should be different."), about=S), sample={"text": "Help people.", "wish": "Mention the opening hours."}, ok=obj(text=S))
op("get", "/api/bots/{bot}/offers", AUTO, "What a bot offers to other programs through MCP", ok=obj(names=says({"type": "object"}, "The name of each tool, by `flow:…`, `agent:…` or `documents`."), token=says(S, "The secret part of the address `/mcp/{bot}/{token}`.")))
op("post", "/api/bots/{bot}/address", AUTO, "Make a new secret address", about="The old one stops working at once.", body=obj(["what"], what=says(S, "`mcp`, or the id of an automation that others call.")), sample={"what": "mcp"}, ok=obj(token=S))
op("get", "/api/tools/services", AUTO, "Ready-made tools for common services", ok=arr({"type": "object"}))
op("post", "/api/tools/read", AUTO, "Make tools from a description", about="Give `url` or `text` for OpenAPI, `curl` for a command, or `server` for the id of a connected MCP server. Nothing is saved.", body=obj(url=S, text=S, curl=S, server=S), sample={"curl": "curl https://api.example.org/v1/shows?day=2027-01-26"}, ok=obj(title=S, tools=arr({"type": "object"}), secrets=arr({"type": "object"}), shut=says(arr(S), "Hosts that Settings doesn't allow yet.")))
op("post", "/api/bots/{bot}/tools/check", AUTO, "Compare tools with what their services describe today", needs=False, body=obj(tool=says(S, "Only this one.")), ok={"type": "object"})
op("post", "/api/bots/{bot}/tools/try", AUTO, "Use a tool once", about="This really calls the service.", body=obj(["tool"], tool=says({"type": "object"}, "As in the bot."), input={"type": "object"}, vars={"type": "object"}), ok=obj(asked=S, status=I, got=ANY, seen=says(S, "What an agent gets to read."), ok=B, ms=I))

# ---- Bots ----------------------------------------------------------------------------------------

BOTS = "Bots"
FILE = "The file as the body."
op("get", "/api/bots", BOTS, "Every bot", ok=arr(obj(id=S, name=S, description=S, languages=arr(S), live=says(I, "The published version, or 0."), changed=B, updated=I)))
op("post", "/api/bots", BOTS, "Make a bot", body=obj(name=S, template=says(S, "What to begin with: the id of an example. Empty is a blank bot."), language=S, copy=says(S, "The id of a bot to copy instead.")), sample={"name": "Gallery guide", "template": "guide"}, ok=obj(id=S, open=says(S, "The page of the studio that shows the example best.")))
op("get", "/api/templates", BOTS, "Examples to begin with", ok=arr(obj(id=S, name=S, about=S, kind=one_of("chat", "agent", "automation"), needs=says(arr(S), "`model`, `mail` or `internet`; with a `?` when it also works without."), languages=arr(S), open=says(S, "The page of the studio that shows it best."))))
op("post", "/api/bots/import", BOTS, "Make a bot from a file", about="Reads OpenBot files, workflows from n8n and Dify, exports of Dialogflow ES, Botpress 12, Rasa and Typebot, and tables of questions and answers. " + FILE, query={"name": (S, "The file's name, by which its kind is recognised.")}, body=ANY, kind="application/octet-stream", ok=obj(id=S, open=says(S, "The page of the studio that shows it, after `#/bot/{id}/`."), notes=says(arr(S), "What couldn't be carried over.")))
op("get", "/api/bots/{bot}", BOTS, "A bot's draft", ok=obj(rev=I, doc=ref("Bot")))
op("delete", "/api/bots/{bot}", BOTS, "Delete a bot", ok=DONE)
op("get", "/api/bots/{bot}/export", BOTS, "Save a bot as a file", about="With its documents, tables and pictures.", ok={"type": "object"})
op("get", "/api/bots/{bot}/problems", BOTS, "What needs fixing before publishing", ok=arr(obj(node=S, error=B, text=S)))
op("post", "/api/bots/{bot}/media", BOTS, "Add a picture, sound or video", about=FILE, query={"name": (S, "The file's name.")}, body=ANY, kind="application/octet-stream", ok=obj(id=S, mime=S))
op("post", "/api/bots/{bot}/translate", BOTS, "Translate the missing texts", body=obj(["lang"], lang=says(S, "One of the bot's languages.")), sample={"lang": "hi"}, ok={"type": "object"})
op("get", "/api/bots/{bot}/history", BOTS, "Earlier states of the draft", ok=arr(obj(n=I, at=I, who=S, note=S)))
op("get", "/api/bots/{bot}/history/{n}", BOTS, "An earlier state, and what has changed since", ok={"type": "object"})
op("post", "/api/bots/{bot}/history/{n}", BOTS, "Name an earlier state, or bring it back", body=obj(note=S, restore=B), sample={"restore": True}, ok=DONE)
op("get", "/api/bots/{bot}/comments", BOTS, "Comments of colleagues", ok=arr({"type": "object"}))
op("post", "/api/bots/{bot}/comments", BOTS, "Write a comment", body=obj(["text"], node=says(S, "The step it is about."), parent=says(S, "The comment it answers."), text=S), ok={"type": "object"})
op("put", "/api/bots/{bot}/comments/{id}", BOTS, "Finish or delete a comment", body=obj(done=B, delete=B), ok=DONE)
op("post", "/api/expression", BOTS, "Check an expression or a piece of code", about="With `values`, an expression is worked out as well.", body=obj(expr=S, code=S, values={"type": "object"}), sample={"expr": "len(name) > 2", "values": {"name": "Asha"}}, ok=obj(error=says(S, "What is wrong with it, or null."), value=says(ANY, "What comes out."), problem=says(S, "Why nothing comes out."), unknown=says(S, "A name that isn't among the values.")))
op("get", "/api/functions", BOTS, "Every function for expressions", ok=arr(obj(group=S, list=arr({"type": "object"}))))

LIVE = "Publishing"
op("get", "/api/bots/{bot}/versions", LIVE, "Published versions", ok=obj(live=I, changed=B, versions=arr(obj(version=I, at=I, who=S, note=S))))
op("post", "/api/bots/{bot}/publish", LIVE, "Publish the draft", body=obj(note=S), needs=False, sample={"note": "New opening hours"}, ok=obj(version=I))
op("delete", "/api/bots/{bot}/publish", LIVE, "Take a bot offline", ok=DONE)
op("post", "/api/bots/{bot}/revert", LIVE, "Go back to an earlier version", body=obj(["version"], version=I, draft=says(B, "Bring it back into the editor instead of making it live.")), sample={"version": 3}, ok=DONE)
op("get", "/api/bots/{bot}/site", LIVE, "A website that runs the bot without a server", ok={}, gives="application/zip")
op("get", "/api/bots/{bot}/site/limits", LIVE, "What such a website can't do", ok=arr(S))
op("get", "/api/bots/{bot}/kit", LIVE, "Everything to run the bot on a server of your own", who="owner", ok={}, gives="application/zip")
op("post", "/api/bots/{bot}/deploy", LIVE, "Publish to another OpenBot server", body=obj(["target"], target=says(S, "The server's id.")), ok=obj(url=S))
op("get", "/api/targets", LIVE, "Servers that bots can be published to", ok=arr(obj(id=S, name=S, url=S)))
op("post", "/api/targets", LIVE, "Add such a server", who="owner", body=obj(["name", "url", "token"], name=S, url=S, token=S), ok=obj(id=S))
op("delete", "/api/targets/{id}", LIVE, "Forget such a server", who="owner", ok=DONE)
op("get", "/api/deploy", LIVE, "Whether a deploy token is right", who="visitor", about="Send the server's deploy token as `Authorization: Bearer`.", ok={"type": "object"})
op("put", "/api/deploy", LIVE, "Receive a bot and publish it", who="visitor", about="Send the server's deploy token as `Authorization: Bearer`, and an OpenBot file as the body.", body={"type": "object"}, ok=obj(version=I))

KEEP = "Tables and documents"
KINDS = ("text", "number", "date", "time", "yesno", "image", "link")
COLUMN = obj(["name"], name=S, kind=one_of(*KINDS))
op("get", "/api/bots/{bot}/tables", KEEP, "A bot's tables", who="operator", ok=arr(obj(id=S, name=S, columns=arr(COLUMN), rows=I)))
op("post", "/api/bots/{bot}/tables", KEEP, "Make a table", body=obj(["name"], name=S, columns=arr(COLUMN)), sample={"name": "Shows", "columns": [{"name": "title", "kind": "text"}, {"name": "at", "kind": "time"}]}, ok=obj(id=S))
op("put", "/api/bots/{bot}/tables/{id}", KEEP, "Rename a table or change its columns", body=obj(name=S, columns=arr(obj(["name"], name=S, kind=S, was=says(S, "What it was called before, so its values move along.")))), ok=DONE)
op("delete", "/api/bots/{bot}/tables/{id}", KEEP, "Delete a table", ok=DONE)
op("get", "/api/bots/{bot}/tables/{id}/rows", KEEP, "Rows of a table", who="operator", query={"q": (S, "Only rows with this text."), "sort": (S, "A column."), "descending": (B, ""), "from": (I, "Skip this many."), "count": (I, "Return this many, 100 unless said otherwise.")}, ok=obj(total=I, rows=arr({"type": "object"})))
op("post", "/api/bots/{bot}/tables/{id}/rows", KEEP, "Add rows, or change those that have an `id`", who="operator", body={"oneOf": [{"type": "object"}, arr({"type": "object"})]}, sample=[{"title": "Night sky", "at": "11:00"}], ok={"type": "object"})
op("delete", "/api/bots/{bot}/tables/{id}/rows", KEEP, "Delete rows", who="operator", body=obj(["ids"], ids=arr(I)), sample={"ids": [4, 7]}, ok=obj(removed=I))
op("get", "/api/bots/{bot}/tables/{id}/csv", KEEP, "A table as a CSV file", who="operator", ok={}, gives="text/csv")
op("post", "/api/bots/{bot}/tables/{id}/csv", KEEP, "Add rows from a CSV file", about="The first line names the columns; new ones are added.", query={"replace": (B, "Remove the rows that are there first.")}, body=ANY, kind="text/csv", ok={"type": "object"})
op("get", "/api/bots/{bot}/docs", KEEP, "Documents the bot answers from", ok=arr(obj(id=S, name=S, size=I, pages=I, labels=S, source=S)))
op("post", "/api/bots/{bot}/docs", KEEP, "Add a document", about="PDF, Word, LibreOffice, slides, tables, web pages and plain text. " + FILE, query={"name": (S, "The file's name."), "labels": (S, "Labels, with commas between them.")}, body=ANY, kind="application/octet-stream", ok={"type": "object"})
op("post", "/api/bots/{bot}/pages", KEEP, "Add pages of a website", body=obj(["url"], url=S, pages=says(I, "Also read pages it links to, up to this many in all."), labels=S), sample={"url": "https://example.org/visit", "pages": 20}, ok={"type": "object"})
op("get", "/api/bots/{bot}/docs/{id}", KEEP, "The passages of a document", ok={"type": "object"})
op("put", "/api/bots/{bot}/docs/{id}", KEEP, "Label a document", body=obj(["labels"], labels=arr(S)), ok=DONE)
op("post", "/api/bots/{bot}/docs/{id}", KEEP, "Read a web page again", ok={"type": "object"})
op("delete", "/api/bots/{bot}/docs/{id}", KEEP, "Remove a document", ok=DONE)
op("get", "/api/bots/{bot}/search", KEEP, "Search the documents the way the bot does", query={"q": (S, "The question."), "lang": (S, ""), "labels": (S, "")}, ok=arr({"type": "object"}))

LEARN = "Testing and improving"
op("post", "/api/bots/{bot}/tests/run", LEARN, "Run all saved tests on the draft", ok=obj(ok=B, tests=arr({"type": "object"}), steps=I, missed=says(arr(S), "Steps that no test comes by.")), about="`openbot-server test BOT` does the same in scripts, and fails when a test does.")
op("post", "/api/bots/{bot}/tests/{id}/run", LEARN, "Run one test", ok={"type": "object"})
op("get", "/api/bots/{bot}/misses", LEARN, "Questions the bot didn't understand or answer well", ok=arr(obj(n=I, kind=S, node=S, text=S, lang=S, best=says(S, "The closest topic."), score=N, answer=S, count=I, at=I, state=S, session=S)))
op("post", "/api/bots/{bot}/misses", LEARN, "Teach the bot, or put a question aside", body=obj(["ids", "action"], ids=arr(I), action=one_of("teach", "ignore", "done", "open"), node=S, topic=S, label=S), sample={"ids": [12], "action": "teach", "node": "listen", "topic": "hours"}, ok={"type": "object"})
op("get", "/api/bots/{bot}/understanding", LEARN, "How well its topics are told apart", ok={"type": "object"})
op("post", "/api/bots/{bot}/understanding", LEARN, "Which topic a sentence belongs to", body=obj(["text", "node"], text=S, node=says(S, "The step with the topics.")), sample={"node": "listen", "text": "when do you close"}, ok={"type": "object"})
op("get", "/api/bots/{bot}/stats", LEARN, "Results of the last days", who="operator", query={"days": (I, "How many, up to 366.")}, ok={"type": "object"})
op("get", "/metrics", LEARN, "Numbers for Prometheus and Grafana", who="operator", about="In the usual text format.", ok={}, gives="text/plain")

PEOPLE = "Inbox and people"
op("get", "/api/conversations", PEOPLE, "Conversations, the latest first", who="operator", about="Those who wait for a person come before the others, except when reading on with `before`.", query={"bot": (S, ""), "mode": (one_of("bot", "human", "ended", "waiting"), "`waiting`: for a person, and nobody has answered yet."), "q": (S, "Words in the name or a message."), "tag": (S, ""), "staff": (S, ""), "team": (S, ""), "contact": (S, "One person's."), "before": (I, "Last active before this moment, for reading on."), "count": (I, "How many at most: 200 if you don't say, up to 5,000.")}, ok=arr({"type": "object"}))
op("get", "/api/conversations/{id}", PEOPLE, "One conversation", who="operator", ok={"type": "object"})
op("post", "/api/conversations/{id}", PEOPLE, "Answer or hand over a conversation", who="operator", about="`do` is `take`, `reply` (with `text`), `note` (with `text`, for colleagues only), `give` (with `staff` or `team`), `tag` (with `tags`), `return`, which hands it back to the bot, or `decide` (with `way`, and `note` and `values` if you like) where something waits for a decision. Runs of automations that wait for one are conversations here as well.",
   body=obj(["do"], do=one_of("take", "reply", "note", "give", "tag", "return", "decide"), text=S, staff=S, team=S, tags=arr(S), way=says(S, "`yes` or `no` for an agent's tool; otherwise the id of one of the buttons."), note=S, values={"type": "object"}), sample={"do": "reply", "text": "I'm on my way."}, ok=DONE)
op("delete", "/api/conversations/{id}", PEOPLE, "Delete a conversation", ok=DONE)
op("get", "/api/bots/{bot}/conversations/csv", PEOPLE, "All messages as a CSV file", who="operator", ok={}, gives="text/csv")
op("get", "/api/bots/{bot}/people", PEOPLE, "People the bot remembers", who="operator", query={"q": (S, ""), "tag": (S, ""), "channel": (S, ""), "from": (I, "Skip this many.")}, ok={"type": "object"})
op("get", "/api/bots/{bot}/people/csv", PEOPLE, "The same as a CSV file", who="operator", ok={}, gives="text/csv")
op("put", "/api/bots/{bot}/people/{id}", PEOPLE, "Change what is remembered", who="operator", body=obj(name=S, tags=arr(S), muted=says(B, "Leave them out when writing to many."), data={"type": "object"}), ok=DONE)
op("delete", "/api/bots/{bot}/people/{id}", PEOPLE, "Forget a person and their conversations", who="operator", ok=DONE)
op("get", "/api/bots/{bot}/people/{id}/data", PEOPLE, "Everything kept about a person", who="operator", ok={"type": "object"})
op("post", "/api/bots/{bot}/broadcast", PEOPLE, "Send a flow to many people", body=obj(["flow", "channel"], flow=S, channel=says(S, "The connection to send through."), tag=S, pace=says(I, "Messages a minute."), count=says(B, "Only say how many it would reach.")), ok={"type": "object"})

# ---- The app itself ------------------------------------------------------------------------------

APP = "Settings"
OWN = {"who": "owner"}
op("get", "/api/health", APP, "Whether the server is well", who="visitor", ok=obj(ok=B, version=S))
op("get", "/api/openapi.json", APP, "This description", who="visitor", ok={"type": "object"})
op("get", "/api/settings", APP, "All settings, connections, API definitions and models", **OWN, ok={"type": "object"}, about="Passwords and keys come out hidden.")
op("put", "/api/settings", APP, "Change settings", **OWN, body={"type": "object"}, ok={"type": "object"}, about="Send only what changes, in the shape of the answer to GET.")
op("post", "/api/connections", APP, "Add or change a connection", **OWN, body=obj(["api", "name"], id=S, api=says(S, "The API definition it uses."), name=S, bot=S, enabled=B, values={"type": "object"}), sample={"api": "telegram", "name": "Telegram", "bot": "museum-guide", "enabled": True, "values": {"token": "…"}}, ok=obj(id=S))
op("delete", "/api/connections/{id}", APP, "Remove a connection", **OWN, ok=DONE)
op("post", "/api/connections/test", APP, "Try a connection without saving it", **OWN, about="A model server is asked a question that needs a tool, so the answer says how soon it came and whether the model uses tools.", body=obj(["connection"], connection={"type": "object"}, **{"def": {"type": "object"}}), ok=obj(text=says(S, "What came of it, in a sentence."), models=arr(S), failed=says(B, "The server is there, but its model doesn't answer."), values=says({"type": "object"}, "What had to be set to make it work.")))
op("get", "/api/signins", APP, "How the sign-ins to other services are doing", **OWN, about="A sign-in is a connection of an API of the kind `signin`.", ok=obj(back=says(S, "The redirect address to register at the service."), list={"type": "object"}))
op("post", "/api/signins/find", APP, "Find out where people sign in to a server", **OWN, about="Reads what an MCP server says about itself, and registers OpenBot there where that is possible. Nothing is saved.", body=obj(["url"], url=S), sample={"url": "https://mcp.example.org/mcp"}, ok=obj(api=S, name=S, values={"type": "object"}, note=S))
op("post", "/api/signins/{id}", APP, "Begin to sign in", **OWN, about="Answers with the `url` where a person agrees, or with `done` where none is needed.", needs=False, body={"type": "object"}, ok=obj(url=S, done=B))
op("put", "/api/signins/{id}", APP, "Finish signing in with the address the person was sent to", **OWN, about="Only needed when their browser can't reach this server.", body=obj(["address"], address=S), ok=DONE)
op("delete", "/api/signins/{id}", APP, "Sign out", **OWN, ok=DONE)
op("post", "/api/apis", APP, "Add or change an API definition", **OWN, body={"type": "object"}, ok=DONE, about="docs/channels.md describes the format.")
op("delete", "/api/apis/{id}", APP, "Go back to the definition the app came with", **OWN, ok=DONE)
op("post", "/api/apis/preview", APP, "What a definition would send, or make of a message", **OWN, body={"type": "object"}, ok={"type": "object"})
op("post", "/api/mail/test", APP, "Send a test email", **OWN, body={"type": "object"}, ok=DONE)
op("get", "/api/languages", APP, "Languages and what each can do", who="operator", ok=arr({"type": "object"}))
op("post", "/api/languages", APP, "Add or change a language", **OWN, body={"type": "object"}, ok=DONE)
op("get", "/api/languages/known", APP, "Every language the speech recogniser knows", ok=arr({"type": "object"}))
op("get", "/api/languages/{code}", APP, "One language with its phrases", ok={"type": "object"})
op("delete", "/api/languages/{code}", APP, "Remove a language, or undo changes to it", **OWN, ok=DONE)
op("post", "/api/languages/{code}/fill", APP, "Translate its missing phrases", **OWN, body={"type": "object"}, needs=False, ok={"type": "object"})
op("get", "/api/memory", APP, "Translations made so far", query={"q": (S, "")}, ok=arr({"type": "object"}))
op("put", "/api/memory", APP, "Correct a translation", body=obj(["from", "to", "id", "result"], **{"from": S}, to=S, id=S, result=says(S, "Empty forgets it.")), ok=DONE)
op("get", "/api/models/of", APP, "The language models a server offers", query={"server": (S, "The connection's id. Empty is the one chosen in Settings.")}, ok=arr(S))
op("post", "/api/models/{id}", APP, "Download a voice or speech model", **OWN, body=obj(url=says(S, "Another address for the same file.")), needs=False, ok=DONE)
op("delete", "/api/models/{id}", APP, "Remove a model", **OWN, ok=DONE)
op("post", "/api/models/import", APP, "Install a model from a file on the server", **OWN, body=obj(["path"], path=S, language=S), ok={"type": "object"})
op("post", "/api/models/upload", APP, "Install a model from an uploaded file", **OWN, about=FILE, query={"name": (S, "The file's name."), "language": (S, "What the voice speaks, when it doesn't say so.")}, body=ANY, kind="application/octet-stream", ok={"type": "object"})
op("delete", "/api/jobs/{id}", APP, "Stop a download or another long task", ok=DONE)
op("post", "/api/voice/speak", APP, "Try a voice", body=obj(["lang", "text"], lang=S, text=S), ok={}, gives="audio/wav")
op("post", "/api/voice/listen", APP, "Try speech recognition", query={"lang": (S, "")}, body=ANY, kind="audio/wav", ok=obj(text=S, ms=I))
op("get", "/api/activity", APP, "Who changed what", **OWN, ok=arr({"type": "object"}))
op("get", "/api/ws", APP, "Live changes for the studio", about="The WebSocket that keeps editors in step.")

WHO = "Accounts, keys and webhooks"
op("get", "/api/me", WHO, "Who is signed in, and what this server can do", who="visitor", ok={"type": "object"})
op("post", "/api/login", WHO, "Sign in", who="visitor", about="Sets a cookie. Programs use an API key instead.", body=obj(key=S, name=S, password=S, code=S), ok={"type": "object"})
op("post", "/api/logout", WHO, "Sign out", who="visitor", ok=DONE)
op("post", "/api/invite", WHO, "Use an invite link", who="visitor", body=obj(["invite", "password"], invite=S, password=S), ok={"type": "object"})
op("post", "/api/me/password", WHO, "Change one's password", who="operator", body=obj(["old", "new"], old=S, new=S), ok=DONE)
op("post", "/api/me/codes", WHO, "Switch on sign-in codes", who="operator", about="Without `code` it returns a new secret; with both it is switched on.", body=obj(secret=S, code=S), needs=False, ok={"type": "object"})
op("delete", "/api/me/codes", WHO, "Switch off sign-in codes", who="operator", body=obj(["password"], password=S), ok=DONE)
op("get", "/api/colleagues", WHO, "Names of people who answer visitors", who="operator", ok=arr(S))
op("get", "/api/users", WHO, "Accounts", **OWN, ok=arr({"type": "object"}))
op("post", "/api/users", WHO, "Add an account", **OWN, body=obj(["name", "role"], name=S, role=one_of("operator", "editor", "owner")), ok=obj(id=S, invite=S))
op("put", "/api/users/{id}", WHO, "Change an account", **OWN, body=obj(role=S, disabled=B, invite=B, codesOff=B), ok={"type": "object"})
op("delete", "/api/users/{id}", WHO, "Delete an account", **OWN, ok=DONE)
op("get", "/api/keys", WHO, "API keys", **OWN, ok=arr({"type": "object"}))
op("post", "/api/keys", WHO, "Make an API key", **OWN, about="The key is shown this once.", body=obj(["name", "role"], name=S, role=one_of("operator", "editor", "owner"), readonly=B, bots=says(arr(S), "Only these bots; empty means all."), days=says(I, "How long it works. 0 is until it is removed.")), sample={"name": "Avatar kiosk", "role": "operator", "bots": ["museum-guide"], "days": 365}, ok=obj(key=S))
op("delete", "/api/keys/{id}", WHO, "Remove an API key", **OWN, ok=DONE)
op("post", "/api/hooks", WHO, "Add or change a webhook", **OWN, about="Your address is called with JSON when something happens. `x-openbot-signature` is `sha256=` and the HMAC of `{x-openbot-timestamp}.{body}` with the webhook's secret.",
   body=obj(["url", "events"], id=S, name=S, url=S, events=arr(one_of("started", "message", "handoff", "ended", "goal", "miss", "rating")), bots=arr(S), enabled=B), ok={"type": "object"})
op("get", "/api/hooks/{id}", WHO, "The last deliveries of a webhook", **OWN, ok=arr({"type": "object"}))
op("post", "/api/hooks/{id}", WHO, "Send a test delivery", **OWN, ok={"type": "object"})
op("delete", "/api/hooks/{id}", WHO, "Remove a webhook", **OWN, ok=DONE)

SAFE = "Backups and storage"
op("get", "/api/backups", SAFE, "Backups on the server", **OWN, ok=arr(obj(name=S, size=I, at=I)))
op("post", "/api/backups", SAFE, "Make a backup now", **OWN, ok=obj(name=S))
op("put", "/api/backups", SAFE, "Upload a backup", **OWN, about=FILE, body=ANY, kind="application/octet-stream", ok=obj(name=S))
op("get", "/api/backups/{name}", SAFE, "Download a backup", **OWN, ok={}, gives="application/octet-stream")
op("post", "/api/backups/{name}", SAFE, "Restore a backup", **OWN, about="The state before is kept as another backup.", ok=DONE)
op("delete", "/api/backups/{name}", SAFE, "Delete a backup", **OWN, ok=DONE)
op("get", "/api/storage", SAFE, "Where models and projects are kept", **OWN, ok={"type": "object"})
op("get", "/api/storage/browse", SAFE, "Folders on the server", **OWN, query={"path": (S, "")}, ok={"type": "object"})
MOVE = obj(["kind", "to"], kind=one_of("models", "projects"), to=S, mode=says(one_of("move", "fresh"), "`fresh` leaves the old files where they are."))
op("post", "/api/storage/plan", SAFE, "What changing a folder would do", **OWN, body=MOVE, ok={"type": "object"})
op("post", "/api/storage/move", SAFE, "Change a folder", **OWN, body=MOVE, sample={"kind": "models", "to": "/data/models", "mode": "move"}, ok=DONE)
op("post", "/api/storage/keep", SAFE, "Go on with the folder used now", **OWN, ok=DONE)
op("get", "/api/places", SAFE, "Addresses under which others reach this server", ok={"type": "object"})

schemas = {
    "Reply": obj(["session", "reply", "events"], session=says(S, "The conversation's id. Whoever has it can go on with the conversation."), reply=says(S, "Everything the bot said, as plain text."),
                 events=arr(ref("Event")), heard=says(S, "After audio: what was understood."), visitor=says(S, "Send it along next time, and the bot knows this person again.")),
    "Event": {"description": "One of these, told apart by `t`.", "oneOf": [
        ref("Message"),
        obj(["t", "expect"], t={"const": "wait"}, expect=says(S, "`text`, `choice`, `choices` (several), `yesno`, `number`, `email`, `phone`, `url`, `date`, `time`, `rating`, `file` or `location`."),
            choices=arr(obj(["id", "label"], id=S, label=S, note=S, image=S)), suggest=says(arr(S), "Things the visitor might say."), show=S, min=S, max=S, accept=S, optional=B),
        obj(["t", "mode"], t={"const": "mode"}, mode=one_of("bot", "human", "ended")),
        obj(["t", "lang"], t={"const": "lang"}, lang=says(S, "The conversation switched to this language.")),
        obj(["t"], t={"const": "clear"}),
        obj(["t", "id", "text"], t={"const": "delta"}, id=S, text=says(S, "A further piece of a reply that is being written.")),
        obj(["t", "id", "text"], t={"const": "say"}, id=S, text=says(S, "A finished sentence, ready to be spoken.")),
        obj(["t", "text"], t={"const": "error"}, text=S),
        obj(["t"], t=says(one_of("idle", "typing"), "`idle`: it is the visitor's turn.")),
    ]},
    "Message": obj(["t", "id", "role", "text"], t={"const": "message"}, id=S, role=one_of("bot", "operator", "user"), text=says(S, "With light formatting: `**bold**`, `*italics*`, `[links](https://…)` and lists."),
                   lang=S, image=says(S, "`asset:` and an id for `/api/v1/bots/{bot}/media/{id}`, or an address. `audio:`, `video:` and `file:` in front say what it is."), alt=S,
                   links=arr(obj(label=S, url=S)), sources=arr(obj(doc=S, page=I, text=S))),
    "Bot": {"type": "object", "description": "A bot as the editor stores it. Save one from the bot list to see the format; docs/api.md describes it."},
    "Run": obj(["run", "state"], run=says(S, "Its id."), bot=S, state=says(one_of("waiting", "running", "deciding", "done", "failed", "stopped"), "`waiting`: for its turn, a time or another program. `deciding`: for a colleague."), output=says(ANY, "What came of it."), error=S,
               routine=S, flow=S, agent=S, by=says(S, "What started it: `time`, `call`, `form`, `mail`, `row`, `feed`, `folder`, `ended`, `failed`, `api`, `mcp` or `test`."), draft=B, started=I, ended=I, ms=says(I, "How long its steps took."), tokens=says(arr(I), "Read and written."),
               input=says(ANY, "What it was given."), outputSize=says(I, "Its size in bytes, when it was too much to keep."), inputSize=says(I, "The same for what it was given."), steps=says(arr({"type": "object"}), "What each step was sent, got back and stored.")),
    "Problem": obj(["error"], error=says(S, "What went wrong, in a sentence.")),
}

doc = {
    "openapi": "3.1.0",
    "info": {
        "title": "OpenBot Studio",
        "version": "{version}",
        "summary": "Talk to published bots, and manage everything the studio does.",
        "description": "Conversations need no key. Everything else needs `Authorization: Bearer KEY`, with a key from Settings, API keys. A key can be limited to some bots, to reading, and to a number of days.",
        "license": {"name": "GPL-3.0-or-later", "identifier": "GPL-3.0-or-later"},
    },
    "servers": [{"url": "/"}],
    "tags": [{"name": t} for t in (TALK, AUTO, BOTS, LIVE, KEEP, LEARN, PEOPLE, APP, WHO, SAFE)],
    "security": [{"key": []}],
    "paths": paths,
    "components": {
        "securitySchemes": {"key": {"type": "http", "scheme": "bearer"}},
        "responses": {"Problem": {"description": "It didn't work.", "content": {"application/json": {"schema": ref("Problem")}}}},
        "schemas": schemas,
    },
}
out = pathlib.Path(__file__).parent.parent / "crates/server/openapi.json"
out.write_text(json.dumps(doc, ensure_ascii=False, indent=1) + "\n")
print(f"{sum(len(p) for p in paths.values())} calls at {len(paths)} addresses")
