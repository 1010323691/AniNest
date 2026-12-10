#!/usr/bin/env bash
# 升级演练：用 NAS 上的真实数据在本机跑一遍新版本启动时的自动迁移（数据库迁移、资源重新解析、系列解析、媒体库整理），
# 检查有没有丢文件、挪错位置，并报告剧场版等单集番升级后会新下载哪些资源。不改动 NAS 上的任何东西。
#
#   scripts/upgrade-rehearsal.sh [工作目录]
#
# 做法：在 NAS 上用 sqlite 备份出一致的数据库快照拉回本机；按媒体库目录树造同名假文件（内容为路径本身，不拷视频）；
# 把数据库里的 /data/... 路径换成本机假库的路径；然后运行 src-tauri/src/rehearsal.rs 里的演练。
# 环境变量：NAS_HOST（默认 nas）、NAS_DATA（容器里 /data 对应的 NAS 目录）、NAS_DB（NAS 上的数据库）
set -euo pipefail

NAS_HOST=${NAS_HOST:-nas}
NAS_DATA=${NAS_DATA:-/volume1/@home/1010323691/视频库/AniNest}
NAS_DB=${NAS_DB:-/volume1/docker/aninest/config/database/aninest.db}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
WORK=${1:-$(mktemp -d "${TMPDIR:-/tmp}/aninest-rehearsal.XXXXXX")}
mkdir -p "$WORK"
DATA="$WORK/data"
DB="$WORK/aninest.db"
rm -rf "$DATA" "$DB" "$DB-wal" "$DB-shm"

echo "== 拉取数据库快照 =="
REMOTE_SNAP="/tmp/aninest-rehearsal-$$.db"
ssh "$NAS_HOST" "sqlite3 '$NAS_DB' \".backup '$REMOTE_SNAP'\""
ssh "$NAS_HOST" "cat '$REMOTE_SNAP'; rm -f '$REMOTE_SNAP'" > "$DB"
echo "数据库 $(du -h "$DB" | cut -f1)"

echo "== 按目录树造假文件 =="
ssh "$NAS_HOST" "cd '$NAS_DATA' && find . -type f ! -path './.Trash-*' ! -name '.DS_Store' -printf '%P\n'" > "$WORK/tree.txt"
python3 - "$DATA" "$WORK/tree.txt" <<'PY'
import os, sys
data, tree = sys.argv[1], sys.argv[2]
n = 0
for rel in open(tree, encoding="utf-8").read().splitlines():
    if not rel:
        continue
    path = os.path.join(data, rel)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        f.write(rel)  # 内容各不相同：整理时按内容判断是否同一文件
    n += 1
print(f"{n} 个文件")
PY

echo "== 路径换成本机假库 =="
sqlite3 "$DB" <<SQL
UPDATE media_file SET path = '$DATA' || substr(path, 6) WHERE path LIKE '/data/%';
UPDATE media_move SET old_path = '$DATA' || substr(old_path, 6) WHERE old_path LIKE '/data/%';
UPDATE media_move SET new_path = '$DATA' || substr(new_path, 6) WHERE new_path LIKE '/data/%';
UPDATE download_task SET save_path = '$DATA' || substr(save_path, 6) WHERE save_path LIKE '/data/%';
UPDATE app_settings SET value = replace(value, '"/data/', '"$DATA/') WHERE value LIKE '%"/data/%';
SQL
LIBRARY=$(sqlite3 "$DB" "SELECT json_extract(value, '\$.storage.libraryDir') FROM app_settings WHERE json_valid(value) AND json_extract(value, '\$.storage.libraryDir') IS NOT NULL LIMIT 1")
echo "媒体库 $LIBRARY"

echo "== 运行演练 =="
cd "$ROOT/src-tauri"
REHEARSAL_DB="$DB" REHEARSAL_LIBRARY="$LIBRARY" cargo test --lib rehearsal -- --ignored --nocapture 2>&1 | tee "$WORK/report.txt" | grep -v -E '^(running|test |\s*Compiling|\s*Finished|\s*Running)'
grep -q "演练通过" "$WORK/report.txt" && echo "报告：$WORK/report.txt"
