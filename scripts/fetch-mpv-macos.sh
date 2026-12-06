#!/bin/zsh
# 下载官方 macOS（Apple 芯片）版 mpv，解压到 src-tauri/resources/mpv/，随 Mac 安装包分发（与 Windows 的 fetch-mpv.ps1 同一目录）。
# 用 mpv 官方 CI 构建（ad-hoc 签名、依赖库都在 mpv.app 里，自带 VapourSynth 滤镜），要求 macOS 15 及以上；
# 更低版本的系统上应用会跳过随包 mpv，改找用户自装的 mpv。
# 下载件按固定 SHA-256 校验，不符即中止。同时放入 mpv 许可证全文（GPL/LGPL 要求随二进制分发；
# FFmpeg、libass 等库的许可证见 mpv 源码 Copyright 文件）。
#
# 用法：scripts/fetch-mpv-macos.sh [--if-changed]
#   --if-changed：已放好同一版本时跳过（发版脚本用）。
# 升级 mpv：改下面的 MPV_VER 和各 SHA-256，scripts/build-vfi-runtime-macos.sh 里的 mpv 最好一起升。
set -euo pipefail

ROOT=${0:A:h:h}
MPV_VER=0.42.0
ZIP=mpv-v$MPV_VER-macos-15-arm.zip
ZIP_SHA=be1b8d2445e6880860869c080b8710dee189721f1fa4689840db6a2c10d7be69
# 许可证文件名 | SHA-256（与 build-vfi-runtime-macos.sh 一致）
LICENSES=(
  "Copyright|bfe9ee4cceabcb8ecbfadf208d04156f73d801e6a57369a5606bb8341e204a23"
  "LICENSE.GPL|edaef632cbb643e4e7a221717a6c441a4c1a7c918e6e4d56debc3d8739b233f6"
  "LICENSE.LGPL|72b672113d642cbb8ef5dcc76938db801983c56e50b1400ab930f1a64d6dc8d9"
)

RES=$ROOT/src-tauri/resources
DEST=$RES/mpv
# 版本标记放在 mpv/ 之外，不会被打进安装包
STAMP_FILE=$RES/.mpv-source
STAMP="macos|$ZIP_SHA|v$MPV_VER"
CACHE=$ROOT/third-party/mpv-dl-macos

if [[ ${1:-} == --if-changed && -x $DEST/mpv.app/Contents/MacOS/mpv && -f $STAMP_FILE && $(<$STAMP_FILE) == $STAMP ]]; then
  echo "mpv 已是固定版本，跳过下载：$DEST"
  exit 0
fi

sha() { shasum -a 256 "$1" | cut -c1-64; }
fetch() { # 地址 目标 期望SHA
  if [[ -f $2 && $(sha $2) == $3 ]]; then return; fi
  mkdir -p ${2:h}
  echo "下载 $1"
  curl -fsSL -o $2.part $1
  local got=$(sha $2.part)
  if [[ $got != $3 ]]; then rm -f $2.part; echo "SHA-256 不匹配：$1\n  期望 $3\n  实际 $got" >&2; exit 1; fi
  mv $2.part $2
}

fetch https://github.com/mpv-player/mpv/releases/download/v$MPV_VER/$ZIP $CACHE/$ZIP $ZIP_SHA
for spec in $LICENSES; do
  name=${spec%%|*}
  fetch https://raw.githubusercontent.com/mpv-player/mpv/v$MPV_VER/$name $CACHE/licenses/mpv-$name.txt ${spec#*|}
done

# 清空旧文件后解压，避免换版本时残留。官方 zip 里套着 mpv.tar.gz（保留了可执行权限与签名）
rm -f $STAMP_FILE
rm -rf $DEST
mkdir -p $DEST/licenses
tmp=$(mktemp -d)
trap 'rm -rf $tmp' EXIT
unzip -q $CACHE/$ZIP -d $tmp
tar -xzf $tmp/mpv.tar.gz -C $DEST
# 官方包里个别库是只读的：构建时 Tauri 要把资源复制进 target/ 并覆盖上一次的副本，只读文件会让复制失败
chmod -R u+w $DEST
[[ -x $DEST/mpv.app/Contents/MacOS/mpv ]] || { echo "压缩包中未找到 mpv.app" >&2; exit 1; }
cp $CACHE/licenses/*.txt $DEST/licenses/
codesign --verify --deep --strict $DEST/mpv.app
$DEST/mpv.app/Contents/MacOS/mpv --no-config --version | head -1

echo $STAMP > $STAMP_FILE
echo "完成：$DEST（$(du -sh $DEST | cut -f1)）"
