# AniNest 服务端版镜像（NAS / Docker 网页访问）。
# 构建：docker build -t aninest:latest .
# 下载内核源码：构建上下文里有 third-party/（scripts/fetch-deps.sh 获取）时直接使用，没有则在构建时获取。

FROM node:22-bookworm-slim AS web
WORKDIR /app
COPY package.json package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY index.html vite.config.ts tsconfig.json tsconfig.node.json ./
COPY public public
COPY src src
RUN npm run build

FROM rust:1-bookworm AS server
WORKDIR /build
# 带上脚本是为了让通配符至少匹配一个文件：没有 third-party/ 时 COPY 也不会失败
COPY scripts/fetch-deps.sh third-party* third-party/
RUN [ -f third-party/boost/boost/version.hpp ] && [ -f third-party/libtorrent/include/libtorrent/version.hpp ] \
    || (mkdir -p scripts && mv third-party/fetch-deps.sh scripts/ && bash scripts/fetch-deps.sh)
COPY src-tauri src-tauri
WORKDIR /build/src-tauri
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/build/src-tauri/target \
    cargo build --release --locked --no-default-features --features server --bin aninest-server \
    && cp target/release/aninest-server /usr/local/bin/aninest-server
# 第三方许可证清单在构建时生成（不入库）：需要 cargo 依赖源码与界面的 node_modules
COPY --from=web /usr/local/bin/node /usr/local/bin/node
COPY --from=web /app/node_modules /build/node_modules
COPY package.json package-lock.json /build/
COPY scripts/fetch-deps.sh scripts/third-party-licenses.mjs /build/scripts/
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    node /build/scripts/third-party-licenses.mjs

FROM debian:bookworm-slim
# ffmpeg：网页版抽取 MKV 内封字幕与字体附件；文泉驿微米黑：ASS 字幕的中文后备字体（见 src-tauri/src/web_subtitles.rs）
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tzdata libstdc++6 curl \
       ffmpeg fonts-wqy-microhei \
    && rm -rf /var/lib/apt/lists/*
COPY --from=server /usr/local/bin/aninest-server /usr/local/bin/aninest-server
COPY --from=web /app/dist /app/web
COPY LICENSE /usr/share/doc/aninest/
COPY --from=server /build/THIRD_PARTY_LICENSES.txt /usr/share/doc/aninest/
# /config：数据库、设置与日志；/data：下载目录与媒体库（同一挂载点，整理时才能硬链接不占双份空间）
ENV ANINEST_DATA_DIR=/config \
    ANINEST_MEDIA_DIR=/data \
    ANINEST_WEB_DIR=/app/web \
    ANINEST_BIND=0.0.0.0:8686 \
    ANINEST_BT_PORT=6881 \
    ANINEST_IMAGE=ghcr.io/1010323691/aninest:latest \
    TZ=Asia/Shanghai
VOLUME ["/config", "/data"]
EXPOSE 8686 6881/tcp 6881/udp
# /api/health 不需要登录：检查数据库与下载内核
HEALTHCHECK --interval=60s --timeout=5s --start-period=30s \
    CMD curl -fs -o /dev/null http://127.0.0.1:8686/api/health || exit 1
CMD ["aninest-server"]
