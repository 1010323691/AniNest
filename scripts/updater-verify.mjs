#!/usr/bin/env node
/**
 * 用客户端内置的公钥（tauri.conf.json 的 plugins.updater.pubkey）验证 latest.json 里每个平台的更新包签名。
 * 更新包与 .sig 须和 latest.json 在同一目录。签错私钥的包装得上，但已安装的客户端会拒绝更新，发布前必须验证。
 *
 * 用法：node scripts/updater-verify.mjs <latest.json 所在目录>
 */
import { createHash, createPublicKey, verify } from "node:crypto";
import { readFileSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const dir = resolve(process.argv[2] ?? ".");
const b64 = (text) => Buffer.from(text, "base64");

// minisign 公钥：2 字节算法 + 8 字节密钥编号 + 32 字节 Ed25519 公钥
const conf = JSON.parse(readFileSync(join(root, "src-tauri", "tauri.conf.json"), "utf8"));
const pub = b64(b64(conf.plugins.updater.pubkey).toString().split("\n")[1]);
const key = createPublicKey({
  key: Buffer.concat([Buffer.from("302a300506032b6570032100", "hex"), pub.subarray(10)]),
  format: "der",
  type: "spki",
});

function check(file, signature) {
  if (readFileSync(`${file}.sig`, "utf8").trim() !== signature) return "latest.json 与 .sig 文件不一致";
  const [, sigLine, comment, globalSig] = b64(signature).toString().split("\n");
  const sig = b64(sigLine);
  if (!sig.subarray(2, 10).equals(pub.subarray(2, 10))) return "不是用正式私钥签的";
  const data = readFileSync(file);
  const message = sig.subarray(0, 2).toString() === "ED" ? createHash("blake2b512").update(data).digest() : data;
  if (!verify(null, message, key, sig.subarray(10))) return "文件与签名不符";
  const trusted = Buffer.concat([sig.subarray(10), Buffer.from(comment.replace(/^trusted comment: /, ""))]);
  return verify(null, trusted, key, b64(globalSig)) ? null : "签名注释不符";
}

const manifest = JSON.parse(readFileSync(join(dir, "latest.json"), "utf8"));
let failed = Object.keys(manifest.platforms).length === 0;
for (const [platform, { signature, url }] of Object.entries(manifest.platforms)) {
  const error = check(join(dir, basename(new URL(url).pathname)), signature);
  console.log(`${platform}（v${manifest.version}）：${error ?? "签名有效"}`);
  if (error) failed = true;
}
process.exit(failed ? 1 : 0);
