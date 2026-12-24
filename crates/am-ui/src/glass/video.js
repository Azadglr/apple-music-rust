// Runs in the page of Apple Music that plays the videos: Apple's own player
// shows them, under the controls of the app.
(() => {
  if (window !== window.top || location.hostname !== "music.apple.com" || window.__watch) return;
  const words = __WORDS__;
  // Apple protects the videos in two ways. The page prefers Widevine, which a
  // PC may only use up to 480p; PlayReady, the one of Windows, checks the
  // screen itself and gets 1080p. Where it does not work the other one is left.
  // The listener can choose it too: it is the one that screen sharing shows.
  const CHOICE = "watch-quality", AGAIN = "watch-again", FAILED = "watch-failed";
  const kept = sessionStorage.getItem(AGAIN);
  sessionStorage.removeItem(AGAIN);
  const plain = localStorage.getItem(CHOICE) === "480" || !!sessionStorage.getItem(FAILED);
  const ask = navigator.requestMediaKeySystemAccess.bind(navigator);
  let ours = false;
  const prefer = plain ? Promise.resolve() :
    ask("com.microsoft.playready.recommendation", [{ initDataTypes: ["cenc"],
      videoCapabilities: [{ contentType: 'video/mp4;codecs="avc1.640028"' }] }])
      .then(() => { ours = true; }, () => {});
  navigator.requestMediaKeySystemAccess = async (name, wanted) => {
    await prefer;
    if (ours && name === "com.widevine.alpha") throw new DOMException("", "NotSupportedError");
    return ask(name, wanted);
  };
  const say = (kind, more) => window.ipc.postMessage(JSON.stringify({ kind, ...more }));
  const wait = (ms) => new Promise((done) => setTimeout(done, ms));
  const make = (tag, name, parent) => {
    const node = document.createElement(tag);
    if (name) node.className = name;
    if (parent) parent.appendChild(node);
    return node;
  };
  const icon = (path) =>
    `<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">${path}</svg>`;
  const icons = {
    play: icon('<path d="M7 4.6v14.8c0 .9 1 1.4 1.7.9l11-7.4c.7-.4.7-1.4 0-1.8l-11-7.4C8 3.2 7 3.7 7 4.6z"/>'),
    pause: icon('<rect x="6" y="4" width="4.200" height="16" rx="1.400"/><rect x="13.800" y="4" width="4.200" height="16" rx="1.400"/>'),
    sound: icon('<path d="M4 9.500v5c0 .6.4 1 1 1h2.800l4.300 3.600c.6.5 1.500.1 1.500-.7V5.600c0-.8-.9-1.200-1.500-.7L7.800 8.500H5c-.6 0-1 .4-1 1z"/><path d="M16.500 8.500a5 5 0 0 1 0 7M18.800 6a8.500 8.500 0 0 1 0 12" fill="none" stroke="currentColor" stroke-width="1.700" stroke-linecap="round"/>'),
    mute: icon('<path d="M4 9.500v5c0 .6.4 1 1 1h2.800l4.300 3.600c.6.5 1.500.1 1.500-.7V5.600c0-.8-.9-1.200-1.500-.7L7.800 8.500H5c-.6 0-1 .4-1 1z"/><path d="M17 9.500l5 5M22 9.500l-5 5" fill="none" stroke="currentColor" stroke-width="1.700" stroke-linecap="round"/>'),
    full: icon('<path d="M4 9V5.500C4 4.700 4.700 4 5.500 4H9M15 4h3.500c.8 0 1.500.7 1.500 1.500V9M20 15v3.500c0 .8-.7 1.500-1.500 1.500H15M9 20H5.500c-.8 0-1.500-.7-1.500-1.500V15" fill="none" stroke="currentColor" stroke-width="1.900" stroke-linecap="round"/>'),
  };
  const css = `
#watch{position:fixed;inset:0;background:#000;z-index:2147483647;overflow:hidden;color:#fff;
 font:500 13px "Segoe UI",system-ui,sans-serif;user-select:none;outline:0}
#watch.idle{cursor:none}
#watch .screen,#watch .screen>*{position:absolute;inset:0;width:100%;height:100%}
#watch video{width:100%;height:100%;object-fit:contain;background:#000}
#watch .wheel{position:absolute;left:50%;top:50%;width:38px;height:38px;margin:-19px;border-radius:50%;
 border:3px solid #ffffff2e;border-top-color:#fff;animation:watch-turn .9s linear infinite;opacity:0;transition:opacity .25s}
#watch.busy .wheel{opacity:1}
@keyframes watch-turn{to{transform:rotate(360deg)}}
#watch .bar{position:absolute;left:50%;bottom:26px;width:min(720px,calc(100% - 48px));transform:translateX(-50%);
 display:flex;align-items:center;gap:12px;padding:9px 16px;box-sizing:border-box;border-radius:999px;
 background:#1c1c1ea8;backdrop-filter:blur(28px) saturate(1.7);box-shadow:0 10px 34px #0007,inset 0 0 0 1px #ffffff1f;
 transition:opacity .3s,transform .3s}
#watch.idle .bar,#watch.new .bar{opacity:0;transform:translate(-50%,10px);pointer-events:none}
#watch button{all:unset;width:34px;height:34px;border-radius:50%;display:grid;place-items:center;cursor:pointer;flex:none}
#watch button:hover{background:#ffffff24}#watch button:focus-visible{box-shadow:0 0 0 2px #fff}
#watch svg{width:21px;height:21px}
#watch .time{font-variant-numeric:tabular-nums;opacity:.85;min-width:36px;text-align:center;flex:none}
#watch button.sharp{width:auto;padding:0 9px;border-radius:999px;height:26px;font-size:12px;font-weight:700}
#watch button.sharp:empty{display:none}
#watch .menu{position:absolute;right:16px;bottom:calc(100% + 10px);display:none;padding:6px;border-radius:18px;
 background:#1c1c1ee0;backdrop-filter:blur(28px) saturate(1.7);box-shadow:0 10px 34px #0007,inset 0 0 0 1px #ffffff1f}
#watch .menu.on{display:block}
#watch .menu button{display:flex;align-items:center;gap:10px;width:auto;height:36px;padding:0 14px 0 10px;border-radius:12px;white-space:nowrap}
#watch .menu button::before{content:"";width:14px;text-align:center}
#watch .menu button[aria-checked=true]::before{content:"✓"}
#watch input{appearance:none;height:18px;margin:0;background:none;cursor:pointer;flex:1;min-width:0;outline:0}
#watch input.level{flex:0 0 78px}
#watch input::-webkit-slider-runnable-track{height:5px;border-radius:5px;
 background:linear-gradient(90deg,#fff var(--at,0%),#ffffff3d var(--at,0%))}
#watch input::-webkit-slider-thumb{appearance:none;width:13px;height:13px;margin-top:-4px;border-radius:50%;background:#fff;box-shadow:0 1px 4px #0008}
#watch input:focus-visible::-webkit-slider-thumb{box-shadow:0 0 0 3px #ffffff66}
#watch .note{position:absolute;left:0;right:0;top:50%;transform:translateY(-50%);text-align:center;font-size:17px;padding:0 40px;display:none}
#watch.failed .note{display:block}#watch.failed .bar,#watch.failed .wheel{display:none}
@media (max-width:520px){#watch .level,#watch .mute{display:none}}`;

  let kit, player, screen, bar, note, toggle, mute, level, seek, now, end, sharp, menu, late, current;
  let asked = 0, dragging = false, resting = 0;
  const video = () => player.querySelector("video");
  const clock = (s) => {
    s = Math.max(0, Math.floor(s || 0));
    const h = Math.floor(s / 3600), m = Math.floor(s / 60) % 60;
    return (h ? h + ":" + String(m).padStart(2, "0") : m) + ":" + String(s % 60).padStart(2, "0");
  };
  const show = (input, part) => input.style.setProperty("--at", (part * 100).toFixed(2) + "%");
  const stir = () => {
    player.classList.remove("idle");
    clearTimeout(resting);
    resting = setTimeout(() => {
      const v = video();
      if (v && !v.paused && !dragging && !menu.classList.contains("on")) player.classList.add("idle");
    }, 2600);
  };
  const flip = () => {
    const v = video();
    if (!kit || !v) return;
    if (v.ended) kit.seekToTime(0).then(() => kit.play());
    else if (v.paused) kit.play();
    else kit.pause();
    stir();
  };
  const jump = (by) => {
    const v = video();
    if (v && v.duration) kit.seekToTime(Math.min(Math.max(v.currentTime + by, 0), v.duration - 0.5));
    stir();
  };
  const loud = (value) => {
    level.value = value;
    if (kit) kit.volume = Number(value);
    show(level, Number(value));
    mute.innerHTML = Number(value) > 0 ? icons.sound : icons.mute;
  };

  const build = () => {
    make("style", "", document.documentElement).textContent = css;
    player = make("div", "new busy", document.documentElement);
    player.id = "watch";
    player.tabIndex = -1;
    screen = make("div", "screen", player);
    make("div", "wheel", player);
    note = make("div", "note", player);
    bar = make("div", "bar", player);
    const button = (name, label, act) => {
      const node = make("button", "", bar);
      node.innerHTML = icons[name];
      node.setAttribute("aria-label", label);
      node.title = label;
      node.onclick = (event) => (event.stopPropagation(), act(), stir());
      return node;
    };
    toggle = button("play", words.play, flip);
    now = make("span", "time", bar);
    seek = make("input", "", bar);
    Object.assign(seek, { type: "range", min: 0, max: 1, step: 0.0001, value: 0, title: words.seek });
    seek.setAttribute("aria-label", words.seek);
    end = make("span", "time", bar);
    sharp = make("button", "sharp", bar);
    sharp.title = words.quality;
    menu = make("div", "menu", bar);
    menu.setAttribute("role", "menu");
    for (const [value, label] of [["", words.high], ["480", words.low]]) {
      const choice = make("button", "", menu);
      choice.textContent = label;
      choice.setAttribute("role", "menuitemradio");
      choice.setAttribute("aria-checked", String((value === "480") === plain));
      choice.onclick = (event) => {
        event.stopPropagation();
        menu.classList.remove("on");
        if ((value === "480") === plain) return;
        localStorage.setItem(CHOICE, value);
        sessionStorage.removeItem(FAILED);
        const v = video();
        again({ ...current, volume: Number(level.value), at: v ? v.currentTime : 0 });
      };
    }
    sharp.onclick = (event) => (event.stopPropagation(), menu.classList.toggle("on"), stir());
    let before = 1;
    mute = button("sound", words.mute, () => {
      const on = Number(level.value) > 0;
      if (on) before = level.value;
      loud(on ? 0 : before);
    });
    mute.classList.add("mute");
    level = make("input", "level", bar);
    Object.assign(level, { type: "range", min: 0, max: 1, step: 0.01, title: words.volume });
    level.setAttribute("aria-label", words.volume);
    level.oninput = () => loud(level.value);
    button("full", words.full, () => say("full"));
    seek.oninput = () => {
      const v = video();
      dragging = true;
      show(seek, seek.value);
      if (v) now.textContent = clock(seek.value * v.duration);
    };
    seek.onchange = async () => {
      const v = video();
      if (v && v.duration) await kit.seekToTime(Math.min(seek.value * v.duration, v.duration - 0.5));
      dragging = false;
      stir();
    };
    bar.onclick = (event) => event.stopPropagation();
    bar.ondblclick = (event) => event.stopPropagation();
    player.onclick = () => (menu.classList.contains("on") ? menu.classList.remove("on") : flip());
    player.ondblclick = () => say("full");
    player.onmousemove = stir;
    player.oncontextmenu = (event) => event.preventDefault();
    // The page under the player hears nothing.
    addEventListener("keydown", (event) => {
      event.stopImmediatePropagation();
      const keys = {
        Escape: () => say("escape"), " ": flip, k: flip, f: () => say("full"),
        ArrowLeft: () => jump(-10), ArrowRight: () => jump(10),
        ArrowUp: () => loud(Math.min(1, Number(level.value) + 0.05)),
        ArrowDown: () => loud(Math.max(0, Number(level.value) - 0.05)),
      };
      if (event.key === "Tab" || (event.key === " " && event.target.tagName === "BUTTON")) return stir();
      if (event.ctrlKey || event.altKey || event.metaKey) return event.preventDefault();
      event.preventDefault();
      const act = keys[event.key];
      if (act) act(), stir();
    }, true);
    setInterval(() => {
      const v = video();
      if (!v) return;
      const busy = !v.ended && (v.seeking || v.readyState < 3);
      player.classList.toggle("busy", busy);
      if (v.currentTime > 0) {
        player.classList.remove("new");
        clearTimeout(late);
      }
      // Wide films have fewer lines than their name says: the width tells.
      const lines = Math.max(v.videoWidth * 9 / 16, v.videoHeight);
      const size = [2160, 1440, 1080, 720, 576, 480, 360, 240].find((n) => lines >= n * 0.94);
      const named = size ? size + "p" : "";
      if (sharp.textContent !== named) sharp.textContent = named;
      const name = v.paused ? "play" : "pause";
      if (toggle.dataset.on !== name) {
        toggle.dataset.on = name;
        toggle.innerHTML = icons[name];
        toggle.title = words[name];
        toggle.setAttribute("aria-label", words[name]);
        stir();
      }
      if (!dragging && v.duration > 0) {
        seek.value = v.currentTime / v.duration;
        show(seek, seek.value);
        now.textContent = clock(v.currentTime);
        end.textContent = clock(v.duration);
      }
    }, 200);
  };

  const fail = (text, why) => {
    player.classList.remove("busy");
    player.classList.add("failed");
    note.textContent = text;
    say("failed", { why: String(why).slice(0, 200) });
  };

  const ready = async () => {
    for (let tries = 0; tries < 200 && !kit; tries++) {
      try { kit = window.MusicKit && window.MusicKit.getInstance(); } catch {}
      if (!kit) await wait(100);
    }
    if (!kit) throw new Error("the player did not load");
    if (!Object.hasOwn(kit, "videoContainerElement")) {
      kit.videoContainerElement = screen;
      // The page would take the picture back into its own player.
      Object.defineProperty(kit, "videoContainerElement", { get: () => screen, set: () => {}, configurable: true });
    }
    return kit;
  };

  // The protection is chosen when the page loads.
  const again = (wanted) => {
    asked++;
    sessionStorage.setItem(AGAIN, JSON.stringify(wanted));
    location.reload();
  };
  // Starts again with the other protection, once.
  const spare = (wanted) => {
    if (!ours) return false;
    say("spare");
    sessionStorage.setItem(FAILED, "1");
    again(wanted);
    return true;
  };

  const open = async (wanted) => {
    const { id, post, volume, at } = wanted;
    current = { id, post, volume };
    const turn = ++asked;
    clearTimeout(late);
    player.className = "new busy";
    player.focus();
    try {
      await ready();
      if (turn !== asked) return;
      await kit.stop().catch(() => {});
      // The page offers previews to who has not signed in on it; this listener
      // has, through the app, and Apple says whether the subscription is there.
      const subscribed = kit.isAuthorized && (await Promise.resolve(kit.hasMusicSubscription()).catch(() => false));
      kit.previewOnly = !subscribed;
      await kit.setQueue({ [post ? "uploadedVideo" : "musicVideo"]: id });
      if (turn !== asked) return;
      const item = kit.queue.items[0];
      const about = (item && item.attributes) || {};
      say("named", { title: about.name || "", artist: about.artistName || "" });
      loud(volume);
      late = setTimeout(() => turn === asked && spare(wanted), 30000);
      await kit.play();
      if (turn !== asked) return kit.stop();
      if (at > 1) await kit.seekToTime(at);
      say("playing", { whole: subscribed });
      setTimeout(() => {
        const v = video();
        if (turn !== asked || !v) return;
        const seen = v.getVideoPlaybackQuality();
        say("picture", { size: v.videoWidth + "x" + v.videoHeight, shown: seen.totalVideoFrames - seen.droppedVideoFrames, dropped: seen.droppedVideoFrames });
      }, 14000);
      stir();
    } catch (error) {
      clearTimeout(late);
      if (turn === asked && !spare(wanted)) fail(words.failed, error);
    }
  };

  window.__watch = {
    open, flip,
    close: () => {
      asked++;
      clearTimeout(late);
      if (kit) kit.stop().catch(() => {});
      player.className = "new busy";
    },
  };
  const start = () => {
    build();
    open(kept ? JSON.parse(kept) : __FIRST__);
  };
  if (document.documentElement) start();
  else new MutationObserver((_, seen) => { if (document.documentElement) { seen.disconnect(); start(); } })
    .observe(document, { childList: true });
})();
