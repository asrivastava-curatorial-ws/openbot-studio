# OpenBot Studio

Build chatbots, voicebots, AI agents and automations on your own computer. Draw what happens, test it, and
publish it as a page, a kiosk, a chat button on other websites, a website that needs no server, on 18 messaging
services, on the phone, or as work that starts by itself. Everything works offline, in 114 languages out of the
box and over 1,500 more that you can add.

![The flow editor with a test conversation](docs/flow.png)

- **Flow editor** with 28 kinds of steps: questions that understand dates, numbers and names, forms, topics, tables, lists, files, databases, code, APIs, email, reminders, approvals, and handoff to staff. Large bots are split into flows that call each other.
- **Agents** with a job, rules, tools and limits, which work alone or with each other, and ask a visitor or a colleague before they do what can't be undone.
- **Automations** that start at a time, on a web form, a webhook, an email, a file, a feed, or a change in a table, with every run kept step by step.
- **Tools** from a service's OpenAPI description, a curl command, an MCP server or 32 ready-made services, with a key or a sign-in to Google, Microsoft 365 and others (OAuth 2). When a service changes, OpenBot shows what is different and takes it over.
- **Any AI model, or none.** Ollama, llama.cpp, LM Studio or an OpenAI-style server can answer from your documents and run flows as tools. Bots work without one.
- **Voice** that runs on the processor: speech recognition for over 1,600 languages, natural voices for 64, hands-free listening, and a talking face or your own 3D character (VRM).
- **Documents and websites**: the bot answers from PDFs, Word files, spreadsheets, slides and web pages, and shows the page it used.
- **Tools for making bots well**: step-by-step debugger, saved tests, version history with comparison, comments, a translation table, find and replace, and a search for everything (Ctrl+K).
- **Tools for running them**: a staff inbox with teams, contacts, results, a list of misunderstood questions that are fixed in two clicks, webhooks, API keys, backups and Prometheus metrics.
- **Every outside API is editable**: addresses, versions, request bodies and how replies are read. When a service changes something, fix it in Settings, APIs.
- **19 working examples** with sample data and tests: chatbots, agents and automations.
- **Move in**: reads workflows from n8n and Dify, bots from Dialogflow ES, Botpress 12, Rasa and Typebot, and tables of questions and answers.

## Install

Ubuntu, Kubuntu and Debian:

```bash
V=0.3.0
wget https://github.com/asrivastava-curatorial-ws/openbot-studio/releases/download/v$V/OpenBot.Studio_${V}_amd64.deb
sudo apt install ./OpenBot.Studio_${V}_amd64.deb
openbot-studio
```

The [releases page](https://github.com/asrivastava-curatorial-ws/openbot-studio/releases) also has an AppImage, an RPM, a Windows installer and a macOS disk image.

`espeak-ng`, `ffmpeg` and `poppler-utils` are optional. They add a basic voice for over 100 languages, voice notes in chat apps, and better reading of PDFs in Indian scripts.

### Speech and voices

Download them in Settings, Voice and models, or from a terminal:

```bash
openbot-server models                    # what there is
openbot-server models kn                 # what there is for Kannada
openbot-server models get listen-300m    # speech recognition, 279 MB
openbot-server models get meaning        # understands other wordings and languages, 78 MB
openbot-server models get voice-en voice-hi voice-kn
```

For a computer without internet, download the files elsewhere and import them, in Settings, Voice and models,
**Import a file**, or like this:

```bash
wget -c https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-omnilingual-asr-1600-languages-300M-ctc-int8-2025-11-12.tar.bz2
wget -c https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/vits-piper-en_US-kristin-medium.tar.bz2
for l in hi kn as; do wget -c https://github.com/asrivastava-curatorial-ws/openbot-studio/releases/download/voices-1/openbot-voice-$l.tar.bz2; done
openbot-server models add *.tar.bz2
```

### An AI model (optional)

```bash
curl -fsSL https://ollama.com/install.sh | sh
ollama pull gemma4:e4b-it-qat   # 6.1 GB, for a graphics card with 8 GB or more
ollama pull gemma4:e2b          # smaller, for computers without one
```

OpenBot finds it by itself. **Test** in Settings, AI model says how fast it answers here, and whether it can use
tools, which agents need.

## Kiosks and servers

```bash
openbot-studio --kiosk museum-guide      # one published bot, full screen
openbot-server                           # everything, without a window
openbot-server --public-only --bots ./bots --host 0.0.0.0   # only the bots, for a public server
```

The **Share** page of a bot makes a ready server kit (Docker Compose with automatic HTTPS), a website for GitHub
Pages or S3 that needs no server, and the snippet for a chat button.

## Where files are kept

Two folders, both changeable in Settings, Storage, or with:

```bash
openbot-server storage                                         # show them
openbot-server storage --projects /projects/OpenBot/projects --models /projects/OpenBot/models
```

Files are copied, checked and only then removed from the old place. If a drive is missing at the next start,
the app says so instead of starting empty. For a folder that isn't yours yet, it prints the `sudo` command that
allows it.

## Documentation

- [Building bots](docs/building-bots.md)
- [Agents and tools](docs/agents.md)
- [Automations](docs/automations.md)
- [Formulas](docs/functions.md)
- [Languages and voices](docs/languages.md)
- [Channels: Telegram, WhatsApp, phone calls and others](docs/channels.md)
- [Using bots from your own programs](docs/api.md)
- [Running a server](docs/running.md)

## Build it yourself

Needs Rust 1.92, Node 22 and, on Linux, `libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev patchelf`.

```bash
git clone https://github.com/asrivastava-curatorial-ws/openbot-studio && cd openbot-studio
rustup target add wasm32-unknown-unknown
./scripts/build.sh          # packages in target/release/bundle
./scripts/build.sh server   # only openbot-server
```

For development, run `cargo run -p openbot-server` and `npm --prefix ui run dev`. Tests:

```bash
cargo test
python3 tests/e2e.py        # the whole app in a real browser; needs: pip install playwright
```

| Folder | |
| --- | --- |
| `crates/core` | The conversation engine, language files and document search. No input or output of its own, so it also runs in the browser. |
| `crates/server` | The web server, voice, channels, publishing and storage. |
| `crates/wasm` | The engine for exported websites. |
| `ui` | Studio, visitor pages and test page (Preact, TypeScript). |
| `src-tauri` | The desktop window around the server (Tauri 2). |
| `tools` | Makes the language files, the fonts, the API description, the page on formulas and the AI4Bharat voices. |
| `examples` | The bots, agents and automations under **New bot**. |

## Licence

GPL-3.0-or-later. No code of Botpress, n8n, Dify or any other platform is in it. It builds on [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx), [Omnilingual ASR](https://github.com/facebookresearch/omnilingual-asr), [AI4Bharat Indic-TTS](https://github.com/AI4Bharat/Indic-TTS), [Piper](https://github.com/OHF-Voice/piper1-gpl), [multilingual E5](https://huggingface.co/intfloat/multilingual-e5-small), [Silero VAD](https://github.com/snakers4/silero-vad), [CLDR](https://cldr.unicode.org), [QuickJS](https://github.com/quickjs-ng/quickjs), [three-vrm](https://github.com/pixiv/three-vrm), [Tauri](https://tauri.app) and others. Each downloadable model shows its own licence in Settings, Voice and models.
