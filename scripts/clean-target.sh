#!/usr/bin/env bash
# 清理 src-tauri/target 里积累的 Rust 编译缓存。
#
# Cargo 不会删除旧产物：每次改代码后跑 test / clippy / check / tauri dev，
# 都会在 target/debug 下留下一份新的增量缓存和二进制，旧的一直保留，
# 时间一长就会涨到几十 GB。真正影响编译速度的只有最新那一份，旧的可以安全删除。
#
# 用法：
#   scripts/clean-target.sh            # target 超过阈值（默认 15G）才清理 debug
#   scripts/clean-target.sh --force    # 不看阈值，直接清理 debug
#   scripts/clean-target.sh --all      # 连 release 一起清理（release/bundle 里的安装包也会被删）
#   CLEAN_TARGET_LIMIT_GB=20 scripts/clean-target.sh   # 自定义阈值
#
# 清理后第一次编译会把依赖重新编一遍（几分钟），之后恢复增量编译速度。
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TARGET="$ROOT/src-tauri/target"
LIMIT_GB="${CLEAN_TARGET_LIMIT_GB:-15}"
MODE="auto"
case "${1:-}" in
  --force) MODE="force" ;;
  --all) MODE="all" ;;
  "") ;;
  *) echo "未知参数：$1" >&2; exit 2 ;;
esac

if [ ! -d "$TARGET" ]; then
  echo "没有 $TARGET，无需清理"
  exit 0
fi

size_kb() { du -sk "$1" 2>/dev/null | cut -f1; }
human() { du -sh "$1" 2>/dev/null | cut -f1; }

before_kb="$(size_kb "$TARGET")"
before_h="$(human "$TARGET")"
limit_kb=$((LIMIT_GB * 1024 * 1024))

if [ "$MODE" = "auto" ] && [ "$before_kb" -lt "$limit_kb" ]; then
  echo "target 当前 $before_h，未超过 ${LIMIT_GB}G，跳过清理"
  exit 0
fi

if [ "$MODE" = "all" ]; then
  if [ -d "$TARGET/release/bundle" ]; then
    echo "提示：将删除 release/bundle 下的安装包"
  fi
  rm -rf "$TARGET"
else
  # 只清 debug（tauri dev、cargo test/clippy/check 的产物），保留 release
  rm -rf "$TARGET/debug"
fi

after_h="$(human "$TARGET" || true)"
echo "已清理：$before_h -> ${after_h:-0B}"
