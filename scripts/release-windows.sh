#!/usr/bin/env bash
# 在 Mac 上远程完成 Windows 发版包：Windows 构建机更新到同一提交 → 完整自测 → 打包 → 取回 → 在 Mac 上正式签名 → 生成 latest.json 并验签。
#
# 用法：ANINEST_CLOUD_URL=https://api.aninest.net /bin/bash scripts/release-windows.sh
#
# 更新签名的正式私钥只留在 Mac。Windows 用一次性临时密钥走完打包流程（build-windows.ps1 要求有私钥），结束即删；
# 它签出的 .sig 和 latest.json 不取回。安装包本身不含私钥信息，换签名不影响安装包内容。
#
# 前提：Mac 上有 cli-win-ssh，SSH 能免密连上构建机；构建机按 docs/dev/build-windows.md「一次性准备」装好工具。
# 可用环境变量覆盖：
#   WIN_HOST     构建机的 ssh 主机名（默认 winpc）
#   WIN_REPO     构建机上的仓库目录（默认 C:\Projects\AniNest）
#   RELEASE_DIR  产物目录（默认 ~/AniNest-release/<版本>）
#   TAURI_SIGNING_PRIVATE_KEY_PASSWORD  私钥密码（默认从 macOS 钥匙串读取）
set -euo pipefail

WIN_HOST=${WIN_HOST:-winpc}
WIN_REPO=${WIN_REPO:-'C:\Projects\AniNest'}
KEY="$HOME/.tauri/aninest.key"
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' src-tauri/Cargo.toml | head -1)
RELEASE_DIR=${RELEASE_DIR:-"$HOME/AniNest-release/$VERSION"}
SETUP="AniNest_${VERSION}_x64-setup.exe"
HEAD=$(git rev-parse HEAD)

if [[ -z ${ANINEST_CLOUD_URL:-} ]]; then
  echo "请设置 ANINEST_CLOUD_URL（正式版为 https://api.aninest.net），否则安装包不接入云服务。" >&2
  exit 1
fi
if [[ $(git ls-remote origin refs/heads/main | cut -f1) != "$HEAD" ]]; then
  echo "当前提交不是 origin/main 的最新提交，请先推送。" >&2
  exit 1
fi
if [[ -e $RELEASE_DIR/$SETUP ]]; then
  echo "已有 $RELEASE_DIR/${SETUP}，不覆盖；确实要重打就先移走它。" >&2
  exit 1
fi
[[ -f $KEY ]] || { echo "找不到更新签名私钥：$KEY" >&2; exit 1; }

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
cat > "$WORK/build.ps1" <<'PS'
param([string]$Repo, [string]$Head, [string]$CloudUrl)
$ErrorActionPreference = "Continue"
Set-Location $Repo
# Rust 放在最前：机器 PATH 里若有写坏的项（如多出引号），Tauri 会读不到排在它后面的目录
$env:Path = "$env:USERPROFILE\.cargo\bin;" + [Environment]::GetEnvironmentVariable("Path", "Machine") + ";" + [Environment]::GetEnvironmentVariable("Path", "User")
if (git status --porcelain) { "构建机的仓库有未提交的改动，已停止"; exit 1 }
cmd /c "git pull --ff-only 2>&1" | Select-Object -Last 1
if ((git rev-parse HEAD).Trim() -ne $Head) { "构建机的提交与 Mac 不一致，已停止"; exit 1 }
if (git ls-files --eol -- "src-tauri/migrations/*.sql" | Where-Object { $_ -notmatch "^i/lf\s+w/lf\s" }) { "数据库迁移脚本不是 LF 换行，已停止"; exit 1 }
$env:ANINEST_CLOUD_URL = $CloudUrl
$tmp = Join-Path $env:TEMP "aninest-tempkey-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory $tmp | Out-Null
New-Item -ItemType Directory -Force src-tauri\target | Out-Null
$log = "src-tauri\target\release-windows.log"
try {
  $password = [guid]::NewGuid().ToString("N")
  cmd /c "npm ci > $log 2>&1"
  if ($LASTEXITCODE -ne 0) { Get-Content $log -Encoding UTF8 -Tail 30; exit 1 }
  cmd /c "npx tauri signer generate --ci -p $password -w `"$tmp\temp.key`" >nul 2>&1"
  if ($LASTEXITCODE -ne 0) { "生成临时密钥失败"; exit 1 }
  $env:TAURI_SIGNING_PRIVATE_KEY = "$tmp\temp.key"
  $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = $password
  cmd /c "npm run build:win > $log 2>&1"
  $code = $LASTEXITCODE
} finally {
  Remove-Item -Recurse -Force $tmp
}
if ($code -ne 0) { Get-Content $log -Encoding UTF8 -Tail 40; exit $code }
Get-Content $log -Encoding UTF8 | Select-String "^test result: ok\. [1-9]", "^AniNest.exe ", "^安装包文件齐全", "^打包完成" | ForEach-Object { $_.Line }
PS

echo "==> 在 ${WIN_HOST} 上自测并打包 v${VERSION}（${HEAD:0:7}，约 5–10 分钟；日志在构建机的 src-tauri\\target\\release-windows.log）"
cli-win-ssh --host "$WIN_HOST" run-file --yes "$WORK/build.ps1" "$WIN_REPO" "$HEAD" "$ANINEST_CLOUD_URL"

echo "==> 取回安装包并核对 SHA-256"
REMOTE="${WIN_REPO//\\//}/src-tauri/target/release/bundle/nsis/$SETUP"
scp -q "$WIN_HOST:$REMOTE" "$WIN_HOST:$REMOTE.sha256" "$WORK/"
WANT=$(cut -d' ' -f1 "$WORK/$SETUP.sha256")
GOT=$(shasum -a 256 "$WORK/$SETUP" | cut -d' ' -f1)
[[ $WANT == "$GOT" ]] || { echo "SHA-256 不一致：构建机 ${WANT}，取回 ${GOT}" >&2; exit 1; }

echo "==> 用正式私钥签名"
(
  unset TAURI_SIGNING_PRIVATE_KEY
  if [[ -z ${TAURI_SIGNING_PRIVATE_KEY_PASSWORD:-} ]]; then
    TAURI_SIGNING_PRIVATE_KEY_PASSWORD=$(security find-generic-password -s aninest-updater-key-password -w)
  fi
  export TAURI_SIGNING_PRIVATE_KEY_PASSWORD
  npx tauri signer sign -f "$KEY" "$WORK/$SETUP" > /dev/null
)
mkdir -p "$RELEASE_DIR"
chmod 644 "$WORK/$SETUP" "$WORK/$SETUP.sha256" "$WORK/$SETUP.sig"
mv "$WORK/$SETUP" "$WORK/$SETUP.sha256" "$WORK/$SETUP.sig" "$RELEASE_DIR/"

echo "==> 生成 latest.json 并验签"
node scripts/updater-manifest.mjs --platform windows-x86_64 --file "$RELEASE_DIR/$SETUP" --out "$RELEASE_DIR/latest.json"
node scripts/updater-verify.mjs "$RELEASE_DIR"
echo "==> 完成：${RELEASE_DIR}/${SETUP}（SHA-256 ${GOT}）"
