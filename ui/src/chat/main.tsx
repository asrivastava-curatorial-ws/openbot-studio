import "../lib/blank";
import { signal } from "@preact/signals";
import { render } from "preact";
import "../theme.css";
import { Chat, type Mode } from "./Chat";
import { PageBackend, ServerBackend, type Backend } from "./session";

const site = document.querySelector("meta[name=openbot]")?.getAttribute("content") === "site";
const query = new URLSearchParams(location.search);
const [, place, bot] = /\/(b|k|w)\/([^/?#]+)/.exec(location.pathname) ?? [];
const mode: Mode = place === "k" || query.has("kiosk") ? "kiosk" : place === "w" || query.has("widget") ? "widget" : "page";

const embedded = query.has("embed") && parent !== window;
/** What the page around the chat button wants the bot to know. */
const fromPage = () => new Promise<Record<string, unknown>>((done) => {
  if (!embedded) return done({});
  const timer = setTimeout(() => done({}), 1500);
  addEventListener("message", (e) => { if (e.source === parent && e.data?.openbot === "vars") { clearTimeout(timer); done(e.data.vars ?? {}); } });
  parent.postMessage("openbot:ready", "*");
});

async function open(): Promise<Backend> {
  const vars = await fromPage();
  if (site) return PageBackend.open(vars);
  return ServerBackend.open("/", bot, { channel: mode, vars });
}

const root = document.getElementById("app")!;
const said = signal<{ text: string; n: number }>({ text: "", n: 0 });
if (embedded) addEventListener("message", (e) => { if (e.source === parent && e.data?.openbot === "say") said.value = { text: String(e.data.text), n: said.value.n + 1 }; });
open()
  .then((backend) => {
    document.title = backend.config.name;
    const close = mode === "widget" && parent !== window ? () => parent.postMessage("openbot:close", "*") : undefined;
    render(<Chat backend={backend} mode={mode} lang={query.get("lang") ?? undefined} base={site ? "./" : "/"} onClose={close} say={said} />, root);
  })
  .catch((e: Error) => {
    render(<div class="empty" role="alert" style="padding-top:20vh"><p>{e.message}</p></div>, root);
  });
