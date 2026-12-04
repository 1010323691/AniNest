#!/usr/bin/env bash
# 发布服务端版 Docker 镜像：在本机把源码同步到构建机（默认 NAS），在构建机上编译 amd64 镜像，
# 推送到 GHCR（版本号标签 + latest）。推送后删掉构建机上的本地标签，构建机上运行的 AniNest
# 也和其他用户一样，由更新器从 GHCR 拉取新镜像完成更新，不会被这次构建直接替换。
#
# 用法：scripts/docker-release.sh            # 构建并推送 Cargo.toml 里的版本
#       scripts/docker-release.sh --no-push  # 只构建，不推送（验证 Dockerfile 用）
#
# 首次使用前在构建机上登录 GHCR（token 只需 write:packages 权限）：
#   ssh nas 'docker login ghcr.io -u <GitHub 用户名>'
# 首次推送后到 GitHub「Packages → aninest → Package settings」把可见性改为 Public，别人才能免登录拉取。
#
# 可用环境变量覆盖：
#   BUILD_HOST  构建机的 ssh 主机名（默认 nas）
#   BUILD_DIR   构建机上的源码目录（默认 /volume1/docker/aninest/build）
#   IMAGE_REPO  镜像仓库（默认 ghcr.io/1010323691/aninest）
set -euo pipefail

BUILD_HOST=${BUILD_HOST:-nas}
BUILD_DIR=${BUILD_DIR:-/volume1/docker/aninest/build}
IMAGE_REPO=${IMAGE_REPO:-ghcr.io/1010323691/aninest}
PUSH=1
[[ ${1:-} == "--no-push" ]] && PUSH=0

cd "$(dirname "$0")/.."
# 版本号以 Cargo.toml 为准（与桌面版一致）
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' src-tauri/Cargo.toml | head -1)
if [[ -n $(git status --porcelain) ]]; then
  echo "提醒：工作区有未提交的改动，镜像会包含这些改动。" >&2
fi
REVISION=$(git rev-parse --short HEAD)

if [[ $PUSH == 1 ]] && ! ssh "$BUILD_HOST" 'grep -q "ghcr.io" ~/.docker/config.json 2>/dev/null'; then
  echo "构建机还没登录 GHCR，请先执行：ssh $BUILD_HOST 'docker login ghcr.io -u <GitHub 用户名>'" >&2
  exit 1
fi

echo "==> 同步源码到 $BUILD_HOST:$BUILD_DIR（v$VERSION，$REVISION）"
# 只传入库的文件（含未提交的改动与未忽略的新文件），解到新目录后整体替换，构建机上不会残留已删除的文件。
# third-party/（下载内核源码，不入库）沿用构建机上次的；fetch-deps.sh 变了就作废，缺了从本机补传或构建时下载。
DEPS_SUM=$(shasum scripts/fetch-deps.sh | cut -d' ' -f1)
git ls-files -z -c -o --exclude-standard | while IFS= read -r -d '' f; do [[ -e $f ]] && printf '%s\0' "$f"; done \
  | COPYFILE_DISABLE=1 tar --no-xattrs --null -T - -czf - | ssh "$BUILD_HOST" "set -e
  rm -rf '$BUILD_DIR.new' && mkdir -p '$BUILD_DIR.new' && tar -xzf - -C '$BUILD_DIR.new'
  if [ -d '$BUILD_DIR/third-party' ] && [ \"\$(cat '$BUILD_DIR/third-party/.fetch-deps.sum' 2>/dev/null)\" = '$DEPS_SUM' ]; then
    mv '$BUILD_DIR/third-party' '$BUILD_DIR.new/'
  fi
  rm -rf '$BUILD_DIR' && mv '$BUILD_DIR.new' '$BUILD_DIR'"
if ! ssh "$BUILD_HOST" "[ -d '$BUILD_DIR/third-party' ]" && [[ -d third-party/boost && -d third-party/libtorrent ]]; then
  echo "==> 上传下载内核源码 third-party/"
  COPYFILE_DISABLE=1 tar --no-xattrs -czf - third-party | ssh "$BUILD_HOST" "tar -xzf - -C '$BUILD_DIR' && echo '$DEPS_SUM' > '$BUILD_DIR/third-party/.fetch-deps.sum'"
fi

TAGS="-t $IMAGE_REPO:$VERSION -t $IMAGE_REPO:latest"
echo "==> 在 $BUILD_HOST 上构建 linux/amd64 镜像（首次约 10–20 分钟）"
ssh "$BUILD_HOST" "cd '$BUILD_DIR' && DOCKER_BUILDKIT=1 docker build --platform linux/amd64 \
  --label org.opencontainers.image.source=https://github.com/1010323691/AniNest \
  --label org.opencontainers.image.version=$VERSION \
  --label org.opencontainers.image.revision=$REVISION \
  $TAGS ."

if [[ $PUSH == 0 ]]; then
  echo "==> 已构建 $IMAGE_REPO:$VERSION（未推送）"
  exit 0
fi

echo "==> 推送到 $IMAGE_REPO"
ssh "$BUILD_HOST" "docker push $IMAGE_REPO:$VERSION && docker push $IMAGE_REPO:latest"
# 只去掉标签：运行中的容器不受影响，构建缓存保留；之后由更新器从 GHCR 拉取
ssh "$BUILD_HOST" "docker image rm $IMAGE_REPO:$VERSION $IMAGE_REPO:latest >/dev/null" || true
echo "==> 完成：$IMAGE_REPO:$VERSION 与 latest 已推送。装了更新器的服务器会在下次检查时自动更新。"
