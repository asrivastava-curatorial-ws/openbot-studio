/* OpenBot chat button.
   <script src="https://your-server/embed.js" data-bot="my-bot" defer></script>
   How it looks comes from the bot's Look page. These win over that:
   data-side="left" data-color="#2f81f7" data-label="Ask us" data-open="true" data-lang="hi" data-vars='{"page": "shop"}'
   On the page: OpenBot.open(), OpenBot.close(), OpenBot.say("How much is a ticket?") */
(function () {
  "use strict";
  var me = document.currentScript;
  if (!me || window.OpenBot) return;
  var opt = me.dataset;
  var base = me.src.replace(/embed\.js(\?.*)?$/, "");
  // Without data-bot this script sits next to an exported website.
  var url = (opt.bot ? base + "w/" + encodeURIComponent(opt.bot) + "?embed" : base + "index.html?widget&embed") + (opt.lang ? "&lang=" + encodeURIComponent(opt.lang) : "");
  var look = {}; // Written here when a website is exported, else asked from the server.
  var vars = {};
  try { vars = JSON.parse(opt.vars || "{}"); } catch (e) { console.warn("OpenBot: data-vars isn't valid JSON"); }

  function words(texts) {
    var want = [opt.lang].concat(navigator.languages || [navigator.language], look.lang);
    for (var i = 0; i < want.length; i++) {
      var code = String(want[i] || "");
      var text = texts && (texts[code] || texts[code.split("-")[0]]);
      if (text) return text;
    }
    return "";
  }

  var host = document.createElement("div");
  var root = host.attachShadow({ mode: "open" });
  var style = document.createElement("style");
  var frame = document.createElement("iframe");
  frame.allow = "microphone; autoplay; geolocation; clipboard-write";
  var button = document.createElement("button");
  button.type = "button";
  button.className = "main";
  button.setAttribute("aria-expanded", "false");
  var note = document.createElement("div");
  note.className = "note";
  note.hidden = true;
  var svg = '<svg width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">';
  var talk = svg + '<path d="M21 12a8 8 0 0 1-8 8H4l2-3a8 8 0 1 1 15-5z"/></svg>';
  var shut = svg + '<path d="M6 6l12 12M18 6L6 18"/></svg>';

  // Dark on light colours, and white on the others, which are deepened as far as white needs it to be read.
  function behindText(hex) {
    var long = hex.length < 6 ? hex.replace(/[0-9a-f]/gi, "$&$&") : hex;
    var parts = [1, 3, 5].map(function (i) { return parseInt(long.substr(i, 2), 16); });
    function light(by) {
      var l = parts.map(function (x) { var v = x * by / 255; return v <= 0.04 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); });
      return 0.2126 * l[0] + 0.7152 * l[1] + 0.0722 * l[2];
    }
    if (light(1) >= 0.4) return [hex, "#0d1117"];
    var by = 1;
    while (light(by) > 0.18) by -= 0.02;
    return ["rgb(" + parts.map(function (x) { return Math.round(x * by); }).join(",") + ")", "#fff"];
  }

  function paint() {
    var side = (opt.side || look.side) === "left" ? "left" : "right";
    var hex = opt.color || look.accent || "";
    var both = behindText(/^#[0-9a-f]{3,8}$/i.test(hex) ? hex : "#2f81f7");
    var color = both[0];
    var label = opt.label || words(look.launcher);
    var square = look.corners === "square";
    style.textContent =
      ":host{all:initial}*{box-sizing:border-box}" +
      ".main{position:fixed;" + side + ":20px;bottom:20px;z-index:2147483000;min-width:56px;height:56px;padding:0 15px;border:0;border-radius:" + (square ? "8px" : "28px") + ";background:" + color + ";color:" + both[1] + ";cursor:pointer;display:flex;align-items:center;justify-content:center;gap:9px;font:600 15px/1.2 system-ui,sans-serif;box-shadow:0 4px 16px #0006}" +
      "button:focus-visible{outline:3px solid #fff;outline-offset:2px}" +
      ".note{position:fixed;" + side + ":20px;bottom:88px;z-index:2147483000;display:flex;align-items:flex-start;gap:4px;max-width:min(300px,calc(100vw - 40px));padding:4px;border-radius:" + (square ? "6px" : "14px") + ";background:#fff;color:#1f2328;box-shadow:0 6px 24px #0005;font:400 15px/1.45 system-ui,sans-serif}" +
      ".note[hidden]{display:none}.note button{border:0;background:none;color:inherit;font:inherit;cursor:pointer;text-align:start;padding:8px 10px}.note .x{padding:4px 9px;color:#59636e;font-size:18px;line-height:1}" +
      "iframe{position:fixed;" + side + ":20px;bottom:88px;z-index:2147483000;width:min(400px,calc(100vw - 40px));height:min(640px,calc(100dvh - 112px));border:1px solid #30363d;border-radius:" + (square ? "6px" : "12px") + ";background:" + (look.theme === "light" ? "#fff" : "#0d1117") + ";box-shadow:0 8px 32px #0008;display:none}" +
      "iframe.on{display:block}" +
      "@media(max-width:480px){iframe{inset:0;width:100vw;height:100dvh;border:0;border-radius:0}iframe.on~.main{display:none}}";
    frame.title = button.title = label || "Chat";
    button.setAttribute("aria-label", label || "Chat");
    var open = frame.classList.contains("on");
    button.innerHTML = open ? shut : talk;
    if (label && !open) {
      var text = document.createElement("span");
      text.textContent = label;
      button.append(text);
    }
  }

  var waiting = [];
  var ready = false;
  function tell(m) { if (ready) frame.contentWindow.postMessage(m, new URL(url, location.href).origin); else waiting.push(m); }
  function set(open) {
    // Nothing is loaded until the visitor asks for it.
    if (open && !frame.src) frame.src = url;
    frame.classList.toggle("on", open);
    button.setAttribute("aria-expanded", String(open));
    note.hidden = true;
    paint();
    if (open) frame.focus();
  }
  function isOpen() { return frame.classList.contains("on"); }
  button.onclick = function () { set(!isOpen()); };
  addEventListener("message", function (e) {
    if (e.source !== frame.contentWindow) return;
    if (e.data === "openbot:close") { set(false); button.focus(); }
    if (e.data === "openbot:ready") { ready = true; tell({ openbot: "vars", vars: vars }); waiting.splice(0).forEach(tell); }
  });

  /** One line beside the closed button, once per visit. */
  function invite() {
    var text = words(look.invite);
    var seen = "openbot-invited-" + (opt.bot || "site");
    try { if (sessionStorage.getItem(seen)) return; } catch (e) { return; }
    if (!text || isOpen()) return;
    try { sessionStorage.setItem(seen, "1"); } catch (e) { /* then it may come again */ }
    note.innerHTML = '<button type="button"></button><button type="button" class="x" aria-label="×">×</button>';
    note.firstChild.textContent = text;
    note.firstChild.onclick = function () { set(true); };
    note.lastChild.onclick = function () { note.hidden = true; };
    note.setAttribute("role", "status");
    note.hidden = false;
  }

  paint();
  root.append(style, frame, note, button);
  (document.body || document.documentElement).append(host);
  function dress(l) {
    look = l;
    paint();
    if (look.inviteAfter > 0) setTimeout(invite, look.inviteAfter * 1000);
  }
  if (opt.bot) {
    fetch(base + "api/v1/bots/" + encodeURIComponent(opt.bot) + "/button").then(function (r) { return r.ok ? r.json() : {}; }).then(dress, function () { /* the button works without it */ });
  } else dress(look);
  window.OpenBot = {
    open: function () { set(true); },
    close: function () { set(false); },
    toggle: function () { set(!isOpen()); },
    say: function (text) { set(true); tell({ openbot: "say", text: String(text) }); },
    vars: vars,
  };
  if (opt.open === "true") set(true);
})();
