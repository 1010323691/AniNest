#!/usr/bin/env bash
# 发布服务端版 Docker 镜像：在本机把源码同步到构建机（默认 NAS），在构建机上编译 amd64 镜像，
# 推送到 GHCR（版本号标签 + latest）。推送后删掉构建机上的本地标签，构建机上运行的 AniNest
# 也和其他用户一样，在网页上看到新版本弹窗、点「立即更新」后由更新器从 GHCR 拉取，不会被这次构建直接替换。
#
# 用法：scripts/docker-release.sh            # 构建并推送 Cargo.toml 里的版本
#       scripts/docker-release.sh --no-push  # 只构建，不推送（验证 Dockerfile 用）
#       scripts/docker-release.sh --tag test # 只推送这一个标签（测试更新流程用，不动版本号标签和 latest）
#         测试时让服务器跟随 :test，先推当前版本，再临时把 Cargo.toml 的 version 调高（不提交）推第二次
#
# 首次使用前在构建机上登录 GHCR（token 只需 write:packages 权限）：
#   ssh -t nas 'docker login ghcr.io -u <GitHub 用户名>'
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
ONLY_TAG=
if [[ $# == 1 && ${1:-} == --no-push ]]; then
  PUSH=0
elif [[ $# == 2 && ${1:-} == --tag ]]; then
  ONLY_TAG=$2
  if [[ ! $ONLY_TAG =~ ^[a-zA-Z0-9_][a-zA-Z0-9_.-]{0,127}$ || $ONLY_TAG == latest ]]; then
    echo "请指定有效的测试标签，不能使用 latest。" >&2
    exit 1
  fi
elif [[ $# != 0 ]]; then
  echo "用法：bash scripts/docker-release.sh [--no-push | --tag <测试标签>]" >&2
  exit 1
fi

cd "$(dirname "$0")/.."
# 版本号以 Cargo.toml 为准（与桌面版一致）
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' src-tauri/Cargo.toml | head -1)
if [[ -z $VERSION || $ONLY_TAG == "$VERSION" ]]; then
  echo "请检查 Cargo.toml 版本号，测试标签不能与发布版本相同。" >&2
  exit 1
fi
if [[ -n $(git status --porcelain) ]]; then
  echo "提醒：工作区有未提交的改动，镜像会包含这些改动。" >&2
fi
REVISION=$(git rev-parse --short HEAD)

if [[ $PUSH == 1 ]] && ! ssh "$BUILD_HOST" 'grep -q "ghcr.io" ~/.docker/config.json 2>/dev/null'; then
  echo "构建机还没登录 GHCR，请先执行：ssh -t ${BUILD_HOST} 'docker login ghcr.io -u <GitHub 用户名>'" >&2
  exit 1
fi

# 在推送版本标签前检查远端改标所需的插件，避免只发布一半。
if [[ $PUSH == 1 && -z $ONLY_TAG ]] && ! ssh "$BUILD_HOST" 'docker buildx imagetools create --help >/dev/null'; then
  echo "请检查构建机是否支持 docker buildx imagetools create。" >&2
  exit 1
fi

echo "==> 同步源码到 ${BUILD_HOST}:${BUILD_DIR}（v${VERSION}，${REVISION}）"
# 只传入库的文件（含未提交的改动与未忽略的新文件），解到新目录后整体替换，构建机上不会残留已删除的文件。
# third-party/（下载内核源码，不入库）沿用构建机上次的；fetch-deps.sh 变了就作废，缺了从本机补传或构建时下载。
DEPS_SUM=$(shasum scripts/fetch-deps.sh | cut -d' ' -f1)
git ls-files -z -c -o --exclude-standard |
  while IFS= read -r -d '' f; do
    if [[ -e $f ]]; then printf '%s\0' "$f"; fi
  done |
  COPYFILE_DISABLE=1 tar --no-xattrs --null -T - -czf - | ssh "$BUILD_HOST" "set -e
  rm -rf '$BUILD_DIR.new'
  mkdir -p '$BUILD_DIR.new'
  tar -xzf - -C '$BUILD_DIR.new'
  if [ -d '$BUILD_DIR/third-party' ] && [ \"\$(cat '$BUILD_DIR/third-party/.fetch-deps.sum' 2>/dev/null)\" = '$DEPS_SUM' ]; then
    mv '$BUILD_DIR/third-party' '$BUILD_DIR.new/'
  fi
  rm -rf '$BUILD_DIR' && mv '$BUILD_DIR.new' '$BUILD_DIR'"
if ! ssh "$BUILD_HOST" "[ -d '$BUILD_DIR/third-party' ]" && [[ -d third-party/boost && -d third-party/libtorrent ]]; then
  echo "==> 上传下载内核源码 third-party/"
  COPYFILE_DISABLE=1 tar --no-xattrs -czf - third-party | ssh "$BUILD_HOST" "tar -xzf - -C '$BUILD_DIR' && echo '$DEPS_SUM' > '$BUILD_DIR/third-party/.fetch-deps.sum'"
fi

if [[ -n $ONLY_TAG ]]; then
  BUILD_REF="$IMAGE_REPO:$ONLY_TAG"
else
  # 不在本地打 :latest，避免顶掉同机运行中容器的 :latest 标签导致 Watchtower 报 No such image
  BUILD_REF="$IMAGE_REPO:$VERSION"
fi
# 弹弹play凭据经 ssh 标准输入写到构建机的临时目录（仅本人可读），以 BuildKit secret 传给编译，构建后删除
SECRET_ARGS=""
if [[ -n ${ANINEST_DANDANPLAY_APP_ID:-} && -n ${ANINEST_DANDANPLAY_APP_SECRET:-} ]]; then
  SECRET_DIR=$(ssh "$BUILD_HOST" 'umask 077 && mktemp -d')
  cleanup_secrets() { ssh "$BUILD_HOST" "rm -rf '$SECRET_DIR'" || true; }
  trap cleanup_secrets EXIT
  printf '%s' "$ANINEST_DANDANPLAY_APP_ID" | ssh "$BUILD_HOST" "umask 077 && cat > '$SECRET_DIR/id'"
  printf '%s' "$ANINEST_DANDANPLAY_APP_SECRET" | ssh "$BUILD_HOST" "umask 077 && cat > '$SECRET_DIR/secret'"
  SECRET_ARGS="--secret id=dandanplay_app_id,src=$SECRET_DIR/id --secret id=dandanplay_app_secret,src=$SECRET_DIR/secret"
else
  echo "注意：未设置 ANINEST_DANDANPLAY_APP_ID / ANINEST_DANDANPLAY_APP_SECRET，镜像不含远端弹幕。" >&2
fi
# 云服务地址是公开地址，作为构建参数传入（ADR 0012）
CLOUD_ARGS=""
if [[ -n ${ANINEST_CLOUD_URL:-} ]]; then
  if [[ ! $ANINEST_CLOUD_URL =~ ^https://[A-Za-z0-9.:/_-]+$ ]]; then
    echo "ANINEST_CLOUD_URL 必须是 https:// 地址。" >&2
    exit 1
  fi
  CLOUD_ARGS="--build-arg ANINEST_CLOUD_URL=$ANINEST_CLOUD_URL"
else
  echo "注意：未设置 ANINEST_CLOUD_URL，镜像不接入 AniNest 云服务。" >&2
fi
echo "==> 在 $BUILD_HOST 上构建 linux/amd64 镜像（首次约 10–20 分钟）"
ssh "$BUILD_HOST" "cd '$BUILD_DIR' && DOCKER_BUILDKIT=1 docker build --platform linux/amd64 $SECRET_ARGS $CLOUD_ARGS \
  --label org.opencontainers.image.source=https://github.com/1010323691/AniNest \
  --label org.opencontainers.image.version=$VERSION \
  --label org.opencontainers.image.revision=$REVISION \
  -t '$BUILD_REF' ."

if [[ $PUSH == 0 ]]; then
  echo "==> 已构建 ${BUILD_REF}（未推送）"
  exit 0
fi

echo "==> 推送 $BUILD_REF"
ssh "$BUILD_HOST" "docker push '$BUILD_REF'"
PUBLISHED=$BUILD_REF
if [[ -z $ONLY_TAG ]]; then
  echo "==> 远端更新 $IMAGE_REPO:latest"
  ssh "$BUILD_HOST" "docker buildx imagetools create -t '$IMAGE_REPO:latest' '$BUILD_REF'"
  PUBLISHED="${BUILD_REF} 与 ${IMAGE_REPO}:latest"
fi
# 只去掉本次构建标签：运行中的容器及其 :latest（含 RepoDigest）不受影响，构建缓存保留；之后由更新器从 GHCR 拉取
if ! ssh "$BUILD_HOST" "docker image rm '$BUILD_REF' >/dev/null"; then
  echo "警告：请检查构建机是否仍保留本地标签 ${BUILD_REF}。" >&2
fi
echo "==> 完成：已推送 ${PUBLISHED}（v${VERSION}）。"
