// 手机发现页头图：按最近更新取前几部，有横幅用横幅，否则用封面合成。从生产模块加载。
import { test } from "node:test";
import assert from "node:assert/strict";
import { runnerImport } from "vite";

const { latestEpisode, heroCandidates, withBanners, HERO_COUNT } = (await runnerImport("./src/features/discovery/hero.ts")).module;

const WEEK = 7 * 86_400_000;
const NOW = Date.UTC(2026, 11, 19, 12);
const weekly = (id, startMs, o = {}) => ({ id, airDate: null, eps: 12, airing: { start: startMs / 1000, weekly: true, end: null }, ...o });

test("按放送周期推算最新一集，不超过总集数，未开播为空", () => {
  assert.deepEqual(latestEpisode(weekly(1, NOW - 2 * WEEK - 3600_000), NOW), { at: NOW - 3600_000, n: 3 });
  assert.equal(latestEpisode(weekly(1, NOW + 3600_000), NOW), null);
  const done = latestEpisode(weekly(1, NOW - 20 * WEEK, { eps: 12 }), NOW);
  assert.equal(done.n, 12);
  assert.equal(done.at, NOW - 20 * WEEK + 11 * WEEK);
  // 没有精确周期：按 Bangumi 开播日（日本时间）每周一集
  const byDate = latestEpisode({ id: 2, airDate: "2026-12-05", eps: 12, airing: undefined }, NOW);
  assert.equal(byDate.n, 3);
  assert.equal(latestEpisode({ id: 3, airDate: null, eps: 12, airing: undefined }, NOW), null);
  // 已完结、总集数未知：集数按完结时刻算
  const ended = latestEpisode(weekly(4, NOW - 100 * WEEK, { eps: null, airing: { start: (NOW - 100 * WEEK) / 1000, weekly: true, end: (NOW - 100 * WEEK + 11 * WEEK + 3600_000) / 1000 } }), NOW);
  assert.deepEqual(ended, { at: NOW - 100 * WEEK + 11 * WEEK + 3600_000, n: 12 });
});

test("候选按最新一集从近到远，同时刻保持热度顺序", () => {
  const items = [weekly(1, NOW - 5 * 86_400_000), weekly(2, NOW - 3600_000), weekly(3, NOW - 3600_000), weekly(4, NOW + WEEK)];
  assert.deepEqual(heroCandidates(items, NOW).map((c) => c.anime.id), [2, 3, 1]);
});

test("严格按更新顺序取前几部，有横幅的配横幅，连不上或没查完都不配", () => {
  const items = Array.from({ length: 8 }, (_, i) => weekly(i + 1, NOW - (i + 1) * 3600_000));
  const candidates = heroCandidates(items, NOW);
  assert.equal(candidates.length, HERO_COUNT);
  assert.deepEqual(candidates.map((c) => c.anime.id), [1, 2, 3, 4, 5], "不因没有横幅跳过");
  const slides = withBanners(candidates, { available: true, banners: { 2: "b2", 4: "b4", 7: "b7" } });
  assert.deepEqual(slides.map((s) => s.banner ?? null), [null, "b2", null, "b4", null]);
  for (const result of [undefined, { available: false, banners: { 2: "b2" } }]) {
    assert.ok(withBanners(candidates, result).every((s) => !s.banner));
  }
});
