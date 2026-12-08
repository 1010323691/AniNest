#!/usr/bin/env node
// 生成随安装包与 Docker 镜像分发的第三方许可证清单 THIRD_PARTY_LICENSES.txt。
// 范围：编进程序的 Rust 依赖（桌面版与服务端版的并集，不含开发与构建期依赖）、
// 打进网页界面的 npm 运行依赖（不含开发依赖），以及静态链接或随包分发的原生组件。
// 打包时运行（npm run licenses，已接入 tauri.release.conf.json 与 Dockerfile），生成物不入库。
// 需先 npm ci 并已获取 third-party/（scripts/fetch-deps.sh）。
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const output = join(root, "THIRD_PARTY_LICENSES.txt");
const LICENSE_FILE = /^(licen[cs]e|copying|notice|copyright|unlicense)([-._].*)?$/i;

function licenseTexts(dir) {
  if (!dir || !existsSync(dir)) return [];
  return readdirSync(dir)
    .filter((name) => LICENSE_FILE.test(name) && statSync(join(dir, name)).isFile())
    .sort()
    .map((name) => readFileSync(join(dir, name), "utf8").replace(/\r\n/g, "\n").trim())
    .filter(Boolean);
}

// ---------- Rust ----------
// 发布的平台：Windows、macOS（Intel 与 Apple 芯片）、Linux（Docker，含 ARM NAS）
const TARGETS = ["x86_64-pc-windows-msvc", "aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"];

function rustPackages() {
  const byId = new Map();
  const seen = new Set();
  for (const target of TARGETS) {
    const meta = JSON.parse(
      execFileSync(
        "cargo",
        ["metadata", "--format-version", "1", "--all-features", "--locked", "--filter-platform", target, "--manifest-path", join(root, "src-tauri/Cargo.toml")],
        { encoding: "utf8", maxBuffer: 256 * 1024 * 1024 },
      ),
    );
    for (const p of meta.packages) byId.set(p.id, p);
    const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
    // 只沿普通依赖走：开发依赖不进程序，构建脚本依赖只在编译时运行
    const stack = [meta.resolve.root];
    const visited = new Set();
    while (stack.length) {
      const id = stack.pop();
      if (visited.has(id)) continue;
      visited.add(id);
      if (id !== meta.resolve.root) seen.add(id);
      for (const dep of nodes.get(id)?.deps ?? []) {
        if (dep.dep_kinds.some((k) => k.kind === null)) stack.push(dep.pkg);
      }
    }
  }
  return [...seen].map((id) => {
    const p = byId.get(id);
    return { name: p.name, version: p.version, license: p.license ?? "未声明", texts: licenseTexts(dirname(p.manifest_path)) };
  });
}

// ---------- npm ----------
function npmPackages() {
  const lock = JSON.parse(readFileSync(join(root, "package-lock.json"), "utf8"));
  const list = [];
  for (const [path, info] of Object.entries(lock.packages)) {
    // 只取界面运行时会被打包的依赖；可选的平台二进制包只在构建工具里用到
    if (!path || info.dev || info.devOptional || info.optional) continue;
    const dir = join(root, path);
    if (!existsSync(join(dir, "package.json"))) throw new Error(`缺少 ${path}：请先运行 npm ci`);
    const pkg = JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));
    const license = typeof pkg.license === "string" ? pkg.license : (pkg.license?.type ?? info.license ?? "未声明");
    list.push({ name: pkg.name, version: pkg.version, license, texts: licenseTexts(dir) });
  }
  return list;
}

// ---------- 原生组件 ----------
function nativeComponents() {
  const tp = process.env.ANINEST_THIRD_PARTY ? resolve(process.env.ANINEST_THIRD_PARTY) : join(root, "third-party");
  const need = (dir, what) => {
    const texts = licenseTexts(dir);
    if (!texts.length) throw new Error(`找不到 ${what} 的许可证文件（${dir}）：请先运行 scripts/fetch-deps.sh`);
    return texts;
  };
  const deps = readFileSync(join(root, "scripts/fetch-deps.sh"), "utf8");
  const pinned = (key) => deps.match(new RegExp(`${key}="([^"]+)"`))?.[1] ?? "未知";
  return [
    { name: "libtorrent-rasterbar", version: pinned("LT_TAG").replace(/^v/, ""), license: "BSD-3-Clause", note: "静态链接进下载内核", texts: need(join(tp, "libtorrent"), "libtorrent") },
    { name: "try_signal", version: "随 libtorrent", license: "BSD-3-Clause", note: "libtorrent 依赖，静态链接", texts: need(join(tp, "libtorrent/deps/try_signal"), "try_signal") },
    { name: "Boost", version: pinned("BOOST_VER"), license: "BSL-1.0", note: "仅使用头文件，编译进下载内核", texts: need(join(tp, "boost"), "Boost") },
  ];
}

const MPV_NOTICE = `mpv（含 FFmpeg、libass 等）
  仅 Windows 安装包附带，作为独立程序放在安装目录的 mpv 文件夹中，AniNest 通过进程间通信调用它，未修改、未链接其代码。
  许可证：mpv 为 GPL-2.0-or-later 或 LGPL-2.1-or-later（取决于构建选项），FFmpeg 为 LGPL-2.1-or-later 或 GPL（取决于构建选项），libass 为 ISC。
  许可证全文与版权声明见安装目录 mpv\\licenses 文件夹（由 scripts/fetch-mpv.ps1 随 mpv 一同放入）。
  对应源码：
    mpv     https://github.com/mpv-player/mpv
    FFmpeg  https://github.com/FFmpeg/FFmpeg
    libass  https://github.com/libass/libass
  如需获取与所分发版本完全对应的源码，请在本项目仓库提交 issue，我们会在三年内提供。
  macOS 与 Docker 版不附带 mpv。`;

// 版本与构建选项以 Dockerfile 的 ffmpeg 阶段为准
const FFMPEG_NOTICE = `FFmpeg 8.1.4
  仅 Docker 镜像附带（/usr/local/bin/ffmpeg），作为独立程序由 AniNest 启动：播放页在 Safari 上遇到解不了的音轨
  （DTS、TrueHD、MP3 等）时，用它把音频转成 AAC。未修改、未链接其代码。
  由本项目的 Dockerfile 从官方源码包（https://ffmpeg.org/releases/ffmpeg-8.1.4.tar.xz，校验 SHA-256）构建，
  只启用 MKV 解封装、音频解码和 AAC 编码，未启用 --enable-gpl / --enable-nonfree，按 LGPL-2.1-or-later 分发。
  许可证全文见镜像内 /usr/share/doc/aninest/FFMPEG_COPYING.LGPLv2.1；完整的构建选项见本项目仓库的 Dockerfile。
  桌面版安装包不附带这个程序。`;

// 超分着色器编进桌面版程序；插帧组件不进安装包，用户开启插帧时下载，许可证全文在组件的 licenses 文件夹里
const fsrShader = readFileSync(join(root, "src-tauri/src/player/shaders/AMD_FSR_rgb_RT.glsl"), "utf8").replace(/\r\n/g, "\n");
const FSR_LICENSE = fsrShader.slice(0, fsrShader.indexOf("// Mod of")).replace(/^\/\/ ?/gm, "").trim();
const ENHANCE_NOTICE = `AMD FidelityFX Super Resolution 1（mpv 着色器 AMD_FSR_rgb_RT.glsl）
  桌面版「超分」使用，编进程序，播放时写入播放器配置目录。取自 HyperMPV（github.com/Kristijan1001/MPVonCrack，提交 c6d17bee）的 mpv 改版，许可证随文件：

${FSR_LICENSE.replace(/^/gm, "    ")}

插帧组件（不在安装包内，用户开启「2× 插帧」时从本项目 GitHub Releases 下载，校验 SHA-256）
  Windows 版由 scripts/build-vfi-runtime.ps1 从各上游官方发布原样打包，许可证全文与对应源码地址见组件目录的 licenses 文件夹和 SOURCES.txt：
    Python 3.14 embeddable                 PSF-2.0                     https://www.python.org/
    VapourSynth R82                        LGPL-2.1                    https://github.com/vapoursynth/vapoursynth
    MiscFilters R2                         LGPL-2.1                    https://github.com/vapoursynth/vs-miscfilters-obsolete
    VapourSynth-RIFE-ncnn-Vulkan（含 ncnn）  MIT（ncnn 为 BSD-3-Clause）  https://github.com/styler00dollar/VapourSynth-RIFE-ncnn-Vulkan
    RIFE v4.6 模型                         MIT                         https://github.com/hzwer/Practical-RIFE
  macOS 版（Apple 芯片）由 scripts/build-vfi-runtime-macos.sh 打包，许可证全文与源码地址同样见组件的 licenses 文件夹和 SOURCES.txt：
    mpv 0.42.0 官方 macOS 构建（含 FFmpeg、libass 等）  GPL-2.0+  https://github.com/mpv-player/mpv
    CPython 3.12（python-build-standalone）  PSF-2.0                     https://github.com/astral-sh/python-build-standalone
    VapourSynth R82                        LGPL-2.1                    https://github.com/vapoursynth/vapoursynth
    RIFE v4.6 模型（转为 CoreML）           MIT                         https://github.com/hzwer/Practical-RIFE
    rifeml 插件                            本项目                      scripts/vfi-macos/`;

// ---------- 输出 ----------
// 每份许可证文本只写一次（只是换行或缩进不同的也算同一份），组件列表里按编号引用
const texts = new Map();
function textId(body) {
  const key = createHash("sha256").update(body.replace(/\s+/g, " ")).digest("hex");
  if (!texts.has(key)) texts.set(key, { id: `L${texts.size + 1}`, body });
  return texts.get(key).id;
}

const RULE = "=".repeat(78);
function section(title, packages) {
  const lines = packages
    .sort((a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version))
    .map((p) => {
      const refs = p.texts.length ? `许可证全文：${p.texts.map(textId).join("、")}` : "未附许可证文件，按声明的许可证使用，标准文本见 https://spdx.org/licenses/";
      return `* ${p.name} ${p.version}（${p.license}）${p.note ? `，${p.note}` : ""}\n    ${refs}`;
    });
  return `${RULE}\n${title}（${packages.length} 个）\n${RULE}\n\n${lines.join("\n")}\n`;
}

const rustList = rustPackages();
const npmList = npmPackages();
const body = [
  section("原生组件", nativeComponents()),
  `${RULE}\n随 Windows 安装包分发的播放器\n${RULE}\n\n${MPV_NOTICE}\n`,
  `${RULE}\n随 Docker 镜像分发的音频转码程序\n${RULE}\n\n${FFMPEG_NOTICE}\n`,
  `${RULE}\n画质增强（超分与插帧）\n${RULE}\n\n${ENHANCE_NOTICE}\n`,
  section("Rust 依赖（桌面版与服务端版）", rustList),
  section("网页界面依赖（npm）", npmList),
];
const appendix = [...texts.values()].map(({ id, body }) => `[${id}]\n\n${body}\n`).join(`\n${"-".repeat(78)}\n\n`);
const text = [
  "AniNest 第三方组件许可证清单",
  "",
  "AniNest 本身以 GPL-3.0 许可证发布（见 LICENSE）。以下是编入程序或随程序分发的第三方组件，",
  "每个组件后的编号对应文末「许可证全文」中的条目。",
  "本文件由 scripts/third-party-licenses.mjs 生成，请勿手工编辑。",
  "",
  ...body,
  `${RULE}\n许可证全文（${texts.size} 份）\n${RULE}\n\n${appendix}`,
].join("\n");

writeFileSync(output, text);
// 包里没带许可证文件的组件只能按声明的许可证引用标准文本：列出来，方便发版前人工核对
const missing = [...rustList, ...npmList].filter((p) => !p.texts.length);
if (missing.length) {
  console.warn(`提示：${missing.length} 个组件未附许可证文件，清单中按其声明的许可证引用标准文本：`);
  for (const p of missing) console.warn(`  ${p.name} ${p.version}（${p.license}）`);
}
console.log(`已生成 ${output}（${(Buffer.byteLength(text) / 1024).toFixed(0)} KB）`);
