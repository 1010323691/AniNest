# NAS / Docker 部署

**简体中文** · [English](deploy.en.md) · [文档首页](../README.md)

为多台设备共享追番、文件和进度，在 NAS 或常开的电脑上部署服务端。手机用浏览器登录，电脑也可用[桌面远程模式](#使用-windows--macos-桌面端远程连接)。[Android 独立版](android.md) 单独保存记录。

## Docker 部署（推荐）

镜像发布在 GHCR：`ghcr.io/1010323691/aninest`（linux/amd64），不用自己编译。

1. 新建一个目录，放入仓库里 [`deploy/`](../../deploy/) 下的 `docker-compose.yml` 与 `.env.example`，把后者复制为 `.env` 并按需修改：

   | 变量 | 默认 | 说明 |
   |---|---|---|
   | `WEB_PORT` | 8686 | 网页端口 |
   | `BT_PORT` | 6881 | BT 监听端口（tcp + udp），容器内外使用同一个端口；端口转发有助于连接更多节点，下载页会显示端口是否可从外网访问 |
   | `PUID` / `PGID` | 1000 / 100 | 运行用户，生成的文件归属该用户；**必须与 `MEDIA_DIR` 媒体库目录属主一致**，否则整理入库或取消追番删除文件时会报权限不足 |
   | `CONFIG_DIR` | `./config` | 数据库、设置、日志 |
   | `MEDIA_DIR` | `./media` | 媒体根目录，其下自动建 `Downloads`（下载中）与 `Anime`（整理好的番剧） |
   | `IMAGE` | `ghcr.io/1010323691/aninest:latest` | 镜像；写成带版本号的标签（如 `:0.2.0`）即固定在该版本 |
   | `UPDATER_TOKEN` | `aninest-updater` | AniNest 调用更新器的口令。**请改成随机字符串**（如 `openssl rand -hex 16` 的输出）；仍是默认值时启动日志会提醒 |

2. 启动：

   ```bash
   docker compose up -d
   ```

3. 打开 `http://<主机地址>:8686`，首次设置访问密码，再按[首次启动引导](getting-started.md#首次启动引导)配置目录、资源站和网络。

默认镜像跟随正式版。引导中选择[在线追番](online.md)即可跳过目录设置。网页或远程端切换模式会影响整个服务端，暂停资源库下载。切回前确认 `MEDIA_DIR` 可写。

> [!WARNING]
> 需要从外网访问时，优先通过 VPN 或反向代理，不要直接把端口暴露到公网。

### 更新

和桌面版一样：网页打开后、之后每 6 小时检查一次新版本（左侧导航栏底部的「检查更新」也能手动检查），发现新版本会弹窗展示更新内容，点「立即更新」才更新。

- 一键更新靠 compose 里的更新器容器 `aninest-updater`（[Watchtower 社区维护版](https://github.com/nicholas-fedor/watchtower)，HTTP API 模式）：它不会自己定时更新，只在 AniNest 请求时拉取新镜像、按原配置重建 AniNest 容器并删除旧镜像；只管带 `aninest` 范围标签的容器，NAS 上的其他容器不受影响；不开放端口。
- 配置与媒体都在挂载目录里，重建容器不影响数据；下载任务在重启后自动续传。服务恢复后页面自动刷新，并弹出「更新内容」。
- 不想用更新器：删掉 compose 里的 `updater` 段与 `ANINEST_UPDATER_*` 两行，弹窗会改为提示手动执行 `docker compose pull && docker compose up -d`。群晖 Container Manager、威联通 Container Station、Unraid 等也可以直接用自带界面的「更新镜像」。
- 检查的是 `IMAGE` 这个标签在 GHCR 上指向的镜像版本：默认 `latest` 跟随正式版。
- 回滚：把 `.env` 的 `IMAGE` 改成旧版本号（如 `ghcr.io/1010323691/aninest:0.2.0`）后 `docker compose up -d`；固定版本号期间不会再提示更新。

### 从源码构建

需要改代码或在非 amd64 机器（如 ARM 的 NAS）上运行时，可以自己构建（首次要编译下载内核，约 10–20 分钟）：

```bash
scripts/fetch-deps.sh          # 可省略，省略时构建过程会自动下载
cd deploy
[ -f .env ] || cp .env.example .env
docker compose -f docker-compose.yml -f docker-compose.build.yml up -d --build
```

自己构建的镜像不检查更新、也不归更新器管；升级时拉取新源码，在 `deploy/` 目录重新运行最后一条构建命令。

### 资源库目录怎么放

- 下载目录与媒体库必须在**同一个挂载点**下（默认都在 `MEDIA_DIR` 里）。整理入库用硬链接，不占双份空间，做种也不受影响；分开挂载会退化成复制。
- 想让番剧出现在 NAS 的视频共享目录、让 Jellyfin / Emby / Plex 一起刮削，把 `MEDIA_DIR` 指向该共享目录下的一个子目录即可，媒体库目录 `Anime` 的命名规则见 [整理入库](library.md)，各类媒体服务器都能识别。
- 已有的番剧文件夹可以在「我的番剧 → 导入本地番剧」里登记（原地登记，不移动文件）；容器里看到的是挂载后的路径，要导入的目录需要挂载进容器。

### 网页版与桌面版的差异

- 「打开目录」「开机启动」「关闭时留在托盘」只在桌面版出现。
- 选择目录时浏览的是服务器（容器内）的目录。
- 在「设置 → AniNest 账号」可以登录账号，同步追番和进度、查看云端弹幕。整台服务器共用一个账号，见[服务端上的账号](data.md#服务端上的账号)。
- [播放兼容性](online.md#平台限制)取决于文件与浏览器。首次读取 MKV 内封字幕后会缓存到 `/config/cache/subtitles`，可用 `ANINEST_SUB_FONT=<字体家族名>=<字体文件路径>` 指定后备字体。
- 网页登录后用会话 Cookie（30 天），可在设置页退出登录或修改密码。「复制播放链接」给出带签名的链接，外部播放器无需密码，7 天内有效，修改密码后全部失效。
- 访问密码只在网页上设置：首次打开网页时设置（存哈希），之后在设置页修改；登录失败 5 次锁定该 IP 15 分钟。旧版 `.env` 里的 `PASSWORD`（`ANINEST_PASSWORD`）已停用：沿用旧的 compose 只更新镜像时，第一次启动如还没有网页密码，会把它导入为网页密码（之后请从 `.env` 和 compose 里删掉）；新版 compose 不再传这个变量，换用新 compose 前请先用旧密码登录一次（导入完成），否则首次打开网页时要立即设置新密码。
- 忘记密码：停止容器后执行 `sqlite3 config/database/aninest.db "DELETE FROM app_settings WHERE key = 'web.password'"`，再启动并重新设置。
- 已由反向代理负责鉴权时，可设置 `ANINEST_AUTH=off` 关闭内置访问控制。
- 放在反向代理后面时，在 `.env` 里设置 `TRUST_PROXY`（对应 `ANINEST_TRUST_PROXY`），让登录锁定按真实客户端 IP 计算：填代理连到 AniNest 时用的源地址或网段，逗号分隔。代理和 AniNest 在同一个 compose 网络里时，用 `docker network inspect <网络名>` 查代理容器的 IP 或网络的网段；代理装在宿主机上时一般是该网络的网关（如 `172.17.0.1`、`172.18.0.1`）。隧道或 CDN 加反代这类多层代理要把每一层都列出来。只有来自这些地址的请求才读取 `X-Forwarded-For`，代理必须追加或覆盖它（Nginx 用 `proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;`）；只设 `X-Real-IP` 的代理不受支持，按代理 IP 计算。1.0.2 里的 `1`/`true`/`*`（信任所有来源）已取消，升级后请改填代理地址，否则启动日志会报错、登录锁定按代理 IP 计算。优先填代理容器自己的 IP，少用网关地址：Docker 转发外部连接时源地址也可能是网关。还要让 8686 只有代理能连到：代理在宿主机上就把端口映射改成 `127.0.0.1:8686:8686`；代理在别的容器里就让它加入 AniNest 的网络，并去掉端口映射。否则同一网段的设备能绕过代理直连并自填代理头。不设置时按直连 IP 计算。
- 在线选源默认最多等 3 秒先列出已返回的结果，较慢的来源在后台继续查并陆续补进列表；想让首屏多等一会儿，可在 `.env` 里用 `ONLINE_SOURCE_TIMEOUT_SECS`（对应 `ANINEST_ONLINE_SOURCE_TIMEOUT_SECS`，1 到 60）调大，每个来源的查询时限也会放宽到该值（至少 15 秒）。
- 选择目录只能浏览 `/data`（`ANINEST_MEDIA_DIR`）之内，可用 `ANINEST_BROWSE_ROOT` 指定其他根目录。
- 设置 › 高级设置 › 数据与诊断：导出 / 导入（设置、追番列表、观看进度，可在桌面版与 NAS 版之间迁移）与导出诊断信息（脱敏）。数据库迁移前自动快照到 `config/backups/`（保留 5 份）。
- 健康检查：`GET /api/health`（数据库与下载内核），镜像的 HEALTHCHECK 使用它。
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

环境变量：`ANINEST_BIND`（默认 `0.0.0.0:8686`）、`ANINEST_AUTH`（`off` 关闭访问控制）、`ANINEST_BROWSE_ROOT`（网页选择目录的根，默认媒体根目录或用户主目录）、`ANINEST_DATA_DIR`（数据目录）、`ANINEST_MEDIA_DIR`（媒体根目录）、`ANINEST_WEB_DIR`（网页文件目录）、`ANINEST_TRUST_PROXY`（受信任的反向代理，见上文）、`ANINEST_ONLINE_SOURCE_TIMEOUT_SECS`（在线选源首屏等待秒数，默认 3）。

## 使用 Windows / macOS 桌面端远程连接

部署好 Docker 服务端后，除浏览器访问外，也可以在 Windows 或 macOS 桌面端启用**远程客户端模式**：

1. **全新安装**：首次打开桌面端时选择「远程客户端模式」，填写服务端地址（支持 `http://`、`https://`、IP、域名与自定义端口，如 `http://192.168.1.10:8686`），点击「测试连接」验证连通性与版本兼容后保存并进入。
2. **已有桌面端用户**：打开「设置 → 连接方式」，先添加并测试你的 Docker 服务端地址，再点击「切换至远程模式」。切换前应用会检查本地是否有正在进行的下载任务，确认后优雅停止本地内核并重启进入远程模式。
3. **数据与存储隔离**：
   - 远程模式下桌面端**不会**启动本地下载内核、定时调度器或打开本地业务数据库，所有追番、下载与文件操作均在 Docker 服务端执行；关闭客户端或电脑关机不会影响服务端任务。
   - 会话令牌安全存储在系统钥匙串（macOS 钥匙串 / Windows 凭据管理器）中；删除连接配置时自动清理。
   - 远程连接异常或鉴权失效时不会自动切回本地模式。
   - 本地模式禁止选择 NAS / SMB / NFS 等网络挂载目录或指向网络共享的符号链接，请通过远程客户端模式连接服务端。
   - 桌面客户端与远程 Docker 服务端的版本和更新相互独立，可在「设置 → 连接方式」直接检查并一键更新远程服务端。

客户端日志与缓存位于本机数据目录的 `remote/` 下。侧栏可检查桌面版更新。
