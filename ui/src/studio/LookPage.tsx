import { ImagePlus, UserRound } from "lucide-preact";
import type { ComponentChildren } from "preact";
import { useEffect, useState } from "preact/hooks";
import { Chat } from "../chat/Chat";
import { FACE } from "../chat/avatar";
import { ServerBackend } from "../chat/session";
import { bot } from "../lib/doc";
import type { Bot } from "../lib/types";
import { Button, Field, Num, pickFile, Select, Text, Toggle } from "../lib/ui";
import { LanguageTabs, Media, upload, Words } from "./fields";
import { editing, isOwner, languages } from "./state";

const COLOURS = ["#2f81f7", "#238636", "#8957e5", "#bf3989", "#da3633", "#bc4c00", "#9e6a03", "#1b7c83"];
const EMOJI = ["🤖", "🏛️", "🔬", "🚂", "🦖", "🪐", "🦉", "🌿"];

export function LookPage({ doc }: { doc: Bot }) {
  const look = doc.look ?? {};
  const kiosk = doc.kiosk ?? {};
  const set = (key: string, value: unknown) => bot.change({ path: ["look", key], value });
  const put = (key: string, value: unknown) => bot.change({ path: ["kiosk", key], value });
  const [as, setAs] = useState<"widget" | "page" | "kiosk">("widget");
  const [backend, setBackend] = useState<ServerBackend>();
  useEffect(() => { bot.settled(() => ServerBackend.open("/", doc.id, { draft: true, channel: "test" })).then(setBackend, () => {}); }, [doc.id, doc.languages.join()]);
  const config = backend && { ...backend.config, look: { ...backend.config.look, ...look }, kiosk: { ...backend.config.kiosk, ...kiosk, idleSeconds: 9999 }, name: doc.name };

  const avatar = look.avatar || "🤖";
  const kind = avatar === "face" ? "face" : avatar.startsWith("vrm:") ? "vrm" : avatar.startsWith("asset:") ? "picture" : "emoji";
  const file = async (accept: string, model: boolean) => {
    const [f] = await pickFile(accept);
    const done = f && (await upload(f));
    if (done) bot.change({ path: ["look", "avatar"], value: `${model ? "vrm" : "asset"}:${done.id}` }, ...(model ? [{ path: ["look", "stage"], value: true }] : []));
  };
  const Tab = ({ id, run, children }: { id: string; run: () => void; children: ComponentChildren }) => <button type="button" role="tab" aria-selected={kind === id} class={kind === id ? "on" : ""} onClick={run}>{children}</button>;

  return (
    <div class="split">
      <main class="page narrow">
        <h1>How visitors see it</h1>
        <LanguageTabs doc={doc} part={{ title: look.title ?? {}, subtitle: look.subtitle ?? {}, launcher: look.launcher ?? {}, invite: look.invite ?? {} }} />
        <Field label="Title" hint="Empty uses the bot's name."><Words rows={1} path={["look", "title"]} value={look.title} placeholder={doc.name} /></Field>
        <Field label="Line under the title"><Words rows={1} path={["look", "subtitle"]} value={look.subtitle} placeholder="Ask me about the galleries" /></Field>
        <Field label="Colour">
          <div class="picks">
            {COLOURS.map((c) => <button type="button" key={c} class={`swatch ${look.accent === c ? "on" : ""}`} style={`background:${c}`} aria-label={c} aria-pressed={look.accent === c} onClick={() => set("accent", c)} />)}
            <input type="color" class="swatch" value={look.accent ?? "#2f81f7"} aria-label="Another colour" title="Another colour" onInput={(e) => set("accent", e.currentTarget.value)} />
          </div>
        </Field>
        <Toggle label="Light background" value={look.theme === "light"} onChange={(v) => set("theme", v ? "light" : "dark")} />
        <Toggle label="Square corners" value={look.corners === "square"} onChange={(v) => set("corners", v ? "square" : "rounded")} />
        <Field label="Picture behind the conversation"><Media kinds="image" value={look.background ?? ""} onChange={(v) => set("background", v)} /></Field>

        <h2>Avatar</h2>
        <div class="tabs" role="tablist">
          <Tab id="emoji" run={() => set("avatar", "🤖")}>Symbol</Tab>
          <Tab id="face" run={() => set("avatar", "face")}>Talking face</Tab>
          <Tab id="picture" run={() => file("image/png,image/jpeg,image/webp,image/gif", false)}>Picture</Tab>
          <Tab id="vrm" run={() => file(".vrm", true)}>3D character</Tab>
        </div>
        {kind === "emoji" && <div class="picks">{EMOJI.map((e) => <button type="button" key={e} class={`btn emoji ${avatar === e ? "on" : ""}`} onClick={() => set("avatar", e)}>{e}</button>)}<div style="width:110px"><Text value={avatar} onChange={(v) => set("avatar", v.trim())} aria-label="Any emoji" /></div></div>}
        {kind === "face" && (
          <div class="facegrid">
            {Object.entries(FACE).map(([key, part]) => (
              <Field label={part.label} key={key}>
                <div class="picks">
                  {Object.entries(part.options).map(([v, name], i) => {
                    const on = (look.face?.[key] ?? (key === "outfit" ? "kurta" : key === "skin" ? "#b97a4b" : i === 0 ? v : "")) === v;
                    const run = () => bot.change({ path: ["look", "face", key], value: v });
                    return v.startsWith("#") ? <button type="button" key={v} class={`swatch ${on ? "on" : ""}`} style={`background:${v}`} aria-label={name} title={name} aria-pressed={on} onClick={run} />
                      : <button type="button" key={v} class={`btn ${on ? "on" : ""}`} aria-pressed={on} onClick={run}>{name}</button>;
                  })}
                </div>
              </Field>
            ))}
          </div>
        )}
        {kind === "picture" && <div class="row"><Button onClick={() => file("image/png,image/jpeg,image/webp,image/gif", false)}><ImagePlus size={15} />Choose another picture</Button><span class="dim small">Pulses gently with the voice.</span></div>}
        {kind === "vrm" && <div class="row wrap"><Button onClick={() => file(".vrm", true)}><UserRound size={15} />Choose another character</Button><span class="dim small">Any .vrm file. VRoid Studio makes them for free.</span></div>}
        <Toggle label="Show the avatar large, above the conversation" hint="Kiosks always do." value={!!look.stage} onChange={(v) => set("stage", v)} />

        <h2>Conversation</h2>
        <Toggle label="Read replies aloud from the start" hint="Visitors can turn the voice on or off themselves." value={!!look.speak} onChange={(v) => set("speak", v)} />
        <Toggle label="Offer the microphone" hint={languages.value.some((l) => l.listen) ? undefined : <>Nothing can listen yet. {isOwner.value ? <a href="#/settings/voice">Set up voice</a> : "An owner can set up voice in Settings."}</>} value={look.listen !== false} onChange={(v) => set("listen", v)} />
        <Toggle label="Show which document an answer came from" value={look.showSources !== false} onChange={(v) => set("showSources", v)} />
        <Toggle label="Ask whether answers were helpful" hint="Thumbs under each answer from documents or the AI. What people didn't like is listed under Improve." value={!!look.feedback} onChange={(v) => set("feedback", v)} />
        <Toggle label="Let visitors save the conversation" value={!!look.transcript} onChange={(v) => set("transcript", v)} />
        <Toggle label="Remember visitors on their own device" hint="When someone comes back within a day the conversation goes on, and what the flow stored in contact is known. Kiosks never do this." value={look.remember !== false} onChange={(v) => set("remember", v)} />

        <h2>Button on websites</h2>
        <Field label="Words on the button" hint="Empty shows only the symbol."><Words rows={1} path={["look", "launcher"]} value={look.launcher} placeholder="Ask us" /></Field>
        <Field label="Stands"><Select value={look.side ?? "right"} options={[["right", "At the bottom right"], ["left", "At the bottom left"]]} onChange={(v) => set("side", v)} /></Field>
        <Field label="Invites visitors after (seconds)" hint="A line beside the closed button. 0 never does."><Num value={look.inviteAfter ?? 0} min={0} max={600} onChange={(v) => set("inviteAfter", v)} /></Field>
        {(look.inviteAfter ?? 0) > 0 && <Field label="The invitation"><Words rows={1} path={["look", "invite"]} value={look.invite} placeholder="Planning a visit? Ask me anything." /></Field>}

        <h2>Kiosk</h2>
        <Field label="Go back to the start screen after (seconds)"><Num value={kiosk.idleSeconds ?? 60} min={15} max={3600} onChange={(v) => put("idleSeconds", v)} /></Field>
        <Field label="Text size" aside={<span class="dim">{Math.round((kiosk.textScale ?? 1) * 100)}%</span>}><input type="range" min="0.7" max="2" step="0.1" value={kiosk.textScale ?? 1} onInput={(e) => put("textScale", Number(e.currentTarget.value))} /></Field>
        <Toggle label="Listen without a button" hint="The microphone opens whenever the bot has finished speaking. Best with a directional microphone." value={!!kiosk.handsFree} onChange={(v) => put("handsFree", v)} />
        <Toggle label="Hide the typing box" value={!!kiosk.hideTyping} onChange={(v) => put("hideTyping", v)} />
      </main>
      <section class="preview" aria-label="Preview">
        <div class="tabs small" role="tablist">{(["widget", "page", "kiosk"] as const).map((m) => <button type="button" role="tab" key={m} aria-selected={as === m} class={as === m ? "on" : ""} onClick={() => setAs(m)}>{{ widget: "Chat button", page: "Own page", kiosk: "Kiosk" }[m]}</button>)}</div>
        <div class={`frame ${as}`}>{backend && <Chat key={`${as}${editing.value}`} backend={backend} config={config} mode={as} base="/" lang={editing.value} />}</div>
      </section>
    </div>
  );
}
