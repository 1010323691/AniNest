// Browser regression against the same production bundle as the deployed player.
// All media, catalog and lease responses come from the loopback fixture.
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
const root = () => document.querySelector('[role=dialog][data-layout]');
const video = () => root()?.querySelector("video");
const buttons = (el = document) => [...el.querySelectorAll("button")];
const byText = (pattern, el = document) => buttons(el).find(b => !b.disabled && pattern.test(b.textContent));
const post = (path, body) => fetch("/fixture/" + path, { method: "POST", body: JSON.stringify(body) });
const state = () => fetch("/fixture/state").then(r => r.json());
const passed = [];
let step;
async function wait(label, fn, ms = 12000) {
  step = label;
  for (let i = 0; i < ms / 75; i++) {
    const value = await fn();
    if (value) return value;
    await delay(75);
  }
  throw Error(label);
}
async function click(label, query) {
  (await wait(label, query)).click();
}
function assert(value, message) {
  if (!value) throw Error(message);
}
async function change() {
  const stage = video().parentElement;
  stage.dispatchEvent(new PointerEvent("pointermove", { bubbles: true }));
  await click("open source picker", () => byText(/^Change source$/, root()));
}
async function candidate() {
  await click("choose source", () => byText(/Fixture Source/));
}
// 在触屏设备上用带音轨的样片打开 /?hold=1#/library/item?title=Fixture。
// 帧间隔只作诊断，不以模拟器的调度延迟作为通过条件。
async function checkHold() {
  const v = video();
  v.currentTime = 7;
  await v.play();
  await wait("settle before rate test", () => !v.seeking && v.currentTime > 8 && v.currentTime < 12);
  const layer = root().querySelector("[data-player-stage] .touch-none.select-none");
  const ios = /iPhone|iPad|iPod/.test(navigator.userAgent) || (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1);
  const normal = v.playbackRate;
  assert(ios ? normal > 1 && normal < 1.00001 : normal === 1, "initial playback rate");
  assert(v.defaultPlaybackRate === normal, "rate after source reload");
  const send = type => layer.dispatchEvent(new PointerEvent(type, {
    bubbles: true, pointerId: 77, pointerType: "touch", isPrimary: true, clientX: 140, clientY: 120,
  }));
  // 合成事件没有浏览器的活动指针。
  layer.setPointerCapture = () => {};
  let last, gap = 0, frame;
  const measure = now => {
    if (last) gap = Math.max(gap, now - last);
    last = now;
    frame = v.requestVideoFrameCallback(measure);
  };
  frame = v.requestVideoFrameCallback(measure);
  try {
    for (const [rate, end] of [[normal, "pointerup"], [normal, "pointercancel"], [1.5, "pointerup"]]) {
      if (v.playbackRate !== rate) v.playbackRate = rate;
      await delay(700);
      const start = v.currentTime;
      gap = 0;
      send("pointerdown");
      await wait("hold at 2x", () => v.playbackRate === 2);
      await delay(800);
      const enter = gap;
      gap = 0;
      send(end);
      await wait("restore original speed", () => v.playbackRate === rate);
      await delay(800);
      assert(!v.paused && !v.seeking && v.currentTime > start, "playback continued");
      passed.push({ rate, end, maxFrameGapMs: [Math.round(enter), Math.round(gap)] });
    }
  } finally {
    v.pause();
    v.cancelVideoFrameCallback(frame);
    delete layer.setPointerCapture;
    v.playbackRate = normal;
  }
}

// /?seek=1#/library/item?title=Fixture，使用带音轨、索引前置、至少 30 秒且大于 8 MiB 的 MP4。
async function checkOnlineSeek() {
  await post("mode", {mode:"slowRange"});
  await click("select episode 2", () => buttons(root()).find(b => b.title?.includes("Fixture EP2") || b.textContent.includes("Fixture EP2")));
  await candidate();
  await wait("start online stream", () => video()?.src.includes("/api/stream/") && video().currentTime > 0.1 && !video().paused);
  const v = video();
  const slider = root().querySelector('[data-player-stage] [role=slider]');
  const drag = ratio => {
    const rect = slider.getBoundingClientRect();
    const point = { bubbles:true, pointerId:77, isPrimary:true, clientX:rect.left + rect.width*ratio, clientY:rect.top + rect.height/2 };
    slider.setPointerCapture = () => {};
    slider.dispatchEvent(new PointerEvent("pointerdown", point));
    slider.dispatchEvent(new PointerEvent("pointerup", point));
    delete slider.setPointerCapture;
  };
  let lastFrame = -1;
  const frame = (_, meta) => {
    lastFrame = meta.mediaTime;
    if (v.isConnected) v.requestVideoFrameCallback(frame);
  };
  v.requestVideoFrameCallback(frame);
  drag(0.8);
  await wait("pause clock on cold seek", () => v.seeking && v.paused, 2000);
  drag(0.55);
  await delay(250);
  assert(v.paused || (!v.seeking && Math.abs(v.currentTime - 0.55 * v.duration) < 0.5), "clock restarted on stale seek");
  await wait("resume at last target", () => !v.paused && !v.seeking && lastFrame >= v.duration*0.55);
  assert(Math.abs(lastFrame - v.currentTime) < 0.3 && lastFrame < v.duration*0.6, "frame out of sync after seek");
  v.pause();
  drag(0.25);
  await wait("paused target frame", () => !v.seeking && Math.abs(v.currentTime - v.duration*0.25) < 0.2);
  await delay(600);
  assert(v.paused, "paused seek resumed");
  passed.push("delayed ranges, latest seek frame and paused seek");
  await post("mode", {mode:"ok"});

  // 模拟音频时钟前进但合成器没有交付视频帧。应只尝试一次对齐，随后停播提示重试。
  await v.play();
  const seeks = [];
  const count = () => seeks.push(v.currentTime);
  v.addEventListener("seeking", count);
  v.requestVideoFrameCallback = () => 0;
  try {
    drag(0.4);
    await wait("stop when video frames never arrive", () => v.paused && root().querySelector('[role=alert]'));
    await delay(350);
    assert(seeks.length === 3 && seeks.every(t => Math.abs(t - v.currentTime) < 0.1), `bounded seek recovery ${seeks} at ${v.currentTime}`);
    passed.push("missing video frame stops audio after one retry");
  } finally {
    delete v.requestVideoFrameCallback;
    v.removeEventListener("seeking", count);
  }
}

// 弹幕：打开 /?danmaku=1#/library/item?title=Fixture（桌面浏览器；触屏另测全屏与锁竖屏旋转）。
const layer = () => root()?.querySelector("[data-danmaku-layer]");
// 每条弹幕是层里的一张小画布，由合成器移动：看画面范围内有几条画了字、各在哪
function sprites(el) {
  const box = el.getBoundingClientRect();
  return [...el.children].filter(c => {
    const r = c.getBoundingClientRect();
    return getComputedStyle(c).visibility !== "hidden" && r.right > box.left && r.left < box.right && r.bottom > box.top && r.top < box.bottom;
  });
}
function inked(el) {
  return sprites(el).filter(c => {
    const data = c.getContext("2d").getImageData(0, 0, c.width, c.height).data;
    for (let i = 3; i < data.length; i += 4) if (data[i]) return true;
    return false;
  }).length;
}
const snapshot = el => sprites(el).map(c => { const r = c.getBoundingClientRect(); return `${r.left.toFixed(2)},${r.top.toFixed(2)}`; }).sort().join(" ");
// 弹幕输入框在工具栏正中（网页全屏旋转后沿长边比较）
function centered(what) {
  const slot = root().querySelector("[data-danmaku-slot]");
  assert(slot, `${what}: danmaku input exists`);
  const a = slot.getBoundingClientRect(), b = slot.parentElement.getBoundingClientRect(), rotated = root().hasAttribute("data-rotated");
  const [size, off] = rotated ? [a.height, a.top + a.height / 2 - b.top - b.height / 2] : [a.width, a.left + a.width / 2 - b.left - b.width / 2];
  assert(Math.abs(off) <= 1 && size >= 120, `${what}: danmaku input centered (off ${off}, size ${size})`);
}
// 「跳过片头」浮在工具栏上方，不压进度条、全屏按钮和弹幕输入框
async function skipClear(what, stage, others) {
  const v = video(), at = v.currentTime;
  v.pause();
  v.currentTime = 1.5;
  const skip = await wait(`${what}: skip button`, () => byText(/^Skip (intro|opening|OP)/i, root()));
  stage.dispatchEvent(new PointerEvent(what === "tablet" ? "pointerdown" : "pointermove", { bubbles: true }));
  await delay(400);
  const a = skip.getBoundingClientRect();
  for (const [name, el] of Object.entries(others())) {
    assert(el, `${what}: ${name} exists`);
    const b = el.getBoundingClientRect();
    assert(a.bottom <= b.top || a.top >= b.bottom || a.right <= b.left || a.left >= b.right, `${what}: skip button clear of ${name} (${a.top}-${a.bottom} vs ${b.top}-${b.bottom})`);
  }
  v.currentTime = at;
  await wait(`${what}: skip button gone`, () => !skip.isConnected);
}
async function checkDanmaku() {
  const v = video();
  let canvas = await wait("danmaku layer", layer);
  const stage = root().querySelector("[data-player-stage]");
  const sameBox = () => {
    const a = canvas.getBoundingClientRect(), b = stage.getBoundingClientRect();
    return Math.abs(a.width - b.width) < 1 && Math.abs(a.height - b.height) < 1 && Math.abs(a.left - b.left) < 1 && Math.abs(a.top - b.top) < 1;
  };
  assert(sameBox(), "layer covers the stage");
  assert(getComputedStyle(canvas).pointerEvents === "none", "layer ignores pointer");
  const r = stage.getBoundingClientRect();
  assert(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2) !== canvas, "gestures and clicks pass through");
  // 触屏调亮度会给视频加 filter，视频自成层叠上下文后仍要在弹幕下面。命中测试的顺序与绘制顺序一致
  const above = () => {
    canvas.style.pointerEvents = "auto";
    const hits = document.elementsFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    canvas.style.pointerEvents = "";
    const video = hits.indexOf(v), danmaku = hits.findIndex(el => canvas.contains(el));
    return danmaku >= 0 && video > danmaku;
  };
  const filter = v.style.filter;
  for (const value of ["", "brightness(0.8)"]) {
    v.style.filter = value;
    assert(above(), `comments stay above the picture (${value || "no filter"})`);
  }
  v.style.filter = filter;
  passed.push("danmaku stays above the picture after a brightness change");
  v.currentTime = 10;
  await v.play();
  await wait("comments drawn", () => !v.seeking && inked(canvas) > 3);
  const moving = snapshot(canvas);
  await delay(300);
  assert(snapshot(canvas) !== moving, "comments move while playing");
  // playbackRate 不是 1 时 WebKit 把动画退回主线程，弹幕会随界面忙碌一起卡
  const smooth = () => canvas.getAnimations({ subtree: true }).every(a => a.playbackRate === 1);
  assert(smooth(), "comments stay on the compositor");
  const pace = async () => {
    const at = () => new Map(sprites(canvas).map(c => [c, new DOMMatrixReadOnly(getComputedStyle(c).transform).m41]));
    // 动画位置按帧更新，等到新的一帧再读，免得绘制停顿时两次读到同一帧
    const frame = () => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
    await frame();
    const a = at(), t = v.currentTime;
    await delay(600);
    await frame();
    const b = at(), dt = v.currentTime - t;
    const speeds = [...a].filter(([c]) => b.has(c) && b.get(c) !== a.get(c)).map(([c, x]) => (x - b.get(c)) / dt);
    return speeds.sort((x, y) => x - y)[speeds.length >> 1];
  };
  const normal = await pace();
  v.playbackRate = 2;
  await delay(300);
  const fast = await pace();
  assert(Math.abs(fast / normal - 1) < 0.2, `comments follow the playback rate (${normal} / ${fast} px per media second)`);
  assert(smooth(), "comments stay on the compositor at 2x");
  v.playbackRate = 1;
  passed.push("danmaku layer draws and moves while playing");
  v.pause();
  await delay(200);
  const still = snapshot(canvas);
  await delay(400);
  assert(snapshot(canvas) === still, "comments stop when paused");
  await v.play();
  const resumed = await pace();
  assert(Math.abs(resumed / normal - 1) < 0.2, `comments move again after resuming (${normal} / ${resumed})`);
  v.pause();
  passed.push("danmaku freezes on pause and moves again on play");
  v.currentTime = 42;
  await wait("empty after seek", () => !v.seeking && inked(canvas) === 0);
  v.currentTime = 12;
  await wait("redrawn after seek back", () => !v.seeking && inked(canvas) > 3);
  passed.push("danmaku follows seeks without replay");
  const touch = matchMedia("(hover: none) and (pointer: coarse)").matches;
  if (touch) {
    if (root().querySelector("[data-video-info]")) {
      // 手机竖屏：视频下方有「发弹幕」入口和开关
      await wait("portrait compose entry", () => byText(/^Add a comment$/, root()));
      const portraitToggle = root().querySelector('[data-video-info] [aria-label="Show danmaku"][aria-pressed]');
      assert(portraitToggle, "portrait danmaku toggle");
      portraitToggle.click();
      await wait("portrait toggle hides layer", () => !layer());
      portraitToggle.click();
      canvas = await wait("portrait toggle restores layer", layer);
    } else {
      // 平板未全屏：入口在工具栏里，居中
      const entry = (await wait("tablet compose entry", () => byText(/^Say something about this moment$/, root()))).getBoundingClientRect(), box = stage.getBoundingClientRect();
      assert(Math.abs(entry.left + entry.width / 2 - box.left - box.width / 2) <= 1, "tablet compose entry centered");
      await skipClear("tablet", stage, () => ({ seek: root().querySelector('[aria-label="Seek"]'), fullscreen: root().querySelector('[aria-label="Full screen"]') }));
      passed.push("tablet compose entry in the toolbar before fullscreen");
    }
    // 触屏竖屏：拒绝 DOM 全屏后改为网页全屏，整个播放页旋转成横屏，弹幕层随舞台一起转
    const slot = root().querySelector("[data-video-slot]");
    slot.requestFullscreen = async () => { throw new TypeError("fullscreen denied"); };
    stage.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
    await click("enter touch fullscreen", () => root().querySelector('[aria-label="Full screen"]'));
    await wait("rotated web fullscreen", () => root().dataset.layout === "immersive");
    await delay(400);
    await wait("layer follows rotated stage", () => sameBox() && inked(canvas) > 3);
    const box = canvas.getBoundingClientRect();
    passed.push({ danmakuFullscreen: root().hasAttribute("data-rotated") ? "rotated" : "landscape", layer: [Math.round(box.width), Math.round(box.height)] });
    stage.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
    await click("open danmaku panel", () => root().querySelector('[aria-label="Danmaku settings"]'));
    const area = await wait("area slider", () => root().querySelector('input[type=range][aria-label="Display area"]'));
    const setRange = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
    setRange.call(area, "0");
    area.dispatchEvent(new Event("input", { bubbles: true }));
    await wait("area saved", () => JSON.parse(localStorage.getItem("aninest.danmaku") || "{}").area === 0.25);
    setRange.call(area, "2");
    area.dispatchEvent(new Event("input", { bubbles: true }));
    await wait("area restored", () => JSON.parse(localStorage.getItem("aninest.danmaku") || "{}").area === 0.75);
    passed.push("touch danmaku settings slider");
    root().querySelector('[role=dialog] [aria-label="Close"]')?.click();
    stage.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
    const barToggle = await wait("bar toggle", () => root().querySelector('[aria-label="Show danmaku"][aria-pressed]'));
    barToggle.click();
    await wait("layer removed when off", () => !layer());
    barToggle.click();
    await wait("layer back when on", layer);
    passed.push("touch bar toggle hides and restores the layer");
    centered("touch fullscreen");
    // 横屏底栏的输入胶囊打开输入条：按设备真实方向显示，不随网页全屏旋转
    await v.play();
    stage.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
    await click("open composer", () => byText(/^Say something about this moment$/, root()));
    const composer = await wait("composer", () => document.querySelector("[data-danmaku-composer]"));
    const cb = composer.getBoundingClientRect();
    assert(!root().contains(composer) && Math.abs(cb.width - innerWidth) < 1 && Math.abs(cb.height - innerHeight) < 1, "composer is upright");
    await wait("composer pauses playback", () => v.paused);
    const field = composer.querySelector('input[aria-label="Send a comment"]');
    assert(document.activeElement === field, "composer focuses the input");
    composer.querySelector('[aria-label="Comment style"]').click();
    await click("top mode", () => byText(/^Top$/, composer));
    await click("red color", () => composer.querySelector('[aria-label="#e33232"]'));
    const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
    setValue.call(field, "touch own comment");
    field.dispatchEvent(new Event("input", { bubbles: true }));
    field.form.requestSubmit();
    await wait("touch comment saved", async () => (await state()).sent.some(c => c.text === "touch own comment" && c.mode === 5 && c.color === 0xe33232));
    await wait("composer closed", () => !document.querySelector("[data-danmaku-composer]"));
    await wait("playback resumes after sending", () => !v.paused);
    passed.push("touch composer pauses, sends styled comment and resumes");
    delete slot.requestFullscreen;
    return;
  }
  centered("page layout");
  // 播放区变窄，输入框单独占一行
  const box = root().querySelector("[data-video-slot]"), row = () => root().querySelector("[data-danmaku-slot]");
  box.style.width = "560px";
  await wait("danmaku input on its own row", () => row()?.dataset.danmakuSlot === "stacked");
  centered("stacked");
  await skipClear("stacked", stage, () => ({ seek: root().querySelector('[aria-label="Seek"]'), input: row() }));
  box.style.width = "";
  await delay(100);
  centered("page layout restored");
  passed.push("skip button stays above the stacked danmaku input");
  const webFull = root().querySelector('[aria-label="Fill window"]');
  if (webFull) {
    webFull.click();
    await wait("web fullscreen layout", () => root().dataset.layout === "immersive");
    await wait("layer resized with stage", () => sameBox() && canvas.clientWidth >= innerWidth - 2);
    assert(inked(canvas) > 3, "comments redrawn after resize");
    centered("web fullscreen");
    root().querySelector('[aria-label="Exit fill window"]').click();
    await wait("leave web fullscreen", () => root().dataset.layout !== "immersive");
    passed.push("danmaku layer follows web fullscreen");
  }
  const input = root().querySelector('input[aria-label="Send a comment"]');
  if (input) {
    stage.dispatchEvent(new PointerEvent("pointermove", { bubbles: true }));
    const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
    setValue.call(input, "fixture own comment");
    input.dispatchEvent(new Event("input", { bubbles: true }));
    input.form.requestSubmit();
    await wait("comment saved", async () => (await state()).sent.some(c => c.text === "fixture own comment" && c.episodeKey === "ep:1"));
    await wait("input cleared", () => input.value === "");
    passed.push("own comment is sent from the control bar");
    // 接入云服务、未登录：提示去设置页登录，期间暂停；取消后恢复播放（ADR 0012）
    await post("mode", {mode:"danmakuLogin"});
    if (v.paused) await v.play();
    setValue.call(input, "needs login");
    input.dispatchEvent(new Event("input", { bubbles: true }));
    input.form.requestSubmit();
    const prompt = await wait("login prompt", () => document.querySelector("[data-danmaku-login]"));
    assert(v.paused, "paused while asking to sign in");
    assert(/Sign in/.test(prompt.textContent), "prompt offers sign in");
    await click("dismiss login prompt", () => byText(/^Cancel$/, prompt));
    await wait("prompt closed and playback resumed", () => !document.querySelector("[data-danmaku-login]") && !v.paused);
    passed.push("signed-out comment asks to sign in and resumes");
    // 未登录：弹幕设置里提示登录后才能看到别人的弹幕
    await wait("signed-out hint in danmaku settings", () => root().querySelector("[data-danmaku-guest]"));
    await post("mode", {mode:"danmaku"});
    passed.push("danmaku settings explain that watching needs sign in");
  }
  await wait("danmaku menu", () => byText(/^Danmaku$/, root()));
  const show = await wait("show switch", () => root().querySelector('[role=switch][aria-label="Show danmaku"]'));
  show.click();
  await wait("layer removed when off", () => !layer());
  show.click();
  await wait("layer back when on", layer);
  passed.push("danmaku switch hides and restores the layer");
}
async function run() {
  const themeColor = () => document.querySelector('meta[name="theme-color"]').content;
  const statusStyle = () => document.querySelector('meta[name="apple-mobile-web-app-status-bar-style"]').content;
  const checkBlack = () => {
    assert(themeColor() === "#000000" && statusStyle() === "black", "playback status bar");
    assert(getComputedStyle(document.documentElement).backgroundColor === "rgb(0, 0, 0)", "playback background");
  };
  // 从主屏幕打开 /?picker=1#/anime/7。先从浅色详情页选源，不能从已有播放器换集代替。
  if (new URLSearchParams(location.search).has("picker")) {
    assert(navigator.standalone && matchMedia("(max-width: 767.98px)").matches, "iPhone standalone");
    const select = async () => {
      await click("episode on detail", () => byText(/Fixture EP2/));
      await wait("picker on detail", () => document.querySelector("[data-source-picker]"));
      assert(!root(), "no player before selection");
      assert(themeColor() === "#ffffff" && statusStyle() === "default" &&
        !document.documentElement.hasAttribute("data-player-black"), "picker keeps the light theme");
      const overlay = document.querySelector("[data-source-overlay]");
      assert(overlay?.classList.contains("bg-black/50"), "picker keeps its scrim");
    };
    await select();
    await click("cancel picker", () => byText(/^Cancel$/));
    await wait("cancel restores theme", () => !document.querySelector("[data-source-picker]") &&
      themeColor() === "#ffffff" && statusStyle() === "default" && !history.state?.aninestPicker);
    await select();
    await candidate();
    await wait("source opens player", () => video()?.readyState >= 2 && !document.querySelector("[data-source-picker]"));
    checkBlack();
    await click("enter fullscreen", () => root().querySelector('[aria-label="Full screen"]'));
    await wait("immersive layout", () => root().dataset.layout === "immersive");
    checkBlack();
    passed.push("standalone picker, cancellation, first playback and fullscreen");
    return;
  }
  const danmakuMode = new URLSearchParams(location.search).has("danmaku");
  if (danmakuMode) await post("mode", {mode:"danmaku"});
  await click("open library file", () => byText(/(?:Play|Resume).*?(?:1|episode)/i));
  await wait("decode library file", () => video()?.readyState >= 2 && video().currentTime >= 5);
  if (new URLSearchParams(location.search).has("hold")) return checkHold();
  if (danmakuMode) {
    try {
      await checkDanmaku();
    } finally {
      await post("mode", {mode:"ok"});
    }
    return;
  }
  if (new URLSearchParams(location.search).has("seek")) {
    try {
      await checkOnlineSeek();
    } finally {
      window.dispatchEvent(new PageTransitionEvent("pagehide", {persisted:false}));
      await post("mode", {mode:"ok"});
    }
    return;
  }
  const page = root();
  if (matchMedia("(max-width: 767.98px)").matches) checkBlack();
  const wide = matchMedia("(min-width: 1024px)").matches;
  const thinBar = () => root().querySelector('[data-player-stage] [class~="h-0.5"][class~="bg-white/20"]');
  const checkSeek = () => assert(!thinBar() && root().querySelector('[data-player-stage] [role=slider]'), "progress only in controls");
  checkSeek();
  const touch = matchMedia("(hover: none) and (pointer: coarse)").matches;
  // 触屏浏览器打开 /?fullscreen=1#/library/item?title=Fixture，模拟权限拒绝和页面缓存恢复。
  if (new URLSearchParams(location.search).has("fullscreen")) {
    assert(touch && page.dataset.layout === "page", "start in touch page layout");
    const slot = root().querySelector("[data-video-slot]");
    let requests = 0;
    slot.requestFullscreen = async () => {
      requests++;
      throw new TypeError("fullscreen denied");
    };
    const enter = async () => {
      await click("enter web fullscreen", () => root().querySelector('[aria-label="Full screen"]'));
      await wait("web fallback", () => root().dataset.layout === "immersive" && history.state?.aninestPlayerFull);
      checkBlack();
    };
    await enter();
    if (document.fullscreenEnabled) assert(requests === 1, "native fullscreen attempted");
    await click("exit fallback", () => root().querySelector('[aria-label="Exit fullscreen"]'));
    await wait("exit without retry", () => root().dataset.layout === "page" && history.state?.aninestPlayer);
    await enter();
    window.dispatchEvent(new KeyboardEvent("keydown", {key:"Escape"}));
    await wait("escape unwinds fullscreen", () => root().dataset.layout === "page" && history.state?.aninestPlayer);
    history.back();
    await wait("single back closes player", () => !root());
    passed.push("fullscreen fallback, exit and escape history");
    const reopen = async () => {
      await click("reopen player", () => byText(/(?:Play|Resume).*?(?:1|episode)/i));
      await wait("reopened inline", () => video()?.readyState >= 2 && root().dataset.layout === "page");
    };
    await reopen();
    root().querySelector("[data-video-slot]").requestFullscreen = slot.requestFullscreen;
    await enter();
    window.dispatchEvent(new PageTransitionEvent("pagehide", {persisted:true}));
    await wait("page hidden", () => !root());
    window.dispatchEvent(new PageTransitionEvent("pageshow", {persisted:true}));
    await reopen();
    passed.push("fullscreen reset after interruption");
    return;
  }
  if (touch && !document.fullscreenEnabled && page.dataset.layout !== "immersive") {
    const initialLayout = page.dataset.layout;
    await click("touch web fullscreen", () => root().querySelector('[aria-label="Full screen"]'));
    await wait("touch immersive", () => root().dataset.layout === "immersive");
    checkBlack();
    checkSeek();
    const stage = root().querySelector("[data-player-stage]").getBoundingClientRect();
    const screenHeight = innerWidth > innerHeight ? Math.min(screen.width, screen.height) : Math.max(screen.width, screen.height);
    const screenWidth = innerWidth > innerHeight ? Math.max(screen.width, screen.height) : Math.min(screen.width, screen.height);
    const apple = !/Android/i.test(navigator.userAgent) && (navigator.standalone ||
      (CSS.supports("-webkit-touch-callout", "none") && matchMedia("(display-mode: standalone)").matches));
    const gap = screenHeight - innerHeight;
    const status = apple && Math.abs(screenWidth - innerWidth) <= 1 && gap > 0 && gap <= 80 ? gap : 0;
    assert(Math.abs(stage.top + status - (innerHeight - stage.bottom)) <= 1, "center on physical screen");
    await click("leave touch fullscreen", () => root().querySelector('[aria-label="Exit fullscreen"]'));
    await wait("restore touch layout", () => root().dataset.layout === initialLayout);
    checkSeek();
    passed.push("touch fullscreen centering and progress");
    if (wide) return; // 宽屏触控没有下方桌面测试使用的剧场模式按钮。
  }
  if (wide) {
    await click("theater", () => root().querySelector('[aria-label="Theater mode"]'));
    await wait("theater layout", () => root().dataset.layout === "theater");
  }
  if (wide) {
    await click("web fullscreen", () => root().querySelector('[aria-label="Fill window"]'));
    await wait("immersive", () => root().dataset.layout === "immersive");
    checkBlack();
    checkSeek();
    window.dispatchEvent(new KeyboardEvent("keydown", {key:"Escape"}));
    await wait("restore theater", () => root().dataset.layout === "theater");
    checkSeek();
  }
  passed.push("library playback and standard layout");
  await post("mode", {mode:"slowLookup"});
  const episodeButton = n => buttons(root()).find(b => b.title?.includes("Fixture EP"+n) || b.textContent.includes("Fixture EP"+n));
  await click("request episode 2", () => episodeButton(2));
  await wait("lookup status before results", () => document.querySelector('[role=dialog]:not([data-layout]) [role=status]')?.textContent.includes("Checking your library"));
  assert(document.body.getAttribute("style")?.includes("pointer-events: none"), "modal should block background input");
  await click("cancel lookup", () => byText(/^Cancel$/));
  await click("supersede with episode 3", () => episodeButton(3));
  await wait("third episode picker", () => document.querySelector('[role=dialog]:not([data-layout])')?.textContent.includes("Fixture EP3"));
  const picker = () => document.querySelector('[role=dialog]:not([data-layout])');
  const firstGroup = () => picker()?.querySelector("li button");
  await wait("initial candidate order", () => firstGroup()?.textContent === "Other Source");
  firstGroup().focus();
  firstGroup().closest("ul").parentElement.dispatchEvent(new Event("scroll"));
  await wait("first ranking after focus and scroll", () => firstGroup()?.textContent === "Fixture Source");
  assert(picker().textContent.includes("Site A / Site B"), "missing source details");
  assert(!picker().querySelector("li .lucide-play"), "redundant play icon");
  const moving = () => [...picker().querySelectorAll("li")].some(row => row.getAnimations().length);
  if (!matchMedia("(prefers-reduced-motion: reduce)").matches) await wait("live position transition", moving);
  const pressedSource = firstGroup();
  pressedSource.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
  await wait("new live samples", () => picker()?.textContent.includes("16/24 s"));
  assert(firstGroup() === pressedSource, "rank changed under pressed pointer");
  pressedSource.dispatchEvent(new PointerEvent("pointerup", { bubbles: true }));
  await wait("ranking changes during the same test", () => firstGroup()?.textContent === "Other Source");
  assert(picker().textContent.includes("16/24 s"), "rank updated only on completion");
  await wait("final ranking", () => picker()?.textContent.includes("Average speeds"));
  assert(picker().textContent.includes("Has ep. 1–3"), "group episode range chip");
  const row = firstGroup().closest("li");
  const originalWidth = row.style.width;
  if (row.offsetWidth >= 450) {
    // A compact entry has room for both the result and the site below 480px.
    row.style.width = "450px";
    assert(row.offsetHeight <= 68 && row.scrollWidth <= row.clientWidth, "short source should fit in two lines");
    row.style.width = originalWidth;
  }
  passed.push("live ranking, row transitions and stable pointer selection");
  assert(document.querySelector('[role=dialog]:not([data-layout])')?.textContent.includes("Fixture EP3"), "stale episode lookup won");
  await click("cancel episode 3", () => byText(/^Cancel$/));
  await post("mode", {mode:"ok"});
  passed.push("out-of-order episode lookup");
  await click("select episode 2", () => buttons(root()).find(b => b.title?.includes("Fixture EP2") || b.textContent.includes("Fixture EP2")));
  await candidate();
  await wait("decode online video", () => video()?.src.includes("/api/stream/") && video().currentTime > 0.1);
  assert(root() === page && (!wide || page.dataset.layout === "theater"), "page remounted on source switch");
  const original = video();
  await original.play();
  const originalId = original.src.split("/")[5];
  original.currentTime = 13;
  await wait("seek", () => !original.seeking && original.currentTime >= 13);
  await change();
  await click("cancel", () => byText(/^Cancel$/));
  await wait("resume original", () => video() === original && !original.paused);
  assert(!(await state()).released.includes(originalId), "cancel released original");
  passed.push("switch to online, seek and cancel with original session");
  await change();
  await post("mode", {mode:"late"});
  await candidate();
  await click("cancel pending request", () => byText(/^Cancel$/));
  await wait("release late response", async () => (await state()).released.some(id => +id > +originalId));
  assert(video() === original, "late response replaced original");
  passed.push("late selection canceled and unused lease released");
  await change();
  await post("mode", {mode:"full"});
  await candidate();
  await delay(250);
  await click("cancel capacity failure", () => byText(/^Cancel$/));
  assert(video() === original && !(await state()).released.includes(originalId), "capacity lost original");
  await change();
  await post("mode", {mode:"bad"});
  await candidate();
  await wait("invalid media returns to candidates", () => byText(/Fixture Source/) && !byText(/Fixture Source/).disabled);
  await click("return to original after failure", () => byText(/^Cancel$/));
  assert(video() === original && !(await state()).released.includes(originalId), "failure lost original");
  await post("mode", {mode:"ok"});
  await change();
  await candidate();
  await wait("new source at prior position", () => video() !== original && video().currentTime >= 12);
  await wait("old lease released", async () => (await state()).released.includes(originalId));
  passed.push("failed replacement rollback and successful replacement at saved position");
  const replaced = video();
  replaced.dispatchEvent(new Event("ended"));
  await delay(200);
  assert(video() === replaced && !(await state()).saves.some(s => s.episodeKey === "ep:2" && s.finished), "short stream marked finished");
  await click("return to file", () => buttons(root()).find(b => b.title?.includes("Fixture EP1") || b.textContent.includes("Fixture EP1")));
  await wait("file resumes", () => video()?.src.includes("/api/media/11") && video().currentTime >= 5);
  assert(root() === page, "return to file remounted page");
  passed.push("short EOF and return to library");
  await post("mode", {mode:"bufferingFirst"});
  await click("revisit episode 2", () => episodeButton(2));
  await candidate();
  await wait("first source still buffering", () => root().querySelector('[role=status]')?.textContent.includes("Buffering the beginning"));
  await change();
  await click("switch to ready source", () => byText(/Other Source/));
  await wait("play replacement", () => video()?.src.includes("/api/stream/") && video().played.length && !video().paused);
  assert(video().currentTime >= 12, "lost recent episode checkpoint while buffering");
  passed.push("revisit online episode within catalog cache window");
  passed.push("switch before first playback preserves checkpoint and autoplay");
  const paused = video();
  paused.pause();
  const pausedAt = paused.currentTime;
  await change();
  await post("mode", {mode:"ok"});
  await candidate();
  await wait("paused replacement loaded", () => video() !== paused && video()?.readyState >= 3 && !video().seeking);
  assert(video().paused && Math.abs(video().currentTime - pausedAt) < 0.5, "paused switch lost position or resumed");
  passed.push("switch after explicit pause preserves position and pause");
  const previousId = video().src.split("/")[5];
  await video().play();
  await wait("next episode ready", () => root().querySelector('[title="Next episode ready"]'));
  const before = await state();
  const pending = Object.values(before.leases).filter(l => l.episodeKey === "ep:3" && !before.released.includes(l.playbackId));
  assert(pending.length === 1 && pending[0].candidateId === "candidate", "preload did not select one trusted same-group release");
  assert(!before.saves.some(s => s.episodeKey === "ep:3"), "preload wrote viewing progress");
  await click("reuse preloaded episode", () => episodeButton(3));
  await wait("decode preloaded lease", () => video()?.src.includes("/api/stream/" + pending[0].playbackId + "/") && video().currentTime > 0);
  const after = await wait("release previous lease", async () => {
    const s = await state();
    return s.released.includes(previousId) && s;
  });
  assert(!after.released.includes(pending[0].playbackId) && Object.keys(after.leases).length === Object.keys(before.leases).length, "preload was recreated or released");
  passed.push("single same-group preload, no premature progress and lease reuse");
  await post("mode", {mode:"noPeersOnce"});
  await click("revisit episode 2 for an empty swarm", () => episodeButton(2));
  await candidate();
  await wait("episode 2 resumes before empty swarm", () => video()?.src.includes("/api/stream/") && video().currentTime >= 12 && !video().seeking && !video().paused && video().played.length);
  await wait("empty swarm preload dropped", async () => {
    const s = await state();
    return s.stalled.length && s.released.includes(s.stalled[0]);
  });
  await wait("preload retried after empty swarm", () => root().querySelector('[title="Next episode ready"]'), 40000);
  const retried = await state();
  assert(Object.values(retried.leases).some(l => l.episodeKey === "ep:3" && l.playbackId !== retried.stalled[0] && !retried.released.includes(l.playbackId)), "preload was not recreated");
  const healthy = Object.values(retried.leases).find(l => l.episodeKey === "ep:3" && l.playbackId !== retried.stalled[0] && !retried.released.includes(l.playbackId));
  await click("take over the retried preload", () => episodeButton(3));
  await wait("decode retried preload", () => video()?.src.includes("/api/stream/" + healthy.playbackId + "/") && video().currentTime > 0);
  passed.push("preload retries after an empty swarm instead of giving up");
  await post("mode", {mode:"bufferingNext"});
  await click("return to episode 2", () => episodeButton(2));
  await candidate();
  await wait("episode 2 resumes", () => video()?.src.includes("/api/stream/") && video().currentTime >= 12 && !video().seeking && !video().paused && video().played.length);
  const nextButton = await wait("yellow next indicator", () => root().querySelector('[title="Buffering next episode"]'));
  const warming = await state();
  const held = Object.values(warming.leases).find(l => l.episodeKey === "ep:3" && !warming.released.includes(l.playbackId));
  assert(held, "missing buffering lease");
  nextButton.click();
  await wait("buffer inside player", () => root().querySelector('[role=status]')?.textContent.includes("Buffering the beginning"));
  assert(!document.querySelector('[role=dialog]:not([data-layout])'), "Next reopened source picker");
  await post("mode", {mode:"ok"});
  await wait("finish buffering same lease", () => video()?.src.includes("/api/stream/" + held.playbackId + "/") && video().currentTime > 0);
  const switched = await state();
  assert(!switched.released.includes(held.playbackId) && Object.keys(switched.leases).length === Object.keys(warming.leases).length, "buffering lease was lost");
  passed.push("Next takes over an unfinished preload despite a missing library file");
  await post("mode", {mode:"busyOnce"});
  await click("revisit previous episode", () => episodeButton(2));
  await candidate();
  await wait("retry fixture episode resumes", () => video()?.src.includes("/api/stream/") && video().currentTime >= 12 && !video().paused);
  await wait("background preload rejected", async () => (await state()).scenario === "recovered");
  const noDot = root().querySelector('[aria-label="Next episode"]');
  assert(noDot && !noDot.hasAttribute("aria-description"), "expected Next without a preload indicator");
  noDot.click();
  await wait("retry same group without picker", async () => {
    assert(!document.querySelector('[role=dialog]:not([data-layout])'), "failed preload reopened source picker");
    const s = await state();
    const lease = s.leases[video()?.src.split("/")[5]];
    return lease?.episodeKey === "ep:3" && lease.candidateId === "candidate" && !video().paused;
  });
  passed.push("Next recovers after a failed preload on a revisited episode");
  const currentId = video().src.split("/")[5];
  await change();
  await post("mode", {mode:"late"});
  await candidate();
  await delay(100);
  window.dispatchEvent(new PageTransitionEvent("pagehide", {persisted:false}));
  await wait("close active and late leases", async () => {
    const ids = (await state()).released;
    return !root() && ids.includes(currentId) && ids.some(id => +id > +currentId);
  });
  await post("mode", {mode:"ok"});
  passed.push("close during pending selection");
  const dark = document.documentElement.classList.contains("dark");
  assert(statusStyle() === "default" && themeColor() === (dark ? "#10131a" : "#ffffff"), "restore status bar");
  passed.push("black playback status bar and theme restoration");
}
run().then(() => post("result", {passed, browser:navigator.userAgent, viewport:[innerWidth, innerHeight]}))
  .catch(e => post("result", {passed, failed:String(e), step, page:document.body.innerText.slice(-1500), browser:navigator.userAgent}));
