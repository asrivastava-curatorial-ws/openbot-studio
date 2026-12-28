# Building bots

A bot is a set of steps joined by wires. Press **Add step** (or `A`) and type a few letters: the new step goes
after the one that is chosen, or where the flow has its only open end. Drag from the dot on one step to another to
join them in any other way. `Ctrl+K` finds any step, text or page.

## Steps

| Step | What it does |
| --- | --- |
| Message | Says something, with a picture, sound, video, file or link buttons. Several versions take turns. |
| Question | Asks, checks the answer and remembers it: text, number, yes or no, email, phone, web address, one or several choices, date, time, rating, photo or file, location, or something from a list of names. |
| Form | Asks several questions. Visitors may answer them in any order, several at once, and correct one at the end. |
| Topics | Waits for a message and picks a path by what was meant. |
| Agent | Puts one of the bot's agents to work: with tools, rules and a job to finish. See [Agents and tools](agents.md). |
| AI reply | A language model answers. It can quote your documents, run flows by itself, look at pictures, and fill in fields you name. |
| Find in documents | Quotes the best matching sentence. Needs no model. |
| Condition, Set values | Choose a path, and store or calculate. |
| Split visitors | Sends a share each way, to compare two versions. |
| For each | Goes through a list. |
| Wait | A pause, until a time, or until another program calls. |
| Run code | JavaScript in a sandbox: no files, no network, five seconds unless you allow more. |
| Run a flow | Runs another flow and comes back. |
| Do it later | Starts a flow for this visitor at a later time, such as a reminder. |
| Table | Finds, counts, adds, changes or removes rows. |
| Call an API, Use a tool | Asks or tells another system. |
| Send an email | Through your mail server. |
| Count a result | Marks a booking, a lead or anything else worth counting. |
| Ask a person | Hands the conversation to your staff in the inbox. |
| Ask for approval | Waits until a colleague has decided. |

More steps for lists, files and databases are on the page about [automations](automations.md): work that starts
by itself, without a visitor.

Questions and forms don't ask for what the visitor has said already. After "book two seats for tomorrow"
a booking bot goes on with the show, and only asks for the day when it wasn't mentioned. Dates, times,
numbers, phone numbers, email addresses, choices and listed names are taken this way, and only when they are
unmistakable. A single question can be told to ask anyway. A question for any text, such as "What is wrong?",
can take the first message as its answer: switch on **The message that led here may be the answer**.

Greetings, thanks and goodbyes get a short reply in the visitor's language, in all languages, unless a topic of
yours is about them. The words are in Settings, Languages; the switch is under *About this bot*.

## Flows

Large bots stay readable when each task has a flow of its own. Choose steps and press `Ctrl+G` to move them
into one. A flow can start in four ways:

- another step runs it, and the conversation comes back when it ends,
- the visitor mentions its topic, whatever they were doing before. They can go back to that afterwards,
- something happens elsewhere: `POST /api/v1/sessions/{id}/events` with `{"event": "paid"}`,
- the visitor has said nothing for a while.

An AI step can run flows as tools. Give the flow a description, and say which values it needs.

With **Answer in parts** it gives values instead of a sentence: a number, a date, one of your choices, or a list
whose entries have parts such as `item, count, price`. What doesn't fit is asked for once more. Then the step
leaves through its *Couldn't answer* exit, or the run fails.

## Topics and names

Give each topic five or more example questions, worded the way visitors ask. Without any model they are
compared by their words, their spelling and, for speech, their sound. With **Meaning** installed
(Settings, Voice and models, 78 MB) or an AI model, other wordings and other languages match too.

Lists of names (Tables, **New list**) teach the bot your exhibits, products or places. `@exhibit` in an
example question stands for any of them, and the one that was named is kept as a variable.

## Values

`{{name}}` puts a value into a text. In boxes for values, `=` starts a calculation:

```
=price * people
=if(age < 12, "free", "95 rupees")
=add_days(today(), 7)
=filter(shows, it.day == today() and it.seats > 0)
```

Names and functions are offered while you type, with what comes out after a test. [Formulas](functions.md) lists
all of them.

## Documents

Under **Documents** the bot gets PDFs, Word and OpenDocument files, spreadsheets, slides, web pages or whole
websites to answer from. Labels let a step or an agent read only some of them. *How documents are cut and
searched* sets how long a passage is, whether questions are compared by words, by meaning or by both, and
whether the model sorts what was found before it answers.

## Testing

**Test** opens a conversation with the draft beside the canvas.

- **Steps** lists the way the bot took and why. **Values** shows what it knows.
- The bug button goes step by step. A stop on a step (`B`) holds the bot there; values can be changed before it goes on.
- **Save as a test** keeps the conversation, with what the model said. **Tests** plays all of them after a change and lists steps that no test reaches.

A test plays a conversation, an agent, a flow, or an automation with an example event. Tests can give fixed
answers for APIs, tools and AI models, and begin with empty tables, so they come out the same every time. In a
build server:

```bash
openbot-server test museum-guide.openbot --junit report.xml
```

## Working together

Everyone with an account edits at once and sees where the others are. **History** keeps every change: compare
any two states and bring one back. **Comments** belong to a step and can be ticked off.

**Texts** shows everything the bot says in two languages side by side, also as a CSV or XLIFF file for
translators, with find and replace across the whole bot.

## After publishing

- **Improve** lists what visitors asked that the bot didn't understand, or answered badly. Two clicks add a question to a topic. It also says which topics are too much alike.
- **Results** counts conversations, languages, channels, busy hours, results and ratings, and shows on the flow where people leave. No names or messages are in it.
- **People** remembers those who write on messaging channels, as `contact`. A flow can be sent to all of them, or to those with a tag.

## Bringing a bot from elsewhere

**Import** on the first page reads Dify (.yml), n8n (.json), Typebot (.json), Dialogflow ES (.zip), Botpress 12
(.tgz), Rasa (.zip or nlu.yml), and tables of questions and answers (.csv, .xlsx). What has no counterpart is
listed, and stays as a note on the canvas until you have finished it. Bots from Botpress Cloud can't be read.

## Shortcuts

| | |
| --- | --- |
| `Ctrl+K` | Find a step, text, page or action |
| `A`, `F`, `B` | Add a step, show everything, stop the test here |
| `Ctrl+C` `Ctrl+X` `Ctrl+V` `Ctrl+D` | Copy, cut, paste (also into another bot), duplicate |
| `Ctrl+G` | Make a flow of the chosen steps |
| `Ctrl+Z` `Ctrl+Shift+Z` | Undo, redo |
| Shift-drag, arrow keys | Choose several, move them |
