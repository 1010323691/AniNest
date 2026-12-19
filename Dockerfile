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
# 云服务地址（ADR 0012，公开地址，不是秘密）：发版脚本传入；为空时不接入云服务
ARG ANINEST_CLOUD_URL=""
# 弹弹play凭据（远端弹幕，ADR 0011）经 BuildKit secret 传入编译，不留在构建历史与仓库里；凭据会编进程序，不是保密手段。没传时远端弹幕不可用
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/build/src-tauri/target \
    --mount=type=secret,id=dandanplay_app_id \
    --mount=type=secret,id=dandanplay_app_secret \
    ANINEST_DANDANPLAY_APP_ID="$(cat /run/secrets/dandanplay_app_id 2>/dev/null || true)" \
    ANINEST_DANDANPLAY_APP_SECRET="$(cat /run/secrets/dandanplay_app_secret 2>/dev/null || true)" \
    ANINEST_CLOUD_URL="$ANINEST_CLOUD_URL" \
    cargo build --release --locked --no-default-features --features server --bin aninest-server \
    && cp target/release/aninest-server /usr/local/bin/aninest-server
# 第三方许可证清单在构建时生成（不入库）：需要 cargo 依赖源码与界面的 node_modules
COPY --from=web /usr/local/bin/node /usr/local/bin/node
COPY --from=web /app/node_modules /build/node_modules
COPY package.json package-lock.json /build/
COPY scripts/fetch-deps.sh scripts/third-party-licenses.mjs /build/scripts/
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    node /build/scripts/third-party-licenses.mjs

# 精简的 ffmpeg：Safari 解不了的音轨（DTS、TrueHD、MP3 等）转成 AAC 用（见 src-tauri/src/audio_transcode.rs）。
# 只编进 MKV 解封装、音频解码和 AAC 编码，没有任何视频编解码，约几 MB；按 LGPL 构建（不开 --enable-gpl / --enable-nonfree）。
# 改版本或选项时同步 scripts/third-party-licenses.mjs 里的 FFMPEG_NOTICE
FROM debian:bookworm-slim AS ffmpeg
ARG FFMPEG_VER=8.1.4
ARG FFMPEG_SHA256=8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl xz-utils gcc make libc6-dev nasm \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
RUN curl -fL --retry 3 -o ffmpeg.tar.xz "https://ffmpeg.org/releases/ffmpeg-${FFMPEG_VER}.tar.xz" \
    && echo "${FFMPEG_SHA256}  ffmpeg.tar.xz" | sha256sum -c - \
    && tar -xf ffmpeg.tar.xz --strip-components=1 \
    && ./configure --disable-everything --disable-autodetect --disable-doc --disable-debug \
       --disable-ffplay --disable-ffprobe --disable-network --disable-avdevice --disable-swscale --enable-small \
       --enable-protocol=file,pipe --enable-demuxer=matroska --enable-muxer=adts --enable-encoder=aac \
       --enable-decoder=dca,truehd,mlp,mp3,mp3float,mp2,mp1,vorbis,alac,wmav2,aac,ac3,eac3,flac,opus \
       --enable-decoder=pcm_s16le,pcm_s24le,pcm_s32le,pcm_f32le,pcm_s16be,pcm_s24be,pcm_u8 \
       --enable-parser=dca,mlp,mpegaudio,vorbis,aac,ac3,flac,opus \
       --enable-filter=aresample,aformat,anull \
    && make -j"$(nproc)" ffmpeg \
    && strip ffmpeg \
    && ./ffmpeg -hide_banner -version

FROM debian:bookworm-slim
# 文泉驿微米黑：ASS 字幕的中文后备字体（见 src-tauri/src/web_subtitles.rs）。MKV 内封字幕由程序自己解析，不需要 ffmpeg
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tzdata libstdc++6 curl \
       fonts-wqy-microhei \
    && rm -rf /var/lib/apt/lists/*
COPY --from=server /usr/local/bin/aninest-server /usr/local/bin/aninest-server
COPY --from=web /app/dist /app/web
COPY LICENSE /usr/share/doc/aninest/
COPY --from=server /build/THIRD_PARTY_LICENSES.txt /usr/share/doc/aninest/
COPY --from=ffmpeg /src/ffmpeg /usr/local/bin/ffmpeg
COPY --from=ffmpeg /src/COPYING.LGPLv2.1 /usr/share/doc/aninest/FFMPEG_COPYING.LGPLv2.1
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
