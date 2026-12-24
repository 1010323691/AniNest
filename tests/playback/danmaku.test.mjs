// 弹幕排布与时钟：从生产模块加载（ADR 0011）。
import { test } from "node:test";
import assert from "node:assert/strict";
import { runnerImport } from "vite";

const { layoutDanmaku, frameAt, itemsBetween, trackCount, speedOf, fontSizeFor, SCROLL_SECONDS, FIXED_SECONDS } =
  (await runnerImport("./src/features/danmaku/danmaku-layout.ts")).module;
const { createClock, MAX_LEAD } = (await runnerImport("./src/features/danmaku/danmaku-clock.ts")).module;
const { steer, NUDGE, NUDGE_START, NUDGE_STOP, SNAP_DRIFT } = (await runnerImport("./src/features/danmaku/danmaku-stage.ts")).module;
const { parsePrefs, DEFAULT_PREFS } = (await runnerImport("./src/features/danmaku/danmaku-prefs.ts")).module;

const W = 1280, H = 720, FONT = 36;
const measure = (text) => text.length * FONT;
const opts = (o = {}) => ({ width: W, height: H, fontSize: FONT, area: 0.75, measure, ...o });
const c = (time, text, mode = 1) => ({ time, mode, color: 0xffffff, text });

test("显示区域决定轨道数，底部弹幕贴着显示区域底边", () => {
  assert.equal(trackCount(H, 0.75, FONT), 12);
  assert.equal(trackCount(H, 0.25, FONT), 4);
  assert.equal(trackCount(100, 0.25, FONT), 1, "再小也留一条轨道");
  const { items, lineHeight } = layoutDanmaku([c(1, "底", 4), c(1, "顶", 5)], opts());
  const bottom = items.find((i) => i.kind === "bottom");
  const top = items.find((i) => i.kind === "top");
  assert.equal(top.y, 0);
  assert.equal(bottom.y + lineHeight, 12 * lineHeight, "不进入下方 1/4 的字幕区");
});

test("同一轨道上的滚动弹幕任何时刻都不重叠", () => {
  const comments = Array.from({ length: 400 }, (_, i) => c(i * 0.05, "弹".repeat(1 + (i * 7) % 15)));
  const layout = layoutDanmaku(comments, opts());
  assert.ok(layout.items.length > 0 && layout.items.length < comments.length, "过密时抽稀");
  for (let t = 0; t < 30; t += 0.1) {
    const rows = new Map();
    for (const f of frameAt(layout, t).filter((f) => f.item.kind === "scroll")) {
      const list = rows.get(f.item.row) ?? [];
      list.push([f.x, f.x + f.item.width]);
      rows.set(f.item.row, list);
    }
    for (const spans of rows.values()) {
      spans.sort((a, b) => a[0] - b[0]);
      for (let i = 1; i < spans.length; i++) assert.ok(spans[i][0] >= spans[i - 1][1] - 1e-6, `t=${t.toFixed(1)} 同轨重叠`);
    }
  }
});

test("画面只取决于时间：可重复、拖动无状态", () => {
  const comments = [c(3, "前方高能"), c(3, "顶部", 5), c(10, "后面的")];
  const a = layoutDanmaku(comments, opts());
  const b = layoutDanmaku([...comments].reverse(), opts());
  assert.deepEqual(a.items.map((i) => [i.comment.text, i.row]), b.items.map((i) => [i.comment.text, i.row]));
  assert.equal(frameAt(a, 2.9).length, 0);
  const at = frameAt(a, 5);
  const scroll = at.find((f) => f.item.kind === "scroll");
  assert.equal(scroll.x, W - speedOf(W, scroll.item.width) * 2);
  assert.equal(frameAt(a, 3 + FIXED_SECONDS).some((f) => f.item.kind === "top"), false, "顶部弹幕到时消失");
  assert.equal(frameAt(a, 3 + SCROLL_SECONDS).some((f) => f.item.comment.text === "前方高能"), false);
  assert.deepEqual(frameAt(a, 11).map((f) => f.item.comment.text), ["后面的"]);
});

test("坏数据被跳过，字号有下限", () => {
  const { items } = layoutDanmaku([c(NaN, "x"), c(-1, "y"), c(1, "")], opts());
  assert.equal(items.length, 0);
  assert.equal(fontSizeFor(200, "normal"), 14);
  assert.equal(fontSizeFor(1080, "normal"), 36, "大屏有上限");
  assert.equal(fontSizeFor(720, "normal"), 27);
});

function fakeMedia(init = {}) {
  const listeners = new Map();
  const m = {
    currentTime: 0, paused: false, seeking: false, playbackRate: 1, ...init,
    addEventListener: (t, f) => listeners.set(t, [...(listeners.get(t) ?? []), f]),
    removeEventListener: (t, f) => listeners.set(t, (listeners.get(t) ?? []).filter((g) => g !== f)),
    emit: (t) => (listeners.get(t) ?? []).forEach((f) => f()),
    count: () => [...listeners.values()].reduce((n, l) => n + l.length, 0),
  };
  return m;
}

test("时钟在快照之间按倍速插值，暂停、拖动、缓冲时停住", () => {
  let wall = 0;
  const m = fakeMedia({ currentTime: 10 });
  const clock = createClock(m, () => wall);
  wall = 200;
  assert.equal(clock.now(), 10.2);
  m.playbackRate = 2;
  m.emit("ratechange");
  wall = 300;
  assert.equal(clock.now(), 10.2 + 0.2, "倍速后插值加倍");
  wall = 10_000;
  assert.equal(clock.now(), 10.2 + MAX_LEAD, "快照断了最多比上次校准领先一秒");
  m.paused = true;
  m.currentTime = 12;
  m.emit("pause");
  assert.equal(clock.now(), 12);
  assert.equal(clock.running(), false);
  m.paused = false;
  m.emit("play");
  m.emit("waiting");
  wall += 500;
  assert.equal(clock.now(), 12, "缓冲等待时不走");
  m.emit("playing");
  m.seeking = true;
  m.currentTime = 100;
  m.emit("seeking");
  assert.equal(clock.now(), 100, "拖动直接跳到新位置");
  clock.dispose();
  assert.equal(m.count(), 0);
});

test("快照与估计接近时平滑并入，差太多时直接跳", () => {
  let wall = 0;
  const m = fakeMedia({ currentTime: 0 });
  const clock = createClock(m, () => wall);
  wall = 300;
  m.currentTime = 0.2; // 原生快照稍慢
  m.emit("timeupdate");
  assert.ok(Math.abs(clock.now() - 0.25) < 1e-9, "取估计与读数的中点");
  m.currentTime = 30;
  m.emit("timeupdate");
  assert.equal(clock.now(), 30);
});

test("本机弹幕设置：缺项或非法值用默认值", () => {
  assert.deepEqual(parsePrefs(null), DEFAULT_PREFS);
  assert.deepEqual(parsePrefs("{bad"), DEFAULT_PREFS);
  assert.deepEqual(parsePrefs(JSON.stringify({ enabled: false, opacity: 5, area: 0.3, size: "huge" })), { ...DEFAULT_PREFS, enabled: false });
  assert.deepEqual(parsePrefs(JSON.stringify({ opacity: 0.5, area: 1, size: "large" })), { ...DEFAULT_PREFS, opacity: 0.5, area: 1, size: "large" });
});

test("自己刚发的弹幕在轨道全满时也不丢", () => {
  const many = Array.from({ length: 40 }, (_, i) => c(10, `路人弹幕${i}`));
  const fixed = Array.from({ length: 20 }, (_, i) => c(10, `顶${i}`, 5));
  const mine = { ...c(10.1, "我的"), own: true };
  const mineTop = { ...c(10.1, "我的顶", 5), own: true };
  const { items } = layoutDanmaku([...many, ...fixed, mine, mineTop, c(10.1, "别人")], opts());
  assert.ok(items.some((i) => i.comment === mine), "滚动轨道满了仍放进去");
  assert.ok(items.some((i) => i.comment === mineTop), "顶部轨道满了仍放进去");
  assert.ok(!items.some((i) => i.comment.text === "别人"), "别人的照常抽稀");
});

test("弹幕匀速走，偏差明显才微调，差太多才重排", () => {
  assert.equal(steer(0, false), 1);
  assert.equal(steer(NUDGE_START - 0.001, false), 1, "每次对时的小误差不动弹幕，否则一顿一顿");
  assert.equal(steer(-NUDGE_START - 0.001, false), 1 - NUDGE);
  assert.equal(steer(NUDGE_START - 0.001, true), 1 + NUDGE, "开始校正后一直校正到位");
  assert.equal(steer(NUDGE_STOP - 0.001, true), 1);
  assert.equal(steer(SNAP_DRIFT + 0.01, false), null);
  assert.equal(steer(-SNAP_DRIFT - 0.01, true), null);
});

test("提前建好将要出现的弹幕，走完的不再出现", () => {
  const layout = layoutDanmaku([c(1, "早"), c(10, "正在"), c(12.5, "马上"), c(20, "还早")], opts());
  assert.deepEqual(itemsBetween(layout, 12, 12.8).map((i) => i.comment.text), ["正在", "马上"]);
  assert.deepEqual(itemsBetween(layout, 10 + SCROLL_SECONDS, 18.5).map((i) => i.comment.text), ["马上"]);
});
