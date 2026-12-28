# Using bots from your own programs

Anything that speaks HTTP can talk to a published bot: OpenAvatar Studio, a game, a kiosk of your own or a
script. The addresses below are relative to the OpenBot server, `http://127.0.0.1:7788` on the same
computer. A bot's **Share** page shows ready commands.

Every call, also those the studio itself uses, is described at `/api/openapi.json`. Open that address in any
OpenAPI viewer, or make a client from it:

```bash
npx @openapitools/openapi-generator-cli generate -i http://127.0.0.1:7788/api/openapi.json -g python -o openbot-client
```

## One conversation

```bash
B=http://127.0.0.1:7788/api/v1
S=$(curl -s -X POST $B/bots/museum-guide/sessions -H 'content-type: application/json' -d '{"lang":"kn"}' | jq -r .session)
curl -s $B/sessions/$S/messages -H 'content-type: application/json' -d '{"text":"ಟಿಕೆಟ್ ಬೆಲೆ ಎಷ್ಟು?"}'
```

| Request | |
| --- | --- |
| `GET /api/v1/bots` | Published bots. |
| `GET /api/v1/bots/{bot}` | Name, languages (and whether each can listen and speak), look and kiosk settings. |
| `POST /api/v1/bots/{bot}/sessions` | Starts a conversation. Body, all optional: `lang`, `vars` (starting values, such as `{"hall":"B"}`), `channel` (`page`, `kiosk`, `widget`), `quiet` (the bot waits for the first message), `visitor` (who this is, see below). Returns `session`, `reply` and `events`. |
| `GET /api/v1/sessions/{session}` | The conversation so far. |
| `POST /api/v1/sessions/{session}/messages` | `{"text": "…"}`, `{"choice": "id"}` (several with commas), `{"lang": "hi"}` or `{"lat": 12.97, "lon": 77.59}`. |
| `POST /api/v1/sessions/{session}/audio` | A WAV file as the body. Returns `heard` as well as the reply. |
| `POST /api/v1/sessions/{session}/files?name=photo.jpg` | A picture or document as the body, up to 20 MB. |
| `POST /api/v1/sessions/{session}/rating` | `{"id": "m4", "up": true}`: whether that answer helped. |
| `POST /api/v1/sessions/{session}/speech` | `{"text": "…", "lang": "kn"}`. Returns a WAV file. |
| `POST /api/v1/sessions/{session}/events` | `{"event": "paid", "data": {…}}` starts the flow that waits for it. Needs an API key. |

`reply` is everything the bot said, as plain text. `events` has the details:

| Event | |
| --- | --- |
| `{"t":"message","id","role","text","lang","image","alt","links","sources"}` | Something the bot said. `image` may be a picture (`asset:…`), `audio:…`, `video:…` or `file:…`. |
| `{"t":"wait","expect","choices","suggest"}` | What it expects next: `text`, `choice`, `choices`, `yesno`, `number`, `phone`, `email`, `url`, `date`, `time`, `rating`, `file` or `location`. Choices have `id`, `label`, `note` and `image`. |
| `{"t":"mode","mode"}` | `bot`, `human` (staff have taken over) or `ended`. |
| `{"t":"lang","lang"}` | The conversation switched language. |

**The same person again.** When the bot remembers visitors (Look), the first answer has a `visitor` token. Send
it with the next conversation, and what the flow stored in `contact` is known. Programs with an API key can
send an id of their own instead, such as a membership number.

## Replies while they are written

Add `Accept: text/event-stream` to a message and the events arrive one by one, with two more:
`{"t":"delta","id","text"}` for each piece of an AI reply, and `{"t":"say","id","text"}` for each finished
sentence, ready to be spoken. The last event is `{"t":"idle"}`.

```bash
curl -sN $B/sessions/$S/messages -H 'accept: text/event-stream' -H 'content-type: application/json' -d '{"text":"Tell me about the beam engine"}'
```

## WebSocket

`GET /api/v1/sessions/{session}/ws` carries the same events both ways, which suits voice. Send
`{"t":"text","text":"…"}`, `{"t":"choice","id":"…"}`, `{"t":"lang","lang":"as"}`, `{"t":"stop"}` to interrupt,
or a WAV file as a binary message. A recording is answered with `{"t":"heard","text":"…"}` first. When a
session was started with `quiet`, send `{"t":"start"}` for the greeting.

```python
import asyncio, json, urllib.request, websockets

BASE = "127.0.0.1:7788/api/v1"
start = urllib.request.Request(f"http://{BASE}/bots/museum-guide/sessions", b'{"quiet":true}', {"content-type": "application/json"})
session = json.load(urllib.request.urlopen(start))["session"]

async def talk():
    async with websockets.connect(f"ws://{BASE}/sessions/{session}/ws") as bot:
        await bot.send('{"t":"start"}')
        await bot.send(open("question.wav", "rb").read())
        async for event in bot:
            event = json.loads(event)
            if event["t"] == "say":
                print(event["text"])          # hand it to your avatar

asyncio.run(talk())
```

## The chat button on a website

```html
<script src="https://bots.example.org/embed.js" data-bot="museum-guide" data-lang="kn" data-vars='{"page":"tickets"}' defer></script>
<button onclick="OpenBot.say('Where are the washrooms?')">Ask about washrooms</button>
```

`OpenBot.open()`, `close()`, `toggle()`, `say(text)` and `vars({…})` work from the page's own scripts.

## Running flows and agents

A program can run a flow or an agent without a conversation, and gets the result. This needs an API key from
Settings, API keys. A bot's **Share** page shows the commands for its own flows.

```bash
A="authorization: Bearer YOUR-KEY"; J="content-type: application/json"
curl -s $B/bots/message-sorter/flows/sort/run -H "$A" -H "$J" -d '{"inputs":{"text":"The lift is stuck!"}}'
curl -s $B/bots/exhibit-label-team/agents/editor/run -H "$A" -H "$J" -d '{"task":"Write the label for the Pelton wheel"}'
curl -s $B/bots/message-sorter/flows/sort/many -H "$A" -H "$J" -d '{"rows":[{"text":"When are you open?"},{"text":"Thank you!"}],"atOnce":4}'
```

| Request | |
| --- | --- |
| `POST /api/v1/bots/{bot}/flows/{flow}/run` | `inputs` for what the flow needs to know. Returns `state` (`done`, `failed`, `deciding`…), `output`, `error`, `tokens` and `run`. With `"wait": false` it doesn't wait for the end. |
| `POST /api/v1/bots/{bot}/agents/{agent}/run` | The same with a `task` |
| `POST /api/v1/bots/{bot}/flows/{flow}/many` | Once for every one of up to 10,000 `rows`, or lines of a `csv`, or rows of a `table`. Returns the rows with their results, also as `csv`. |
| `GET /api/v1/bots/{bot}/runs/{run}` | How a run is getting on, with every step |

A caller waits up to five minutes. When a colleague has to decide something, or a step waits for longer than that,
the answer comes at once, with the state `deciding` or `waiting`. Ask for the run by its id later, or let a webhook
tell you when it has ended. Results of more than 1 MB reach whoever waits for them, but aren't kept.

An automation that starts **When another program calls** has an address of its own, `/run/{bot}/{automation}`,
shown on its page. It asks for an API key, or has a secret part in the address, and answers with what the flow
says.

## As an MCP server

`/mcp/{bot}` offers the flows, agents and documents that you chose under **Share** to any program that speaks the
Model Context Protocol over HTTP, in version 2026-07-28 or one of the three before it. It takes an API key as
bearer token.

## Managing bots

Make a key in Settings, API keys. It can be limited to some bots, to reading, and to a number of days.

```bash
A="authorization: Bearer YOUR-KEY"; H=http://127.0.0.1:7788/api
curl -s -H "$A" $H/bots                                                          # all bots
curl -s -H "$A" $H/bots/museum-guide/export -o museum-guide.openbot              # save one as a file
curl -s -H "$A" --data-binary @museum-guide.openbot "$H/bots/import?name=museum-guide.openbot"
curl -s -H "$A" -H 'content-type: application/json' -d '[{"name":"Night sky","time":"11:00"}]' $H/bots/show-booking/tables/shows/rows
curl -s -H "$A" -X POST $H/bots/museum-guide/tests/run                           # play its tests
curl -s -H "$A" -H 'content-type: application/json' -d '{"note":"New hours"}' $H/bots/museum-guide/publish
```

## Being told when something happens

Settings, Webhooks, sends JSON to an address of yours, such as n8n, Node-RED or a script: when a conversation
starts or ends, for every message, when someone asks for a person, when a result is counted, a question isn't
understood, an answer is rated, or a run has ended.

```json
{"event": "goal", "bot": "show-booking", "at": 1798012800, "data": {"session": "…", "goal": "booked", "data": {"people": 2}}}
```

Each request is signed. Compare `x-openbot-signature` with `sha256=` and the HMAC-SHA256 of the timestamp, a
dot and the body:

```python
import hashlib, hmac
def genuine(secret, headers, body: bytes):
    signed = headers["x-openbot-timestamp"].encode() + b"." + body
    return hmac.compare_digest(headers["x-openbot-signature"], "sha256=" + hmac.new(secret.encode(), signed, hashlib.sha256).hexdigest())
```

Failed deliveries are tried again after 1, 5 and 30 minutes, and after 2, 8 and 24 hours.

## Limits

Per visitor address and minute: 20 new conversations, 60 messages, 30 recordings, 10 files and 120 spoken
sentences. Programs on the same computer have no limit. Browsers on other websites may call the API unless
the bot's Share page lists the websites that may show it.
