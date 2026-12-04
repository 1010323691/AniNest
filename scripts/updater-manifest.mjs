#!/usr/bin/env node
/**
 * 生成或合并自动更新清单 latest.json（上传到 GitHub Release，客户端从 releases/latest/download/latest.json 读取）。
 *
 * 用法：
 *   node scripts/updater-manifest.mjs --platform windows-x86_64 --file <安装包> [--out <latest.json>]
 *   node scripts/updater-manifest.mjs --platform darwin-aarch64 --file <AniNest.app.tar.gz> [--out <latest.json>]
 *   可选 --base-url <地址>：下载地址前缀，默认 v<版本> Release 的下载目录；本机测试更新时指向本地服务器。
 *
 * - 版本号取 src-tauri/Cargo.toml，签名取 <file>.sig（打包时生成），下载地址指向 v<版本> Release 里同名文件。
 * - macOS 的更新包 Tauri 一律命名为 AniNest.app.tar.gz，Apple 芯片与 Intel 同名会在 Release 里互相覆盖，
 *   所以复制一份带版本与架构的 AniNest_<版本>_<架构>.app.tar.gz（及 .sig），上传与下载地址都用它。
 * - 更新说明取 src/features/whats-new/changelog.json 里同版本的条目：notes 放中文，notes_i18n 放中英两份（界面按语言显示）。
 * - --out 已存在且版本相同则合并平台（两台电脑分别打包时，把先生成的 latest.json 拷过来再跑）；版本不同则覆盖。
 */
import { copyFileSync, existsSync, readFileSync, writeFileSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const REPO = "https://github.com/1010323691/AniNest";
const PLATFORMS = ["windows-x86_64", "darwin-aarch64", "darwin-x86_64"];
const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");

function arg(name) {
  const i = process.argv.indexOf(`--${name}`);
  return i > 0 ? process.argv[i + 1] : undefined;
}
function fail(message) {
  console.error(`updater-manifest：${message}`);
  process.exit(1);
}

const platform = arg("platform");
const file = arg("file") && resolve(arg("file"));
if (!PLATFORMS.includes(platform ?? "")) fail(`--platform 须为 ${PLATFORMS.join(" / ")}`);
if (!file || !existsSync(file)) fail(`找不到更新包：${file ?? "（未指定 --file）"}`);
const sigPath = `${file}.sig`;
if (!existsSync(sigPath)) fail(`找不到签名文件：${sigPath}（打包时没设置签名私钥？）`);
const out = resolve(arg("out") ?? join(dirname(file), "latest.json"));
const baseUrl = arg("base-url")?.replace(/\/+$/, "");

// 版本号唯一来源：src-tauri/Cargo.toml（tauri.conf.json 不写 version，Tauri 取 Cargo.toml 的）
const version = readFileSync(join(root, "src-tauri", "Cargo.toml"), "utf8").match(/^version\s*=\s*"([^"]+)"/m)?.[1];
if (!version) fail("无法从 src-tauri/Cargo.toml 读取版本号");
const changelog = JSON.parse(readFileSync(join(root, "src", "features", "whats-new", "changelog.json"), "utf8"));
const entry = changelog.find((e) => e.version === version);
if (!entry) console.warn(`updater-manifest：changelog.json 里没有 ${version} 的条目，更新弹窗将不显示更新说明`);

let manifest = existsSync(out) ? JSON.parse(readFileSync(out, "utf8")) : null;
if (manifest?.version !== version) manifest = { version, platforms: {} };
manifest.notes = entry ? entry.notes["zh-CN"].map((n) => `- ${n}`).join("\n") : "";
if (entry) manifest.notes_i18n = entry.notes;
manifest.pub_date = new Date().toISOString().replace(/\.\d{3}Z$/, "Z");
let asset = file;
if (platform.startsWith("darwin-")) {
  asset = join(dirname(file), `AniNest_${version}_${platform.slice("darwin-".length)}.app.tar.gz`);
  if (asset !== file) {
    copyFileSync(file, asset);
    copyFileSync(sigPath, `${asset}.sig`);
  }
}
manifest.platforms[platform] = {
  signature: readFileSync(sigPath, "utf8").trim(),
  url: `${baseUrl ?? `${REPO}/releases/download/v${version}`}/${basename(asset)}`,
};

writeFileSync(out, `${JSON.stringify(manifest, null, 2)}\n`);
console.log(`已写入 ${out}（v${version}，平台：${Object.keys(manifest.platforms).join("、")}）`);
if (platform.startsWith("darwin-")) console.log(`上传 Release：${basename(asset)} 与 ${basename(asset)}.sig`);
