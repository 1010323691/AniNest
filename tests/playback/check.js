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
async function run() {
  await click("open library file", () => byText(/(?:Play|Resume).*?(?:1|episode)/i));
  await wait("decode library file", () => video()?.readyState >= 2 && video().currentTime >= 5);
  const page = root();
  const themeColor = () => document.querySelector('meta[name="theme-color"]').content;
  const statusStyle = () => document.querySelector('meta[name="apple-mobile-web-app-status-bar-style"]').content;
  const checkBlack = () => {
    assert(themeColor() === "#000000" && statusStyle() === "black", "playback status bar");
    assert(getComputedStyle(document.documentElement).backgroundColor === "rgb(0, 0, 0)", "playback background");
  };
  if (matchMedia("(max-width: 767.98px)").matches) checkBlack();
  const wide = matchMedia("(min-width: 1024px)").matches;
  if (wide) {
    await click("theater", () => root().querySelector('[aria-label="Theater mode"]'));
    await wait("theater layout", () => root().dataset.layout === "theater");
  }
  if (wide) {
    await click("web fullscreen", () => root().querySelector('[aria-label="Fill window"]'));
    await wait("immersive", () => root().dataset.layout === "immersive");
    checkBlack();
    window.dispatchEvent(new KeyboardEvent("keydown", {key:"Escape"}));
    await wait("restore theater", () => root().dataset.layout === "theater");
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
  await wait("episode 2 resumes before empty swarm", () => video()?.src.includes("/api/stream/") && video().currentTime >= 12);
  await video().play();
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
  await wait("episode 2 resumes", () => video()?.src.includes("/api/stream/") && video().currentTime >= 12);
  await video().play();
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
