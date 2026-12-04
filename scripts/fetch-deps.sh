#!/usr/bin/env bash
# 获取下载内核的第三方源码到 third-party/（不入库，见 ADR 0003）：
#   - libtorrent-rasterbar：固定标签 + 提交哈希
#   - Boost：只取头文件，固定版本 + SHA-256
# macOS / Linux / Windows(Git Bash) 通用；已存在且校验通过则跳过。
set -euo pipefail

LT_TAG="v2.0.16"
LT_COMMIT="0a49da5d07a961b8f3e423a3a2ca83517ad8b37d"
BOOST_VER="1.89.0"
BOOST_SHA256="9de758db755e8330a01d995b0a24d09798048400ac25c03fc5ea9be364b13c93"

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TP="$ROOT/third-party"
mkdir -p "$TP"

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

# libtorrent
LT="$TP/libtorrent"
if [ ! -d "$LT/.git" ]; then
  git clone --depth 1 --branch "$LT_TAG" https://github.com/arvidn/libtorrent.git "$LT"
fi
actual="$(git -C "$LT" rev-parse HEAD)"
if [ "$actual" != "$LT_COMMIT" ]; then
  echo "libtorrent 提交不符：期望 $LT_COMMIT，实际 $actual" >&2
  exit 1
fi
git -C "$LT" submodule update --init --depth 1 deps/try_signal
echo "libtorrent $LT_TAG 已就绪"

# Boost 头文件
BOOST="$TP/boost"
if [ ! -f "$BOOST/boost/version.hpp" ]; then
  name="boost_${BOOST_VER//./_}"
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT
  curl -fL --retry 3 -o "$tmp/$name.tar.gz" "https://archives.boost.io/release/$BOOST_VER/source/$name.tar.gz"
  got="$(sha256 "$tmp/$name.tar.gz")"
  if [ "$got" != "$BOOST_SHA256" ]; then
    echo "Boost 校验失败：期望 $BOOST_SHA256，实际 $got" >&2
    exit 1
  fi
  tar -xzf "$tmp/$name.tar.gz" -C "$tmp" "$name/boost" "$name/LICENSE_1_0.txt"
  rm -rf "$BOOST"
  mkdir -p "$BOOST"
  mv "$tmp/$name/boost" "$tmp/$name/LICENSE_1_0.txt" "$BOOST/"
fi
echo "Boost $BOOST_VER 头文件已就绪"
