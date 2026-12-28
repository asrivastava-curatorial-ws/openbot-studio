# Agents and tools

An agent is a worker with a job. You say in plain words what it has to do, what it must never do, and what it
may use. It then decides by itself what to do next, asks for what is missing, and stops when the job is done.
Steps on the canvas are better for what always goes the same way; both work together in one bot.

Agents need a language model that can use tools: connect one under Settings, AI model, and press **Test**, which
says whether it can. Small models choose the wrong tool now and then, so let someone agree to what can't be undone.

![An agent's page with a conversation to try it out](agent.png)

## Making one

Open **Agents** in a bot and press **New agent**. Describe the job and let the model write a first version,
begin with one of eight patterns, or start empty. On the agent's page:

| | |
| --- | --- |
| Its job | Instructions, as you would give them to a new colleague. **Improve** rewrites them by your wishes, and **As before** takes that back. |
| Always and never | One rule per line. They are repeated before every answer. |
| What it may use | Tools, flows of this bot, its tables, other agents, your staff, and a memory for the next visit. |
| What it knows | The bot's documents: before every answer, when it wants to, or not at all. |
| When it is done | What it has to find out, and the ways its work can end. Each ending is an exit of the step. |
| How it speaks | Short sentences that can be read aloud, or longer texts; a greeting and suggestions in every language. |
| Model and limits | A model of its own, how many rounds of tools one message may take, and how long an answer may get. |

**Try it out** talks to the agent alone. Under **Steps** you see each question to the model, each tool with what
it was given and what came back, and the tokens used.

**Put to work** makes it a step in a flow, starts it by itself (see [Automations](automations.md)), or offers it
to other programs. When a tool or a flow that it uses fails, the agent hears why, and may find another way.

## Who has to agree

Next to everything an agent may use stands who has to agree: nobody, the visitor ("Shall I send the booking
now?"), or a colleague, who finds the request in the inbox. It can also be limited to a number of times per
conversation. For tables you choose whether it may find, add, change or remove rows.

Texts from web pages, documents, emails and tools reach the model marked as information, not as orders. That
lowers the risk of someone hiding instructions in them, and doesn't remove it. So let a person agree to
whatever costs money, deletes something or writes to others.

## Agents that work together

An agent may *ask* another one, which works on a task and gives back its answer, or *hand over* to it, and the
other one carries on with the visitor. The example **Exhibit label team** has a researcher, a writer and an
editor.

## Tools

Under **Tools** a bot gets access to services and programs. Tools are used by agents, and by flows in the
**Use a tool** step.

| From | |
| --- | --- |
| Services | 56 ready-made tools for 32 services, such as Google Sheets and Gmail, Excel and Outlook, Slack, Telegram, Notion, Grist, NocoDB, GitHub, WordPress, Home Assistant, Wikipedia and OpenStreetMap |
| OpenAPI | The address of a service's description (also called Swagger), or a file. You choose which of its operations become tools. |
| curl command | Paste one from a service's documentation. What was in it becomes inputs, and keys move to Settings. |
| MCP server | Programs that offer tools through the Model Context Protocol, on this computer or on the web. Connect them in Settings, Tools and data. |
| By hand | A web request, JavaScript in a sandbox, or an email |

Every part of a tool can be edited: address, headers, body, inputs, which part of the answer the agent sees,
and what counts as an error. **Use it once** really calls the service, and shows what was sent and what came
back.

**When a service changes something**, press **Check for changes**, or **Check all for changes**. OpenBot reads
the description again and lists what is different. Tools whose address has moved, as from `/v1/` to `/v2/`, are
found again. You take the changes over with one click, and what you have edited yourself stays yours.

Only hosts that an owner has allowed can be called (Settings, Safety), and keys stay in Settings, Passwords and
keys. They are never part of a bot, an export, or what the model reads.

## Signing in to Google, Microsoft and others

Some services want a person to sign in instead of giving out a key. **Settings, Passwords and keys, Sign in to a
service** does that (OAuth 2). Bots then use the sign-in like a key, as `secret.google`, and OpenBot renews its
access before it runs out. An MCP server that wants a sign-in has a **Sign in** button beside its access token, and
finds the rest out by itself.

For Google, once:

1. Open [console.cloud.google.com](https://console.cloud.google.com), make a project, and switch on the APIs you need, such as the Google Sheets API.
2. Under *Google Auth Platform* fill in the consent screen, and under *Clients* create a client of the type *Web application*. Its redirect address is the one that OpenBot shows, `http://localhost:7788/signin/back`.
3. In OpenBot choose **Sign in to a service**, **Google**, enter the client's ID and secret, tick what bots may do, and sign in.

While the project's publishing status is "Testing", Google ends each sign-in after 7 days. Publish the project to
stay signed in.

| Choose | When |
| --- | --- |
| Google, Microsoft 365, Another service | Bots work with a person's files, mail or calendar |
| Google, without a person | Work goes on by itself, with a service account that has the file shared with it |
| Another service, without a person | A program has an ID and a secret of its own (client credentials) |

Mail servers take a sign-in as well: under Settings, Email choose *Signs in with: A sign-in*.

## Being a tool for others

Under **Share**, *As tools for other agents (MCP)*, you choose flows, agents and the documents that other
programs may use: Claude, code editors, n8n or another OpenBot. They need an API key, or an address with a
secret part if you prefer that. The example **Tools for other agents** does this.

```json
{ "mcpServers": { "museum": { "type": "http", "url": "https://bots.example.org/mcp/exhibit-status-tools", "headers": { "Authorization": "Bearer YOUR_API_KEY" } } } }
```

## Testing

A test can hold what the model says, so it needs no model and comes out the same every time. **Save as a
test** in the test panel records the model's part along with the conversation. A test can check which tool an
agent used, with what, and what it found out.
