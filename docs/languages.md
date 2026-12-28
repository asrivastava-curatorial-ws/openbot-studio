# Languages and voices

114 languages are ready to use, among them every scheduled language of India. "Ready" means that the bot's own
small phrases, yes and no, dates and numbers are there, so that visitors can write in the language and be
understood. Over 1,500 more can be added in Settings, Languages, **Add a language**; the speech recogniser
knows them all.

A bot uses the languages you choose under *About this bot*, in three ways:

1. **Written by you.** *Texts* shows two languages side by side, and drafts what is missing with an AI model or a translation service, for a speaker of the language to correct.
2. **Translated live.** Under *Also answers in, translated live*, visitors write in any language and get answers in it. This needs an AI model, LibreTranslate, Bhashini or Google (Settings, Translation). Corrections you make there are used from then on.
3. **Followed automatically.** The bot notices which language someone writes in and switches, if it knows it.

## Listening

One recogniser covers over 1,600 languages. Install it once in Settings, Voice and models:

```bash
openbot-server models get listen-300m     # 279 MB; listen-1b is slower and spells better
```

How well it understands differs a lot between languages. In our tests with computer-made speech, the
300M model misspelt many words in Indian languages, so spoken questions are also compared with your example
questions by their sound. Asked questions worded like its examples, the museum guide understood 58 of 60 in
Hindi, 58 of 60 in Kannada, 55 of 60 in Assamese and 32 of 38 in English, and took none for the wrong topic.
It took about 1 in 13 questions about something else for one of its topics.

Try your own staff's voices in the hall where the bot will be used, with the **Speak** button in Settings,
Voice and models. What helps, in this order:

1. More example questions in each topic, worded the way visitors ask.
2. A directional microphone, and *Noise reduction* for busy halls.
3. The 1B model.

whisper.cpp, faster-whisper, or any program that prints text can take its place for single languages.

## Speaking

64 languages have a natural voice that runs offline, often several. All of them were downloaded, made to
speak and written down again by the recogniser; most came back almost word for word. The voices made from
Common Voice recordings (Croatian, Irish and a few others) sound rough. Dogri,
Kashmiri, Konkani, Maithili, Sanskrit and Sindhi have none of their own, so a Hindi, Marathi or Urdu voice
reads them with an accent. Santali has none yet.

- `sudo apt install espeak-ng` adds a small, robotic voice for over 100 languages.
- Any [Piper voice](https://github.com/k2-fsa/sherpa-onnx/releases/tag/tts-models), and any voice for sherpa-onnx that comes as `model.onnx` with `tokens.txt`, can be imported: `openbot-server models add FILE --language CODE`.
- Speech servers with an OpenAI-style address, and any program that writes a WAV file, work as well.

The voices for Assamese, Bengali, Bodo, Gujarati, Hindi, Kannada, Malayalam, Manipuri, Marathi, Odia, Punjabi,
Rajasthani, Tamil and Telugu are from AI4Bharat. They are converted by this project and downloaded from
its own releases, where the *Voices* workflow puts them (Actions, Voices, **Run workflow**, once). You can
also convert one yourself:

```bash
pip install numpy onnx
wget -c https://github.com/AI4Bharat/Indic-TTS/releases/download/v1-checkpoints-release/ta.zip   # 1.5 GB
python3 tools/indic-voice/convert.py ta.zip           # writes openbot-voice-ta.tar.bz2, about 77 MB
openbot-server models add openbot-voice-ta.tar.bz2
```

## Understanding by meaning

**Meaning** (Settings, Voice and models, 78 MB) compares questions by what they mean, across languages and
wordings. Someone may ask in Tamil about a topic whose examples are in English, and find a passage in an
English PDF. It is a small model that runs on the processor. Bots work without it, by words, spelling and sound.

## Checking the phrases

Phrases marked *Unchecked* were written by an AI model; names, dates and most numbers come from CLDR. Those in
Hindi, Kannada and Assamese were written with machine help as well. Please have a speaker read a language once, in Settings,
Languages, **Edit**, before visitors hear it. Corrections are kept when you update.

`crates/core/lang/kn.json` shows the format of a language file. New ones are welcome;
`tools/languages/build.py` fills in dates, numbers and names from CLDR. How people count in everyday speech
("ಇಬ್ಬರು", "দুখন", "двое"), and the numbers of languages that CLDR has none for, are in
`tools/languages/numbers.txt`.
