/**
 * 应用内「更新内容」：随安装包打包，离线可读，与所装版本严格对应。
 * 发版时在最前面加一条（版本号与 src-tauri/Cargo.toml 一致），latest.json 的 notes 可直接复制这里的中文。
 * 每条一句话，面向用户写「能做什么了」，不写实现细节。
 */
export interface ChangelogEntry {
  version: string;
  date: string;
  notes: { "zh-CN": string[]; "en-US": string[] };
}

export const changelog: ChangelogEntry[] = [
  {
    version: "0.2.0",
    date: "2026-12-05",
    notes: {
      "zh-CN": [
        "有新版本时应用内提示，点一下即可下载安装并自动重启，以后不用再手动下载安装包",
        "播放时可自动跳过片头片尾（数据来自 AniSkip）",
        "续作没有独立番剧页时按系列名补搜，认得按系列集号发布的字幕组",
        "媒体库最近播放的番排在前面，详情页「继续」接着最近看的一集",
        "下载卡住时自动并行换源，只换符合偏好的版本",
      ],
      "en-US": [
        "AniNest now tells you when a new version is out and updates itself in one click, restarting automatically",
        "Skip openings and endings automatically during playback (powered by AniSkip)",
        "Sequels without their own page are found by series name, including groups that number episodes across seasons",
        "Recently played shows come first in the library, and Continue resumes the episode you watched last",
        "Stalled downloads switch to another source in parallel, keeping only versions that match your preferences",
      ],
    },
  },
];

/** 按数字比较版本号（忽略预发布后缀），a > b 返回正数。 */
export function compareVersions(a: string, b: string): number {
  const parts = (v: string) => (v.split(/[-+]/)[0] ?? "").split(".").map((n) => Number.parseInt(n, 10) || 0);
  const [x, y] = [parts(a), parts(b)];
  for (let i = 0; i < Math.max(x.length, y.length); i++) {
    const d = (x[i] ?? 0) - (y[i] ?? 0);
    if (d) return d;
  }
  return 0;
}

/** 上次运行版本之后（不含）到当前版本（含）的所有更新，新版本在前；跨多个版本升级时一并展示。 */
export function entriesSince(previous: string | null, current: string): ChangelogEntry[] {
  return changelog.filter(
    (e) => compareVersions(e.version, current) <= 0 && (previous === null || compareVersions(e.version, previous) > 0),
  );
}
