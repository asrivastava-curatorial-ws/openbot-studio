#!/usr/bin/env python3
"""Walks through OpenBot Studio in a real browser: two people editing, publishing, a widget on
another website, an exported website, the kiosk, staff handoff, accounts and moving the folders.

    pip install playwright && playwright install chromium
    cargo build -p openbot-server && python3 tests/e2e.py
"""

import base64
import functools
import hashlib
import http.server
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse
import urllib.request
import zipfile
from pathlib import Path

from playwright.sync_api import expect, sync_playwright

ROOT = Path(__file__).resolve().parent.parent
SERVER = Path(os.environ.get("OPENBOT_SERVER", ROOT / "target/debug/openbot-server"))
SHOTS = os.environ.get("OPENBOT_SHOTS")
PORT = 7791
BASE = f"http://127.0.0.1:{PORT}"
BOX = ".chat footer :is(input:not([type=file]), textarea)"


class Studio:
    def __init__(self, folder: Path):
        self.folder = folder
        # Whatever model runs on the developer's computer must not take part.
        env = {**os.environ, "OPENBOT_CONFIG": str(folder / "config"), "XDG_DATA_HOME": str(folder / "data"), "LOCALAPPDATA": str(folder / "data"), "OPENBOT_NO_FIND": "1"}
        self.log = open(folder / "log", "w+")
        self.process = subprocess.Popen([SERVER, "--port", str(PORT)], env=env, stdout=self.log, stderr=subprocess.STDOUT)
        for _ in range(100):
            time.sleep(0.1)
            found = re.search(r"#key=(\w+)", (folder / "log").read_text())
            if found:
                self.key = found.group(1)
                return
        raise SystemExit("The server didn't start:\n" + (folder / "log").read_text())

    def api(self, method, path, body=None, raw=False):
        data = body if isinstance(body, bytes) or body is None else json.dumps(body).encode()
        headers = {"authorization": f"Bearer {self.key}", "content-type": "application/json"}
        with urllib.request.urlopen(urllib.request.Request(BASE + path, data, headers, method=method), timeout=60) as r:
            return r.read() if raw else json.loads(r.read())


def serve(folder: Path, port: int):
    """Another website, on another address."""
    class Quiet(http.server.SimpleHTTPRequestHandler):
        def log_message(self, *_):
            pass

    handler = functools.partial(Quiet, directory=str(folder))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f"http://localhost:{port}"


# Keeps a page's connections in `lines`, to be able to cut them.
LINES = "window.lines = []; window.WebSocket = class extends WebSocket { constructor(...a) { super(...a); lines.push(this); } }"


def step(page, title):
    """The step on the canvas with this name."""
    return page.locator(".step", has=page.locator(".head b", has_text=re.compile(f"^{re.escape(title)}$")))


def main():
    work = Path(tempfile.mkdtemp(prefix="openbot-e2e-"))
    studio = Studio(work)
    failed = []
    with sync_playwright() as p:
        chrome = shutil.which("google-chrome") or shutil.which("chromium")
        browser = p.chromium.launch(executable_path=chrome, args=["--no-sandbox", "--disable-background-networking", "--no-proxy-server", "--autoplay-policy=no-user-gesture-required"])

        def person(**options):
            context = browser.new_context(viewport={"width": 1440, "height": 900}, accept_downloads=True, **options)
            context.add_init_script(LINES)
            page = context.new_page()
            page.set_default_timeout(12_000)
            page.on("pageerror", lambda e: failed.append(f"page error: {e}"))
            return page

        def shot(page, name):
            if SHOTS:
                page.screenshot(path=f"{SHOTS}/{name}.png")

        owner = person()
        try:
            for check in CHECKS:
                start = time.time()
                check(studio, owner, person, shot, work)
                print(f"ok   {check.__doc__}  ({time.time() - start:.1f} s)")
        except Exception as e:
            shot(owner, "failed")
            failed.append(f"{check.__doc__}: {e}")
        browser.close()
    studio.process.terminate()
    if failed:
        print("\n".join(["", "FAILED", *failed]))
        print((work / "log").read_text()[-2000:])
        sys.exit(1)
    shutil.rmtree(work, ignore_errors=True)


def first_start(studio, owner, *_):
    """the first start asks where to keep files"""
    owner.goto(f"{BASE}/#key={studio.key}")
    expect(owner.get_by_role("heading", name="Where should OpenBot keep its files?")).to_be_visible()
    assert "key=" not in owner.url, "the key stays in the address bar"
    owner.get_by_role("button", name="Continue").click()
    owner.locator(".starts button", has_text="Museum guide").click()
    owner.get_by_role("dialog").get_by_label("Name").fill("VITM Guide")
    owner.get_by_role("button", name="Create bot").click()
    expect(owner.locator(".step")).to_have_count(9)


def building(studio, owner, _, shot, __):
    """steps can be added, wired, edited, undone and copied"""
    bot = lambda: studio.api("GET", "/api/bots/vitm-guide")["doc"]
    owner.get_by_role("button", name="Add step").click()
    owner.get_by_label("Find a step").fill("question")
    owner.keyboard.press("Enter")
    owner.get_by_label("Name of this step").fill("Ask the name")
    side = owner.locator(".side")
    side.get_by_label("Asks", exact=True).fill("What is your name?")
    side.get_by_label("Remember the answer as").fill("name")
    expect(owner.locator(".top [role=status]")).to_have_text("Saved")
    node = next(n for n in bot()["nodes"].values() if n["title"] == "Ask the name")
    assert node["data"]["text"]["en"] == "What is your name?" and node["data"]["var"] == "name", node
    # Drag from its first exit to the greeting.
    port = owner.locator(f"[data-node={node['id']}] [data-port=next]").bounding_box()
    target = step(owner, "Greeting").bounding_box()
    owner.mouse.move(port["x"] + 5, port["y"] + 5)
    owner.mouse.down()
    owner.mouse.move(target["x"] + 60, target["y"] + 20, steps=8)
    owner.mouse.up()
    owner.wait_for_timeout(600)
    assert any(e["from"] == node["id"] and e["port"] == "next" for e in bot()["edges"].values()), "the wire wasn't made"
    owner.keyboard.press("Control+z")
    owner.wait_for_timeout(600)
    assert not any(e["from"] == node["id"] for e in bot()["edges"].values()), "undo didn't remove the wire"
    owner.locator(f"[data-node={node['id']}]").click()
    owner.keyboard.press("Control+d")
    owner.wait_for_timeout(600)
    assert sum(n["title"] == "Ask the name" for n in bot()["nodes"].values()) == 2, "duplicate"
    owner.keyboard.press("Delete")
    owner.locator(f"[data-node={node['id']}]").click()
    owner.keyboard.press("Delete")
    owner.wait_for_timeout(700)
    assert len(bot()["nodes"]) == 9, "delete"
    shot(owner, "flow")


def together(studio, owner, person, shot, _):
    """a colleague joins with an invite link and both edit at once"""
    invite = studio.api("POST", "/api/users", {"name": "Meera", "role": "editor"})["invite"]
    other = person()
    other.goto(f"{BASE}/#invite={invite}")
    other.get_by_label("Choose a password").fill("a long enough phrase")
    other.get_by_label("Once more").fill("a long enough phrase")
    other.get_by_role("button", name="Start").click()
    other.get_by_role("link", name="VITM Guide").click()
    assert other.get_by_role("link", name="Settings").count() == 0, "editors don't see settings"
    expect(owner.locator(".top .who[title*=Meera]")).to_be_visible()
    step(other, "Timings").click()
    expect(owner.locator(".step .who")).to_be_visible()
    other.locator(".side textarea").first.fill("We open at half past nine.")
    expect(owner.locator(".step", has_text="We open at half past nine.")).to_be_visible()
    step(owner, "Tickets").click()
    owner.locator(".side textarea").first.fill("Tickets cost 75 rupees.")
    expect(other.locator(".step", has_text="Tickets cost 75 rupees.")).to_be_visible()
    shot(owner, "together")
    # Signing in again with the name and password.
    again = person()
    again.goto(BASE)
    again.get_by_label("Name").fill("Meera")
    again.get_by_label("Password").fill("wrong wrong wrong")
    again.get_by_role("button", name="Sign in").click()
    expect(again.get_by_text("The name or password isn't right.")).to_be_visible()
    again.get_by_label("Password").fill("a long enough phrase")
    again.get_by_role("button", name="Sign in").click()
    expect(again.get_by_role("heading", name="Bots")).to_be_visible()
    for page in (other, again):
        page.context.close()


def testing(studio, owner, _, shot, __):
    """the test chat lights up the path through the flow"""
    steps = owner.locator(".node").count()
    owner.get_by_role("button", name="Test", exact=True).click()
    for key in ("Space", "a", "Backspace"):
        owner.keyboard.press(key)  # too early for the chat, but not meant for the button or the canvas
    expect(owner.locator(".chat .msg.bot").first).to_be_visible()
    expect(owner.locator(BOX)).to_be_focused()
    expect(owner.locator(".addbox")).to_have_count(0)
    expect(owner.locator(".node")).to_have_count(steps)
    owner.locator(BOX).fill("")
    owner.keyboard.type("when do u open tomorow")
    owner.keyboard.press("Enter")
    expect(owner.locator(".chat .msg.bot").last).to_have_text("We open at half past nine.")
    expect(owner.locator(".wires .hot")).to_have_count(1)
    owner.get_by_role("tab", name="Steps").click()
    expect(owner.get_by_role("complementary", name="Test")).to_contain_text("matched Timings")
    shot(owner, "test")
    owner.get_by_role("button", name="Close the test").click()


def publishing(studio, owner, person, shot, _):
    """publishing puts it live, and later edits wait"""
    owner.locator(".top").get_by_role("button", name="Publish").click()
    owner.get_by_role("dialog").get_by_role("button", name="Publish").click()
    expect(owner.locator(".toast", has_text="Version 1 is live.")).to_be_visible()
    visitor = person()
    visitor.goto(f"{BASE}/b/vitm-guide?lang=hi")
    expect(visitor.locator(".msg.bot").first).to_contain_text("स्वागत")
    visitor.locator(BOX).fill("टिकट कितने का है")
    visitor.locator(BOX).press("Enter")
    expect(visitor.locator(".msg.bot").last).to_contain_text("टिकट")
    shot(visitor, "page")
    visitor.get_by_label("भाषा").select_option("en")
    visitor.locator(BOX).fill("ticket price")
    visitor.locator(BOX).press("Enter")
    expect(visitor.locator(".msg.bot").last).to_have_text("Tickets cost 75 rupees.")
    visitor.context.close()


def bad_connection(studio, owner, person, shot, _):
    """nothing is lost that is written before the greeting, while the connection is gone, or over a slow one"""
    visitor = person()
    visitor.route("**/sessions", lambda r: (time.sleep(1), r.continue_()))
    visitor.goto(f"{BASE}/b/vitm-guide?lang=en")
    visitor.locator(BOX).fill("ticket price")
    visitor.locator(BOX).press("Enter")
    expect(visitor.locator(".msg.bot").last).to_have_text("Tickets cost 75 rupees.")
    visitor.evaluate("lines.at(-1).close()")
    visitor.locator(BOX).fill("when do you open")
    visitor.locator(BOX).press("Enter")
    expect(visitor.locator(".msg.user").last).to_have_text("when do you open")
    expect(visitor.locator(".msg.bot").last).to_have_text("We open at half past nine.")
    expect(visitor.locator(".msg.user")).to_have_count(2)
    visitor.context.close()
    # The same for whoever builds the bot.
    owner.goto(f"{BASE}/#/bot/vitm-guide/flow")
    step(owner, "Greeting").click()
    status = owner.locator(".top [role=status]")
    expect(status).to_have_text("Saved")
    name = owner.get_by_label("Name of this step")
    before = owner.evaluate("lines.forEach((l) => l.close()), lines.length")
    name.fill("First words")
    owner.wait_for_timeout(2500)
    assert owner.evaluate("lines.length") > before, "the connection was never gone"
    expect(status).to_have_text("Saved")
    expect(name).to_have_value("First words")
    assert "First words" in [n["title"] for n in studio.api("GET", "/api/bots/vitm-guide")["doc"]["nodes"].values()], "an edit got lost"
    # What was typed last is in the version that goes live, however long it takes to get there.
    owner.evaluate("() => { const line = lines.at(-1), send = line.send; line.send = (m) => setTimeout(() => send.call(line, m), 900); }")
    name.fill("Greeting")
    owner.locator(".top").get_by_role("button", name="Publish").click()
    owner.get_by_role("dialog").get_by_role("button", name="Publish").click()
    expect(owner.locator(".toast", has_text="Version 2 is live.")).to_be_visible()
    owner.wait_for_timeout(1200)
    assert not studio.api("GET", "/api/bots/vitm-guide/versions")["changed"], "it went live without the last change"
    owner.evaluate("lines.at(-1).close()")
    expect(status).to_have_text("Saved")


def widget(studio, owner, person, shot, work):
    """the chat button works on another website, and only on allowed ones"""
    site = work / "site"
    site.mkdir()
    (site / "index.html").write_text(f'<!doctype html><title>Our museum</title><h1>Our museum</h1><script src="{BASE}/embed.js" data-bot="vitm-guide" defer></script>')
    url = serve(site, 7792)
    visitor = person()
    visitor.goto(url)
    visitor.get_by_role("button", name="Chat").click()
    chat = visitor.frame_locator("iframe")
    expect(chat.locator(".msg.bot").first).to_be_visible()
    chat.locator(BOX).fill("ticket price")
    chat.locator(BOX).press("Enter")
    expect(chat.locator(".msg.bot").last).to_have_text("Tickets cost 75 rupees.")
    shot(visitor, "widget")
    chat.get_by_role("button", name="Close").click()
    expect(visitor.locator("iframe")).not_to_be_visible()
    owner.goto(f"{BASE}/#/bot/vitm-guide/publish")
    owner.get_by_label("Websites that may show it").fill("https://www.example.org")
    owner.goto(f"{BASE}/#/bot/vitm-guide/look")
    owner.get_by_label("Words on the button").fill("Ask us")
    owner.wait_for_timeout(700)
    studio.api("POST", "/api/bots/vitm-guide/publish", {})
    visitor.goto(url)
    visitor.get_by_role("button", name="Chat").click()
    visitor.wait_for_timeout(1200)
    assert not chat.locator(".chat").is_visible(), "a website that isn't allowed can show the bot"
    visitor.context.close()


def static_site(studio, owner, person, shot, work):
    """the exported website and its chat button run without a server"""
    owner.goto(f"{BASE}/#/bot/vitm-guide/publish")
    owner.reload()
    with owner.expect_download() as d:
        owner.get_by_role("button", name="Download website (.zip)").click()
    out = work / "exported" / "guide"
    with zipfile.ZipFile(d.value.path()) as z:
        z.extractall(out)
        size = sum(i.file_size for i in z.infolist())
    names = sorted(str(f.relative_to(out)) for f in out.rglob("*") if f.is_file())
    assert "bot.json" in names and "openbot.wasm" in names and not any("studio" in n for n in names), names
    assert size < 6_000_000, size
    url = serve(work / "exported", 7793)
    visitor = person()
    calls = []
    visitor.on("request", lambda r: calls.append(r.url))
    visitor.goto(f"{url}/guide/")
    expect(visitor.locator(".msg.bot").first).to_be_visible()
    box = visitor.locator(BOX)
    box.fill("ಟಿಕೆಟ್ ಬೆಲೆ ಎಷ್ಟು")
    box.press("Enter")
    expect(visitor.locator(".msg.bot").last).to_contain_text("ಟಿಕೆಟ್")
    assert all(c.startswith((url, "data:", "blob:")) for c in calls), [c for c in calls if not c.startswith(url)]
    shot(visitor, "exported")
    other = work / "other"
    other.mkdir()
    (other / "index.html").write_text(f'<!doctype html><title>Our museum</title><h1>Our museum</h1><script src="{url}/guide/embed.js" defer></script>')
    visitor.goto(serve(other, 7794))
    visitor.get_by_role("button", name="Ask us").click()
    expect(visitor.frame_locator("iframe").locator(".msg.bot").first).to_be_visible()
    visitor.context.close()


def kiosk(studio, owner, person, shot, _):
    """the kiosk waits for a touch and goes back when someone leaves"""
    doc = studio.api("GET", "/api/bots/vitm-guide")["doc"]
    assert doc["kiosk"]["idleSeconds"] >= 15
    screen = person()
    screen.clock.install()
    screen.goto(f"{BASE}/k/vitm-guide")
    expect(screen.locator(".attract")).to_contain_text("ಸ್ಪರ್ಶಿಸಿ")
    shot(screen, "kiosk-start")
    screen.locator(".attract").click()
    expect(screen.locator(".msg.bot").first).to_be_visible()
    shot(screen, "kiosk")
    # It never leaves in the middle of a sentence, so give the greeting time to finish.
    for _ in range(12):
        time.sleep(1.5)
        screen.clock.fast_forward((doc["kiosk"]["idleSeconds"] + 5) * 1000)
        if screen.locator(".attract").is_visible():
            break
    expect(screen.locator(".attract")).to_be_visible()
    for _ in range(50):
        latest = next(c for c in studio.api("GET", "/api/conversations?count=20") if c["bot"] == "vitm-guide" and not c["draft"])
        if latest["mode"] == "ended":
            break
        time.sleep(0.1)
    assert latest["mode"] == "ended", "whoever walks away has ended the conversation"
    screen.context.close()


def handoff(studio, owner, person, shot, _):
    """a visitor asks for a person, staff answer from the inbox"""
    studio.api("POST", "/api/bots/vitm-guide/publish", {})
    visitor = person()
    visitor.goto(f"{BASE}/b/vitm-guide?lang=en")
    box = visitor.locator(BOX)
    expect(visitor.locator(".msg.bot").first).to_be_visible()
    box.fill("I want to talk to a person")
    box.press("Enter")
    expect(owner.locator(".toast", has_text="Someone is asking for a person")).to_be_visible()
    owner.goto(f"{BASE}/#/inbox")
    owner.locator(".inbox nav button", has_text="Waiting for you").click()
    owner.get_by_label("Reply").fill("Hello, this is Ravi. How can I help?")
    owner.get_by_role("button", name="Send").click()
    expect(visitor.locator(".msg.operator")).to_have_text("Hello, this is Ravi. How can I help?")
    box.fill("Is there parking for a school bus?")
    box.press("Enter")
    expect(owner.locator(".said.user").last).to_contain_text("school bus")
    shot(owner, "inbox")
    owner.get_by_role("button", name="Hand back to the bot").click()
    box.fill("ticket price")
    box.press("Enter")
    expect(visitor.locator(".msg.bot").last).to_have_text("Tickets cost 75 rupees.")
    visitor.context.close()


def booking(studio, owner, person, shot, _):
    """a visitor books with a calendar, cards and a form, and it lands in the table"""
    studio.api("POST", "/api/bots", {"name": "Shows", "template": "booking"})
    studio.api("POST", "/api/bots/shows/publish", {})
    visitor = person()
    visitor.goto(f"{BASE}/b/shows?lang=en")
    visitor.get_by_role("button", name="Book seats").click()
    visitor.locator(".calendar .days button:enabled").nth(1).click()
    visitor.locator(".card").nth(2).click()
    for answer in ("2", "Asha", "98765 43210", "yes"):
        expect(visitor.locator(".msg.wait")).to_have_count(0)
        visitor.locator(BOX).fill(answer)
        visitor.locator(BOX).press("Enter")
        expect(visitor.locator(".msg.user").last).to_have_text(answer)
        visitor.wait_for_timeout(250)
    expect(visitor.locator(".msg.bot", has_text="Your booking number is 1")).to_be_visible()
    shot(visitor, "booking")
    # Coming back finds the same conversation.
    visitor.reload()
    expect(visitor.locator(".msg.bot", has_text="Your booking number is 1")).to_be_visible()
    owner.goto(f"{BASE}/#/bot/shows/tables")
    expect(owner.locator("table.grid", has_text="Asha")).to_be_visible()
    shot(owner, "tables")
    owner.goto(f"{BASE}/#/bot/shows/people")
    expect(owner.locator("table.grid tbody tr")).to_have_count(1)
    owner.goto(f"{BASE}/#/bot/shows/results")
    expect(owner.locator(".stat").first).to_contain_text("1")
    visitor.context.close()


def step_by_step(studio, owner, _, shot, __):
    """a test can be stopped at every step, and saved for later"""
    owner.goto(f"{BASE}/#/bot/shows/flow")
    owner.get_by_role("button", name="Test", exact=True).click()
    chat = owner.locator(".chat")
    expect(chat.get_by_role("button", name="Book seats")).to_be_visible()
    owner.get_by_role("button", name="Go step by step").click()
    chat.get_by_role("button", name="Book seats").click()
    expect(owner.locator(".heldbar")).to_contain_text("Stopped before Book")
    shot(owner, "debugger")
    owner.get_by_role("button", name="Go on").click()
    expect(chat.locator(".calendar")).to_be_visible()
    owner.get_by_role("button", name="Save as a test").click()
    expect(owner.locator(".toast", has_text="Saved under Tests")).to_be_visible()
    owner.get_by_role("button", name="Close the test").click()
    owner.goto(f"{BASE}/#/bot/shows/tests")
    owner.get_by_role("button", name="Run all").click()
    expect(owner.locator(".note", has_text="All 5 tests")).to_be_visible(timeout=20_000)
    shot(owner, "tests")


def learning(studio, owner, person, shot, _):
    """a question it didn't know is taught in two clicks, and can be taken back"""
    visitor = person()
    visitor.goto(f"{BASE}/b/vitm-guide?lang=en")
    expect(visitor.locator(".msg.bot").first).to_be_visible()
    visitor.locator(BOX).fill("What about parking for buses")
    visitor.locator(BOX).press("Enter")
    expect(visitor.locator(".msg.bot")).to_have_count(2)
    visitor.context.close()
    owner.goto(f"{BASE}/#/bot/vitm-guide/improve")
    row = owner.locator(".miss, .list > *", has_text="parking for buses").first
    row.get_by_role("button", name="Teach").click()
    dialog = owner.get_by_role("dialog")
    dialog.get_by_role("button", name="Add to the topic").click()
    expect(dialog).to_have_count(0)
    phrases = lambda: [p for i in studio.api("GET", "/api/bots/vitm-guide")["doc"]["nodes"]["listen"]["data"]["intents"] for p in i["phrases"]]
    assert "What about parking for buses" in phrases()
    owner.goto(f"{BASE}/#/bot/vitm-guide/flow")
    owner.get_by_role("button", name="History").click()
    expect(owner.locator(".side", has_text="Every change is kept")).to_be_visible()
    shot(owner, "history")


def find_anything(studio, owner, _, shot, __):
    """Ctrl+K finds steps, texts and pages"""
    owner.goto(f"{BASE}/#/bot/shows/flow")
    expect(owner.locator(".step").first).to_be_visible()
    owner.keyboard.press("Control+k")
    owner.keyboard.type("remind them")
    expect(owner.locator(".palette")).to_contain_text("Remind them the day before")
    shot(owner, "palette")
    owner.keyboard.press("Enter")
    expect(owner.get_by_label("Name of this step")).to_have_value("Remind them the day before")


def editable_api(studio, owner, _, shot, __):
    """an outside API can be edited, previewed and reset"""
    owner.goto(f"{BASE}/#/settings/apis/telegram")
    owner.get_by_role("tab", name="text", exact=True).click()
    owner.get_by_label("Address", exact=True).last.fill("{{url}}/v2/bot{{token}}/send")
    owner.get_by_role("button", name="Show what would be sent").click()
    expect(owner.locator("pre.code", has_text="/v2/bot")).to_be_visible()
    owner.get_by_role("button", name="Save", exact=True).click()
    expect(owner.locator(".tag", has_text="Edited")).to_be_visible()
    owner.get_by_role("button", name="Read it").click()
    expect(owner.locator("pre.code", has_text="Asha")).to_be_visible()
    shot(owner, "api")
    owner.get_by_role("button", name="Reset to built-in").click()
    owner.get_by_role("dialog").get_by_role("button", name="Reset").click()
    expect(owner.get_by_role("heading", name="APIs")).to_be_visible()
    text = next(a for a in studio.api("GET", "/api/settings")["apis"] if a["def"]["id"] == "telegram")
    assert not text["edited"] and "/v2/" not in json.dumps(text)


def language(studio, owner, _, shot, __):
    """one of the 1,500 other languages can be added, and a bot written in it"""
    owner.goto(f"{BASE}/#/settings/languages")
    owner.get_by_role("button", name="Add a language").click()
    dialog = owner.get_by_role("dialog")
    dialog.get_by_label("Find a language").fill("garhwali")
    dialog.get_by_role("button", name="Garhwali").click()
    dialog.get_by_label("Its own name").fill("गढ़वळि")
    dialog.get_by_role("button", name="Save", exact=True).click()
    expect(owner.locator(".list", has_text="गढ़वळि")).to_be_visible()
    owner.goto(f"{BASE}/#/bot/vitm-guide/flow")
    owner.locator(".side").get_by_role("button", name="Add", exact=True).first.click()
    dialog.get_by_label("Find a language").fill("garhwali")
    dialog.get_by_role("button", name="गढ़वळि").click()
    owner.locator(".side").get_by_role("tab", name="गढ़वळि").click()
    expect(owner.locator(".side", has_text="Not translated yet")).to_be_visible()
    step(owner, "Timings").click()
    owner.locator(".side textarea").first.fill("दिन मा नौ बजि")
    owner.wait_for_timeout(700)
    doc = studio.api("GET", "/api/bots/vitm-guide")["doc"]
    assert doc["languages"][-1] == "gbm" and doc["nodes"]["hours"]["data"]["texts"][0]["gbm"] == "दिन मा नौ बजि", doc["languages"]
    studio.api("DELETE", "/api/languages/gbm")


class Service(http.server.BaseHTTPRequestHandler):
    """A booking service with an OpenAPI description that changes, and a language model in the style of Ollama."""

    version = 1
    asked = []

    def log_message(self, *_):
        pass

    def answer(self, body, kind="application/json"):
        data = body.encode() if isinstance(body, str) else json.dumps(body).encode()
        self.send_response(200)
        self.send_header("content-type", kind)
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.path == "/openapi.json":
            path = "/shows" if self.version == 1 else "/v2/shows"
            day = {"name": "day", "in": "query", "required": True, "schema": {"type": "string"}}
            hall = {"name": "hall", "in": "query", "schema": {"type": "string"}}
            get = {"operationId": "listShows", "summary": "Shows of a day", "parameters": [day] + [hall] * (self.version - 1)}
            return self.answer({"openapi": "3.1.0", "info": {"title": "Shows"}, "servers": [{"url": "/"}], "paths": {path: {"get": get}}})
        if self.path == "/api/tags":
            return self.answer({"models": [{"name": "standin:latest"}]})
        self.answer({"shows": [{"name": "Dome show", "seats": 80}, {"name": "3D film", "seats": 0}]})

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["content-length"])))
        Service.asked.append(body)
        used = [m for m in body["messages"] if m["role"] == "tool"]
        said = {"role": "assistant", "content": "The Dome show has 80 seats left."}
        if not used:
            name = next(t["function"]["name"] for t in body["tools"] if "shows" in t["function"]["name"].lower())
            said = {"role": "assistant", "content": "", "tool_calls": [{"function": {"name": name, "arguments": {"day": "2027-01-26"}}}]}
        self.answer(json.dumps({"message": said, "done": True, "prompt_eval_count": 90, "eval_count": 12}) + "\n", "application/x-ndjson")


class Office(Service):
    """A service where people sign in: it shows them a page, and only lets the right ones in."""

    codes = {}
    tokens = []

    def do_GET(self):
        me = f"http://127.0.0.1:{self.server.server_port}"
        path, _, query = self.path.partition("?")
        given = dict(urllib.parse.parse_qsl(query))
        if path == "/openapi.json":
            flow = {"authorizationUrl": f"{me}/authorize", "tokenUrl": f"{me}/token", "scopes": {"rows": "Read rows"}}
            schemes = {"login": {"type": "oauth2", "flows": {"authorizationCode": flow}}}
            paths = {"/rows": {"get": {"operationId": "listRows", "summary": "Rows of the table"}}}
            return self.answer({"openapi": "3.1.0", "info": {"title": "Table office"}, "servers": [{"url": "/"}], "security": [{"login": ["rows"]}], "components": {"securitySchemes": schemes}, "paths": paths})
        if path == "/authorize":
            Office.codes["c1"] = given["code_challenge"]
            back = given["redirect_uri"] + "?" + urllib.parse.urlencode({"code": "c1", "state": given["state"]})
            return self.answer(f"<title>Table office</title><p>OpenBot wants: {given['scope']}</p><a href='{back}'>Allow</a>", "text/html")
        inside = self.headers.get("authorization", "").removeprefix("Bearer ") in Office.tokens
        self.answer({"rows": [["Asha", 4]]} if inside else {"error": "Who are you?"})

    def do_POST(self):
        form = dict(urllib.parse.parse_qsl(self.rfile.read(int(self.headers["content-length"])).decode()))
        proof = base64.urlsafe_b64encode(hashlib.sha256(form["code_verifier"].encode()).digest()).rstrip(b"=").decode()
        assert proof == Office.codes.pop(form["code"]), "someone else came back with the code"
        Office.tokens.append("t1")
        self.answer({"access_token": "t1", "refresh_token": "r1", "expires_in": 3600})


def service(port, kind=Service):
    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), kind)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f"http://127.0.0.1:{port}"


def formulas(studio, owner, _, shot, __):
    """a formula is completed while it is typed, and shows what comes out"""
    owner.goto(f"{BASE}/#/bot/shows/flow")
    owner.get_by_role("button", name="Test", exact=True).click()
    owner.locator(".chat").get_by_role("button", name="Book seats").click()
    owner.locator(BOX).fill("tomorrow")
    owner.locator(BOX).press("Enter")
    expect(owner.locator(".chat .card").first).to_be_visible()
    owner.get_by_role("button", name="Close the test").click()
    owner.keyboard.press("Control+k")
    owner.keyboard.type("Seats left")
    owner.keyboard.press("Enter")
    box = owner.locator(".side .words input").first
    before = box.input_value()
    box.fill("")
    box.press_sequentially("=filt", delay=20)
    expect(owner.get_by_role("option", name="filter(list, rule)")).to_be_visible()
    owner.keyboard.press("Enter")
    owner.keyboard.type("shows, it.se")
    owner.keyboard.press("Enter")
    owner.keyboard.type(" > 100", delay=20)
    expect(box).to_have_value("=filter(shows, it.seats > 100)")
    expect(box).to_be_focused()
    expect(owner.locator(".hints .gives")).to_contain_text("= [")
    shot(owner, "formula")
    box.fill(before)
    owner.wait_for_timeout(600)


def tools_and_agent(studio, owner, _, shot, __):
    """a service becomes a tool, follows when it changes, and an agent works with it"""
    url = service(7798)
    studio.api("POST", "/api/connections", {"id": "", "api": "ollama", "name": "Stand-in", "enabled": True, "bot": "", "voice": False, "values": {"url": url}, "start": ""})
    owner.goto(f"{BASE}/#/bot/shows/tools")
    owner.get_by_role("button", name="Add tools").last.click()
    owner.get_by_role("tab", name="OpenAPI").click()
    owner.get_by_label("Address").fill(f"{url}/openapi.json")
    owner.get_by_role("button", name="Read it").click()
    owner.get_by_role("button", name="Add 1 tool").click()
    owner.get_by_label("day *").fill("2027-01-26")
    owner.get_by_role("button", name="Use it once").click()
    expect(owner.locator(".note", has_text="It worked, status 200")).to_be_visible()
    shot(owner, "tool")
    Service.version = 2
    owner.get_by_role("button", name="Check for changes").click()
    expect(owner.locator(".needs")).to_contain_text(f"The address is now {url}/v2/shows.")
    expect(owner.locator(".needs")).to_contain_text("New: \"hall\"")
    owner.get_by_role("button", name="Take the changes").click()
    expect(owner.locator(".needs")).to_have_count(0)

    owner.goto(f"{BASE}/#/bot/shows/agents")
    owner.get_by_role("button", name="Start with an empty one").first.click()
    owner.get_by_label("Name").first.fill("Seat finder")
    owner.locator("main textarea").first.fill("Look up the shows of the day the visitor wants, and say how many seats are left.")
    owner.get_by_role("button", name="Add something it may use").click()
    owner.get_by_role("menuitem", name=re.compile("Shows of a day")).or_(owner.get_by_role("button", name=re.compile("Shows of a day"))).first.click()
    if owner.get_by_role("dialog").count():
        owner.get_by_role("dialog").get_by_role("button", name=re.compile("Close|Done|Add")).last.click()
    owner.get_by_role("button", name="Try it out").click()
    owner.locator(BOX).fill("Are there seats on 26 January?")
    owner.locator(BOX).press("Enter")
    expect(owner.locator(".chat .msg.bot").last).to_have_text("The Dome show has 80 seats left.")
    shot(owner, "agent")
    owner.get_by_role("tab", name="Steps").click()
    expect(owner.get_by_role("complementary", name="Test")).to_contain_text("Shows of a day")
    assert "80" in json.dumps(Service.asked[-1]["messages"]), "the model never saw what the tool found"


def signing_in(studio, owner, _, shot, __):
    """a service that wants people to sign in becomes a tool, once someone has done that"""
    url = service(7799, Office)
    owner.goto(f"{BASE}/#/bot/shows/tools")
    owner.get_by_role("button", name="Add tools").last.click()
    owner.get_by_role("tab", name="OpenAPI").click()
    owner.get_by_role("textbox", name="Address", exact=True).fill(f"{url}/openapi.json")
    owner.get_by_role("button", name="Read it").click()
    owner.locator(".needs").get_by_role("button", name="Sign in").click()
    form = owner.get_by_role("dialog").last
    form.get_by_label("Client ID").fill("openbot")
    form.get_by_role("button", name="Save and sign in").click()
    shot(owner, "signin")
    with owner.expect_popup() as opened:
        owner.get_by_role("link", name="Open the sign-in page").click()
    page = opened.value
    expect(page.locator("p")).to_have_text("OpenBot wants: rows")
    page.get_by_role("link", name="Allow").click()
    expect(page.get_by_role("heading")).to_have_text("Signed in to Table office")
    page.close()
    expect(owner.locator(".needs")).to_have_count(0)
    owner.get_by_role("button", name="Add 1 tool").click()
    owner.get_by_role("button", name="Use it once").click()
    expect(owner.get_by_text("Asha").first).to_be_visible()
    owner.goto(f"{BASE}/#/settings/secrets")
    expect(owner.locator(".list .row", has_text="secret.table_office")).to_contain_text("Ready")


def automation(studio, owner, person, shot, _):
    """an example automation is opened, waits for a colleague, and goes on when they decide"""
    owner.goto(f"{BASE}/#/")
    owner.get_by_role("button", name="New bot").click()
    owner.get_by_role("tab", name="Automations").click()
    owner.locator(".starts button", has_text="Visit requests").click()
    owner.get_by_role("button", name="Create bot").click()
    owner.get_by_role("button", name="Run it now").click()
    expect(owner.get_by_text("Step by step")).to_be_visible()
    owner.get_by_role("button", name="Confirm").click()
    expect(owner.locator("main .tag", has_text="Done")).to_be_visible()
    shot(owner, "run")

    # The same for real: published, through the form, and decided in the inbox.
    owner.get_by_role("link", name="Request a visit").last.click()
    expect(owner.get_by_text("It starts by itself as soon as the bot is published.")).to_be_visible()
    studio.api("POST", "/api/bots/visit-requests/publish", {"note": ""})
    expect(owner.get_by_text("It is on", exact=False)).to_be_visible()
    path = studio.api("GET", "/api/bots/visit-requests/routines")["form"]["path"]
    school = person()
    school.goto(BASE + path)
    school.locator("[name=school]").fill("Sunrise School")
    school.locator("[name=people], input[type=number]").first.fill("42")
    school.locator("input[type=date]").fill("2031-06-20")
    school.locator("input[type=email]").fill("meera@sunrise.example")
    for box in school.locator("form input[type=text]").all():
        if not box.input_value():
            box.fill("Meera Das")
    school.locator("input[type=radio]").first.check()
    school.locator("form button").last.click()
    expect(school.get_by_text("Thank you, Meera Das!")).to_be_visible()
    shot(school, "form")
    school.context.close()
    owner.goto(f"{BASE}/#/inbox")
    badge = owner.locator("header .count, nav .count").first
    waiting = int(badge.inner_text())
    owner.locator("button", has_text="Sunrise School, 42 pupils").click()
    shot(owner, "decision")
    owner.get_by_role("button", name="Confirm").click()
    for _ in range(50):
        run = studio.api("GET", "/api/bots/visit-requests/runs")[0]
        if run["state"] == "done":
            break
        time.sleep(0.1)
    assert run["state"] == "done" and not run["draft"], run
    # Nobody is waiting for that decision any more.
    expect(badge if waiting > 1 else owner.locator("a", has_text="Inbox")).to_have_text(str(waiting - 1) if waiting > 1 else "Inbox")


def from_nothing(studio, owner, person, shot, _):
    """an automation is made from nothing: a flow, a table, and a web form that fills it"""
    owner.goto(f"{BASE}/#/")
    owner.get_by_role("button", name="New bot").click()
    owner.get_by_role("dialog").get_by_label("Name").fill("Lost and found")
    owner.get_by_role("button", name="Create bot").click()
    expect(owner.locator(".step")).to_have_count(2)
    studio.api("POST", "/api/bots/lost-and-found/tables", {"name": "Reports", "columns": [{"name": "what", "kind": "text"}, {"name": "place", "kind": "text"}, {"name": "note", "kind": "text"}]})
    owner.get_by_role("button", name="Main flow").click()
    owner.get_by_role("button", name="New flow").click()
    about = owner.get_by_role("dialog")
    about.get_by_label("Name", exact=True).first.fill("Report")
    for i, name in enumerate(("what", "place")):
        about.get_by_role("button", name="Add a value").click()
        about.get_by_label("Name", exact=True).nth(i + 1).fill(name)
    about.get_by_role("button", name="Done").click()

    # Each new step goes after the one before it, and covers nothing.
    def add(kind):
        owner.get_by_role("button", name="Add step").click()
        owner.get_by_label("Find a step").fill(kind)
        owner.keyboard.press("Enter")

    side = owner.locator(".side")
    add("table")
    side.get_by_label("Table").select_option(label="Reports")
    side.get_by_label("Does").select_option(label="Add a row")
    side.get_by_role("button", name="Fill in every column").click()
    # With none chosen, it goes where the flow has its only open end.
    owner.locator("main.flow").click(position={"x": 60, "y": 500})
    expect(owner.locator(".step.on")).to_have_count(0)
    add("message")
    side.locator("textarea").first.fill("We look for: {{what}}")
    expect(owner.locator(".top [role=status]")).to_have_text("Saved")
    doc = studio.api("GET", "/api/bots/lost-and-found")["doc"]
    flow = next(iter(doc["flows"]))
    steps = sorted((n for n in doc["nodes"].values() if n.get("flow") == flow), key=lambda n: n["x"])
    assert [n["type"] for n in steps] == ["start", "table", "message"], steps
    assert all(b["x"] - a["x"] > 240 for a, b in zip(steps, steps[1:])), "steps cover each other"
    assert {(e["from"], e["to"]) for e in doc["edges"].values()} >= {(a["id"], b["id"]) for a, b in zip(steps, steps[1:])}, doc["edges"]
    assert steps[1]["data"]["values"] == [{"var": "what", "value": "{{what}}"}, {"var": "place", "value": "{{place}}"}, {"var": "note", "value": ""}], steps[1]

    owner.get_by_role("link", name="Automate").click()
    owner.get_by_role("button", name="New automation").first.click()
    owner.get_by_role("dialog").get_by_text("When someone fills in a web form").click()
    expect(owner.get_by_text("“needs to know”: what, place.")).to_be_visible()
    owner.locator("label.switch, .switch, label", has_text=re.compile("^On$")).first.click()
    expect(owner.get_by_text("It starts by itself as soon as the bot is published.")).to_be_visible()
    expect(owner.locator(".top [role=status]")).to_have_text("Saved")
    studio.api("POST", "/api/bots/lost-and-found/publish", {"note": ""})
    expect(owner.get_by_text("It is on", exact=False)).to_be_visible()
    visitor = person()
    visitor.goto(BASE + next(iter(studio.api("GET", "/api/bots/lost-and-found/routines").values()))["path"])
    visitor.locator("[name=what]").fill("A blue umbrella")
    visitor.locator("[name=place]").fill("Engine hall")
    visitor.locator("form button").last.click()
    expect(visitor.get_by_text("We look for: A blue umbrella")).to_be_visible()
    visitor.context.close()
    table = studio.api("GET", "/api/bots/lost-and-found/tables")[0]["id"]
    rows = studio.api("GET", f"/api/bots/lost-and-found/tables/{table}/rows")["rows"]
    assert [(r["what"], r["place"]) for r in rows] == [("A blue umbrella", "Engine hall")], rows


def fitting(studio, owner, *_):
    """no page is wider than the window, with the test beside it and on a phone"""
    pages = ["flow", "agents", "tools", "runs", "runs/list", "tables", "tests", "texts", "documents", "look", "improve", "results", "people", "publish"]
    agent = next(iter(studio.api("GET", "/api/bots/shows")["doc"]["agents"]))
    places = [f"/#/bot/shows/{p}" for p in [*pages, f"agents/{agent}"]] + ["/#/", "/#/inbox", "/#/settings/secrets", "/#/settings/tools", "/#/settings/apis/oauth2"]
    for width in (1240, 390):
        owner.set_viewport_size({"width": width, "height": 860})
        for place in places:
            owner.goto(f"{BASE}{place}")
            owner.wait_for_timeout(120)
            test = owner.get_by_role("button", name="Test", exact=True)
            if width > 1000 and test.count() and not owner.locator(".side.test").count():
                test.click()
                expect(owner.locator(".side.test")).to_be_visible()
            wider = owner.evaluate("document.querySelector('.shell').scrollWidth - innerWidth")
            assert wider <= 1, f"{place} is {wider} px wider than a window of {width}"
    owner.set_viewport_size({"width": 1440, "height": 900})


def moving(studio, owner, _, shot, work):
    """the projects folder moves while everything keeps working"""
    old = Path(studio.api("GET", "/api/storage")["projects"]["path"])
    owner.goto(f"{BASE}/#/settings/storage")
    owner.get_by_role("button", name="Change folder").first.click()
    new = work / "another drive" / "openbot"
    owner.get_by_label("Folder", exact=True).fill(str(new))
    owner.get_by_role("button", name=re.compile("Move everything there|Use this folder")).click()
    expect(owner.locator("code.path").first).to_have_text(str(new), timeout=20_000)
    shot(owner, "storage")
    for _ in range(100):  # The old files go once the new ones are in use.
        if not (old / "openbot.db").exists():
            break
        time.sleep(0.1)
    assert (new / "openbot.db").exists() and not (old / "openbot.db").exists()
    owner.goto(f"{BASE}/#/")
    expect(owner.get_by_role("link", name="VITM Guide")).to_be_visible()
    saved = json.loads((work / "config/storage.json").read_text())
    assert saved["projects"] == str(new), saved


CHECKS = [first_start, building, together, testing, publishing, bad_connection, widget, static_site, kiosk, handoff, booking, step_by_step, learning, find_anything, editable_api, language, formulas, tools_and_agent, signing_in, automation, from_nothing, fitting, moving]
if __name__ == "__main__":
    main()
