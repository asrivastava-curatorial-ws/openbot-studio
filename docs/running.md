# Running a server

The desktop app is a window around `openbot-server`, which also runs without one:

```bash
openbot-server                            # studio, bots and API on http://127.0.0.1:7788
openbot-server --host 0.0.0.0             # also for others on the network
openbot-server --public-only --bots ./bots --host 0.0.0.0   # only the bots, for a public server
openbot-server --help
```

On a local network, switch on Settings, Sharing instead: it adds HTTPS, which browsers insist on before they
allow a microphone. Colleagues open the address shown there and sign in with the account you make for them.

## On the internet

A bot's **Share** page makes a server kit: the program, the bot, a Docker Compose file and automatic HTTPS. Its
README has the three commands. Afterwards **Deploy** on the same page sends each new version, and lists what the
bot still needs over there, such as a key or a model.

That server shows its bots to everyone and its own studio only through SSH. Without the kit:

```bash
openbot-server --public-only --host 0.0.0.0 --address https://bots.example.org --studio 127.0.0.1:7789
ssh -L 7789:127.0.0.1:7789 you@bots.example.org    # on your computer, then open the address that the server printed
```

Behind a load balancer or proxy, add `--trust-proxy`, use `/api/health` as the health check, and run one
instance: conversations live in its memory and in a SQLite file.

## Accounts

| Role | May |
| --- | --- |
| Operator | read and answer conversations, edit rows of tables |
| Editor | also build, test and publish bots |
| Owner | also manage accounts, connections, voices, sharing, storage and backups |

Everyone can switch on sign-in codes from a phone app for their own account. Settings, Activity lists who
changed what.

## What bots may reach

Editors can build bots, but only an owner decides what those bots may get at:

- **Websites** that tools and API steps may call, and **folders** that steps and automations may use: Settings, Safety.
- **Databases** and **MCP servers**: Settings, Tools and data. Database connections only read unless you allow more. An MCP server on this computer is a program that runs with OpenBot's own rights, so connect only those that you trust.
- **Passwords, keys and sign-ins** to other services: Settings, Passwords and keys. Bots use them by name, and nobody can read them there again.

As long as no AI model is chosen in Settings, OpenBot looks for Ollama, llama.cpp and LM Studio on the same
computer. `OPENBOT_NO_FIND=1` turns that off.

## Backups

Settings, Backups, writes everything into one file every day or week and keeps the last ones. Give it a
folder on another drive. By hand, and on a new computer:

```bash
openbot-server backup /mnt/backup
openbot-server restore /mnt/backup/openbot-2026-12-23-143214.openbot-backup   # stop the server first
```

The file holds passwords and conversations, so keep it as safe as the computer. Voices and models aren't in
it; they can be downloaded again.

## Watching it

`/metrics` has numbers for Prometheus: messages, answering times, errors, open conversations and each bot's
results. On the same computer it is open; from elsewhere send an API key.

```yaml
scrape_configs:
  - job_name: openbot
    static_configs: [{ targets: ["127.0.0.1:7788"] }]
```

`RUST_LOG=openbot_server=debug` makes the log more talkative.

## How much it can take

Measured with version 0.3.0 on two processor cores, which also ran the test itself, with written messages and
no AI model:

| | |
| --- | --- |
| 300 visitors talking at once | half of the answers within 0.01 s, the slowest after 0.03 s |
| 1,200 visitors arriving within 3 seconds | nobody left without an answer; half of the answers within a second, the slowest after 3.3 s |
| Automations | 100 runs a second one after the other, 200 a second with 20 at once |
| 500 requests that wait for a colleague | taken in 0.6 s, and still there after a restart |
| 100,000 conversations, 20,000 people and 50,000 runs kept | the inbox, results, people and runs open within 0.08 s |
| A table with 50,000 bookings | 0.1 s to check the free seats and answer |
| Memory | 70 MB to begin with, 200 MB with several thousand conversations |

Speech and AI models need far more: each spoken message keeps a core busy for a second or more, and an AI
model needs a graphics card to answer several visitors at the same time.

## What is kept, and for how long

| | |
| --- | --- |
| Conversations | 30 days, or what you set under Settings, Safety |
| People | those who write on messaging channels, and web visitors when the bot remembers them (Look). *People* exports or forgets one person with all their conversations. |
| Runs of automations | as long as conversations; those of drafts for a week |
| Results | only counts, without names or messages |
| Projects folder | bots, documents, tables, accounts and settings, in `openbot.db` |
| Models folder | voices and models |

Nothing leaves the computer unless a bot, a channel or a connection that you set up sends it.
