# 部署方式

AniNest 有两种运行形态，功能一致，共用同一套后端与界面：

| 形态 | 适用 | 界面 | 播放 |
|---|---|---|---|
| 桌面版 | Windows、macOS 个人电脑 | 应用窗口（Tauri） | 内置 mpv 独立窗口 |
| 服务端版 | NAS（绿联、群晖、威联通等）、家里常开的电脑、任意装了 Docker 的 Windows / macOS / Linux | 浏览器访问 `http://<主机地址>:8686` | 浏览器直接播放；浏览器不支持的编码可复制播放链接交给 VLC / mpv / Infuse |

桌面版的构建与发布见 [release.md](release.md)，Windows 桌面版的完整说明（构建、安装、配置、排错）见 [windows.md](windows.md)。下面是服务端版。

## Docker 部署（推荐）

1. 获取源码，并在项目根目录准备下载内核源码（可省略，省略时构建过程会自动下载）：

   ```bash
   scripts/fetch-deps.sh
   ```

2. 进入 `deploy/`，复制配置模板并按需修改：

   ```bash
   cd deploy && cp .env.example .env
   ```

   | 变量 | 默认 | 说明 |
   |---|---|---|
   | `WEB_PORT` | 8686 | 网页端口 |
   | `BT_PORT` | 6881 | BT 监听端口（tcp + udp），路由器转发后下载更快 |
   | `PASSWORD` | 空 | 访问密码（浏览器弹窗输入，用户名任意）。要从外网访问时务必设置 |
   | `PUID` / `PGID` | 1000 / 100 | 运行用户，生成的文件归属该用户 |
   | `CONFIG_DIR` | `./config` | 数据库、设置、日志 |
   | `MEDIA_DIR` | `./media` | 媒体根目录，其下自动建 `Downloads`（下载中）与 `Anime`（整理好的番剧） |

3. 构建并启动（首次构建要编译下载内核，约 10–20 分钟）：

   ```bash
   docker compose up -d --build
   ```

4. 浏览器打开 `http://<主机地址>:8686`，先到「设置 → 资源站」粘贴资源站链接添加（程序不内置资源站，详见 README）。

升级：拉取新源码后再执行一次 `docker compose up -d --build`；数据在 `CONFIG_DIR` 与 `MEDIA_DIR`，不受重建影响。

### 资源库目录怎么放

- 下载目录与媒体库必须在**同一个挂载点**下（默认都在 `MEDIA_DIR` 里）。整理入库用硬链接，不占双份空间，做种也不受影响；分开挂载会退化成复制。
- 想让番剧出现在 NAS 的视频共享目录、让 Jellyfin / Emby / Plex 一起刮削，把 `MEDIA_DIR` 指向该共享目录下的一个子目录即可，媒体库目录 `Anime` 按「番名 (年份)/Season 01/番名 - S01E01」命名（续作在同一番剧目录的 `Season 02` 等子目录），各类媒体服务器都能识别。
- 已有的番剧文件夹可以在「媒体库 → 导入」里登记（原地登记，不移动文件）；容器里看到的是挂载后的路径，要导入的目录需要挂载进容器。

### 网页版与桌面版的差异

- 「打开目录」「开机启动」「关闭时留在托盘」只在桌面版出现。
- 选择目录时浏览的是服务器（容器内）的目录。
- 浏览器能播放 H.264 / AAC 的 MP4 与多数 MKV；HEVC、内封 ASS 字幕等浏览器不支持的情况，点「复制播放链接」用外部播放器打开（链接支持拖动进度）。
- 设置了 `PASSWORD` 时，外部播放器的链接写成 `http://任意用户名:密码@主机:8686/api/media/<ID>`。
- 删除媒体文件、洗版换下的旧文件移到媒体库下的 `.aninest-trash/<时间>/`，30 天后自动清除，期间可以手动恢复。
- 经反向代理访问时需保留原始 `Host` 请求头（Nginx：`proxy_set_header Host $http_host;`）：服务端拒绝 `Origin` 与 `Host` 不一致的写请求，防止其他网页借浏览器操作 AniNest。

## 不用 Docker 直接运行

macOS / Linux / Windows 都可以直接编译运行服务端版（需要 Rust 与 Node.js）：

```bash
scripts/fetch-deps.sh
npm ci && npm run build
cd src-tauri && cargo build --release --no-default-features --features server --bin aninest-server
ANINEST_WEB_DIR=../dist ./target/release/aninest-server
```

环境变量：`ANINEST_BIND`（默认 `0.0.0.0:8686`）、`ANINEST_PASSWORD`、`ANINEST_DATA_DIR`（数据目录）、`ANINEST_MEDIA_DIR`（媒体根目录）、`ANINEST_WEB_DIR`（网页文件目录）。
