# Channels

Publish the bot first, then connect it in Settings, Channels. Each service needs an account or a token of
its own; the dialog says which and where to get it. **Test** checks the token before you save.

| Service | Public address needed | Works on a local network without internet |
| --- | --- | --- |
| Telegram | no | no |
| Discord, Slack | no | no |
| Matrix (Element), Mattermost, Rocket.Chat, Zulip, Nextcloud Talk | no | yes, with your own server of that kind |
| Phone calls through Asterisk | no | yes, for extensions and softphones |
| SMS with an Android phone and SIM card | no | the phone and this computer on one network |
| Signal, through signal-cli-rest-api | no | no |
| WhatsApp, Messenger, Instagram | yes | no |
| Microsoft Teams, Google Chat, LINE, Viber, Twilio | yes | no |
| Custom webhook | as your service needs | yes |

A public address is one that the internet can reach over HTTPS. Set it in Settings, Sharing, or run the bots
on a server of your own ([Running a server](running.md)).

Buttons, pictures and formatting are sent the way each service has them. Where a service has no buttons,
choices become a numbered list and a number is an answer. Voice notes need `ffmpeg`.

> The connections were tested against stand-ins that behave as the services' documentation says, not with
> real accounts. If one doesn't work for you, its API can be corrected without a new version; see below.

## Telegram

1. In Telegram, message **@BotFather**, send `/newbot` and copy the token.
2. Settings, Channels, Telegram. Paste the token, press **Test**, then **Save**.

This works from any computer with internet.

## WhatsApp

Uses Meta's official Cloud API. You need a Meta business account and a public HTTPS address.

1. In Meta's [app dashboard](https://developers.facebook.com/apps/), create an app with WhatsApp and note the phone number ID, a permanent access token and the app secret.
2. Settings, Channels, WhatsApp. Fill them in and press **Save**.
3. Copy the webhook address and verify token shown there into Meta's WhatsApp configuration, and subscribe to **messages**.

Meta charges for some conversations and only lets a bot write freely within 24 hours of the person's last
message. Messenger and Instagram are set up the same way.

## Phone calls

Asterisk answers the call and passes the sound to OpenBot. Extensions and softphones on your network work
offline. A number that anyone can dial needs a SIP line from a telecom provider.

```bash
sudo apt install asterisk
```

In Settings, Channels, connect **Phone calls (Asterisk)** and save. Add the lines it shows to the dialplan;
they look like this:

```bash
sudo tee -a /etc/asterisk/extensions.conf <<'END'
[openbot]
exten => 700,1,Answer()
 same => n,AudioSocket(YOUR-CALL-ID,127.0.0.1:9092)
 same => n,Hangup()
END
sudo asterisk -rx "dialplan reload"
```

Phones whose context includes `openbot` can now dial 700. Callers can also press keys: 1 to 9 pick a choice.
If Asterisk runs on another computer, use this computer's address instead of 127.0.0.1 and allow port 9092
from it only; the line has no encryption.

- Callers may interrupt the bot, by speaking or with a key. If it was only a noise, the bot repeats the sentence and goes on.
- When someone asks for a person, your staff answer from the inbox. What they write is read to the caller, and what the caller says appears there.
- Whoever says nothing is asked twice, and then the bot hangs up. A flow of the bot that starts after silence comes first, if it starts within 30 seconds.
- When a call ends, so does the conversation. An automation can write down each call, with all that was said: see [When a conversation is over](automations.md).

## Anything else

Settings, APIs, **New API**, and start from **Custom webhook**. Say where messages are in what the service
sends, and what to send back. **Read it** and **Show what would be sent** try both without contacting anyone.

## When a service changes

Open Settings, APIs, and pick it. Everything OpenBot knows about the service is there:

- **What to fill in**: the token, the API version and the address.
- **Requests**: each address, header and body. `{{text}}` inserts a value; `"=peer"` keeps its type; `{"$each": list, "$do": …}` repeats for a list; `{"$if": …, "$then": …, "$else": …}` chooses.
- **Reading what comes in**: where the sender, the text, a tapped button and a voice note are.
- **Webhook** or **Open line**: how messages arrive, and how the service proves that they are really from it.
- **Formatting**: how bold, italics and links are written there.

Sign-ins to other services (OAuth 2) are described the same way: `open` is the page where people agree, and
`token`, `refresh` and `revoke` get a token, renew it and give it back.

**Reset to built-in** brings the original back. **Save as a file** lets you pass a fix to someone else.
Expressions are the same as in flows ([Building bots](building-bots.md#values)). Where one isn't enough, a
value may start with `js:` and hold a line of JavaScript.
