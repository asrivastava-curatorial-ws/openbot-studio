# Your bot on your own server

You need a Linux server with Docker and a domain name that points at it.

```bash
sed -i 's/^DOMAIN=.*/DOMAIN=bots.yourdomain.org/' .env
docker compose up -d
curl -fs https://bots.yourdomain.org/api/health
```

Your bot is now at `https://bots.yourdomain.org/b/{id}`.

**Publish updates from OpenBot Studio.** On the bot's Share page choose *Add your server* and enter:

- Address: `https://bots.yourdomain.org`
- Token: the `OPENBOT_DEPLOY_TOKEN` from `.env`

After that, *Deploy* sends each new version in one click, and lists what the bot still needs on the server.

**Open the server's own studio.** Models, voices, keys, sign-ins, mail, messaging channels and the inbox are
set up there. Nobody can reach it from the internet; you do through SSH:

```bash
docker compose logs openbot | grep Studio:                 # on the server: the address to open
ssh -L 7789:127.0.0.1:7789 you@bots.yourdomain.org          # on your computer: leave this running
```

Keep that address private, because it signs you in as the owner. For colleagues who answer visitors from
elsewhere, make accounts under Settings, Accounts, and give the studio a name of its own in the `Caddyfile`:

```
studio.yourdomain.org {
	reverse_proxy openbot:7789
}
```

**AI replies and agents** need a language model. This runs one on the same server, with 8 GB of memory or
more. OpenBot finds it by itself:

```bash
docker compose --profile ai up -d
docker compose exec ollama ollama pull gemma4:e2b
```

Any other model server can be chosen in the studio. Without one, AI steps quote your documents.

**Put it on another website.** Paste this before `</body>`:

```html
<script src="https://bots.yourdomain.org/embed.js" data-bot="{id}" defer></script>
```

**Without Docker,** follow the steps at the top of `openbot.service`.

**Behind an AWS load balancer,** send traffic to port 7788, use `/api/health` as the health check, and
run one instance (or turn on sticky sessions), because conversations live in the server's memory. Keep port
7789 closed.
