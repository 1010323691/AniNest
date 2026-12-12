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
async function wait(label, fn) {
  step = label;
  for (let i = 0; i < 160; i++) {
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
  const wide = matchMedia("(min-width: 1024px)").matches;
  if (wide) {
    await click("theater", () => root().querySelector('[aria-label="Theater mode"]'));
    await wait("theater layout", () => root().dataset.layout === "theater");
  }
  if (wide) {
    await click("web fullscreen", () => root().querySelector('[aria-label="Fill window"]'));
    await wait("immersive", () => root().dataset.layout === "immersive");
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
  await delay(1000);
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
  await click("revisit episode 2", () => episodeButton(2));
  await candidate();
  await wait("resume recent episode checkpoint", () => video()?.src.includes("/api/stream/") && video().currentTime >= 12);
  passed.push("revisit online episode within catalog cache window");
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
}
run().then(() => post("result", {passed, browser:navigator.userAgent, viewport:[innerWidth, innerHeight]}))
  .catch(e => post("result", {passed, failed:String(e), step, page:document.body.innerText.slice(-1500), browser:navigator.userAgent}));
