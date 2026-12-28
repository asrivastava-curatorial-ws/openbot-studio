# Changelog

## 0.3.0

Bots from 0.1 and 0.2 open as they are. The first start brings the files up to date and keeps a copy of the old
ones.

**Agents**
- Agents with a job, rules, tools, documents, results to find out and limits. The model can write a first version from a description.
- They may use tools, flows, tables, other agents and your staff. The visitor or a colleague can be asked before each use.
- Agents ask each other or hand over to each other.
- A trace of every question to the model and every use of a tool, with the tokens used.

**AI models**
- **Test** asks the model a question. It says how soon the answer came and whether the model can use tools, and finds out when they have to be described to it in words.
- Models that think before they answer get room for that. When an answer reaches its limit all the same, visitors hear it up to the last whole sentence, and a run fails with the reason instead of passing on half a report.
- A model that repeats itself without end is stopped, and what it makes up about tools never reaches a visitor.
- Slow computers may take as long as they need for an answer, as long as something keeps coming.
- Answers in parts are checked: numbers, dates, times, addresses, choices, and what each entry of a list has.

**Tools and data**
- Tools from an OpenAPI or Swagger description, a curl command, an MCP server (on the web or on this computer), or 56 ready-made ones for 32 services. Everything about them can be edited and tried out.
- Sign-ins (OAuth 2) to Google, Microsoft 365 and any other service, with a person or a program's own account, renewed before they run out. MCP servers, model servers and mail servers can use them too.
- **Check for changes** compares tools with what the service says today, also when its address has moved to a new version, and takes over what is new without losing what you changed.
- PostgreSQL, MySQL, MariaDB and SQLite. PDF, Word, Excel, CSV and JSON files.
- Bots offer their flows, agents and documents to other programs as an MCP server.

**Automations**
- Flows and agents that start by themselves: at a time, on a web form, a webhook, an email, a changed row, a feed, a new file, the end of a conversation, or a failed run.
- A conversation is over when its flow ends, a caller hangs up, someone walks away from a kiosk, or nobody has written for a while.
- Every run is kept with what each step was given and what came back, and can be repeated.
- Approvals in the inbox or by email, more tries for steps that fail, waiting for days, several flows at the same time.
- Run a flow beside the canvas, use a step's answer as an example while building, and run a flow over a whole list.
- New steps: agent, use a tool, work on a list, several at once, database, file, approval, answer the caller.

**Phone calls**
- Long answers are spoken as the model writes them, and callers hear "One moment…" instead of nothing.
- After a noise in the line the bot goes on with its sentence, and what callers say right before they hang up still counts.
- Staff answer callers from the inbox: what they write is read out, and what callers say appears there.
- Reminders, decisions and a bot's own words for silence reach callers as well.

**Making bots**
- 13 new examples with sample data and tests, and a gallery to choose from.
- A new step goes after the one that is chosen and is joined to it. New rows of a table are filled in with one click.
- Names and functions are offered while a formula is typed, with what comes out. 46 more functions, `cond ? a : b`, lists and objects.
- Settings for how documents are cut and searched, and sorting by the model.
- Tests for agents, flows and automations, with recorded answers of the model.
- Imports workflows from n8n and apps from Dify.
- API to run flows and agents from other programs.

**Servers**
- A server on the internet has a studio that only its owner can reach, for its models, keys, connections, channels and inbox. Deploying lists what the bot still needs there.
- Conversations and runs at rest take up no memory, so a server can stay on for months.

**Fixed**
- An exported website held every row of every table and all documents, also those that the bot doesn't use for visitors. It now brings along only what its conversations look into, and the Share page says which tables and documents anyone can read there. **If you have put a website online that an earlier version exported from a bot with visitors' details in a table, export it again and replace `bot.json`.**
- A field lost the cursor when `=` was typed in front of a formula.
- White text on light accent colours on the chat button, and texts that were hard to read on some others.
- Over a slow connection, a bot could go live without what was typed last.
- On the phone, a bot waited forever for the end of a sentence when the caller's phone sends nothing while it is quiet, and spoke up in the middle of long sentences.
- "Are you still there?" could come while a visitor was still typing, speaking or listening to the bot.

## 0.2.0

Bots made with 0.1 open as they are. The first start brings the files up to date and keeps a copy of
the old ones.

**Languages**
- 114 languages ready to use instead of 4, and over 1,500 more that can be added from a list.
- Natural voices for 64 languages, among them 16 spoken in India.
- Right-to-left scripts, and built-in fonts for every script but Chinese, Japanese and Korean, which use the ones of the system.
- Visitors can write in languages a bot isn't written in, with live translation by an AI model, LibreTranslate, Bhashini or Google. Corrections are remembered.
- Understanding by meaning, across wordings and languages, with a small offline model.
- Dates, numbers and times are understood and written the way each language does, with the words for counting
  people and things: "ಇಬ್ಬರು", "দুখন", "двое", "두 명".

**Making bots**
- Several flows per bot, which call each other or start by themselves: on a topic, an event, or silence.
- New steps: form, table, code, for each, split visitors, wait, run a flow, do it later, email, count a result.
- New questions: several choices, date, time, rating, file, location, web address, and names from your own lists. Choices can be cards with pictures.
- Questions pass what the visitor has said already: "two seats for tomorrow" isn't asked for the day.
- "Hello", "thanks" and "goodbye" are answered in every language without a topic for them.
- "The second one" or "the last" picks a choice, in 66 languages.
- AI replies can run flows as tools.
- Tables inside the bot, with CSV in and out.
- Step-by-step debugger, stops, saved tests, and `openbot-server test` for build servers.
- Version history with comparison, comments, notes, a translation table with CSV and XLIFF, find and replace, and Ctrl+K.
- Import from Dialogflow ES, Botpress 12, Rasa, Typebot, and tables of questions and answers.
- Three new templates: show booking, science quiz, front desk.

**Running bots**
- Channels: Slack, Discord, Microsoft Teams, Google Chat, Matrix, Mattermost, Rocket.Chat, Zulip, Nextcloud Talk, Signal, Messenger, Instagram, LINE, Viber, SMS through Twilio or your own phone.
- Results, a list of misunderstood questions, contacts, writing to many, teams and notes in the inbox.
- Webhooks, API keys, sign-in codes, automatic backups, Prometheus metrics, an OpenAPI description.
- Documents may also be Word, OpenDocument, PowerPoint, spreadsheets and whole websites.
- `openbot-server models get` and `add` take several models at once, and logs keep free of colour codes in a journal.

**Fixed**
- Choosing a folder that you may not write to now says so and prints the command that helps, and no longer leaves the models folder missing.
- The chat on phones and in wide windows.
- Messages and edits made while the connection was gone, or before a slow greeting, are no longer lost, and
  quick messages are answered in the order they were sent.
- Forms, which took "12 tickets" for a day of the month, and the digits of a date for a phone number.
- The Ukrainian Piper voice, which came out silent.

## 0.1.0

First release: flow editor with live collaboration, offline voice in English, Hindi, Kannada and
Assamese, document answers, talking avatars, kiosk, website widget, static website export, server
kit and deploy, Telegram, WhatsApp and phone channels, editable APIs, accounts and roles, and
changeable storage folders.
