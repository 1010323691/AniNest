# 快速上手

**简体中文** · [English](getting-started.en.md)

## 安装

<p align="center"><img src="../images/deploy.webp" alt="Windows、macOS 桌面版与 NAS / Docker 服务端版" width="100%"></p>

| 平台 | 形态 | 怎么装 |
| --- | --- | --- |
| Windows 10 / 11（x64） | 桌面版 | 从 [Releases](https://github.com/1010323691/AniNest/releases) 下载 `AniNest_<版本>_x64-setup.exe` 双击安装，自带 mpv 播放器。详见 [Windows 桌面版](windows.md) |
| macOS（Apple 芯片） | 桌面版 | 从 [Releases](https://github.com/1010323691/AniNest/releases) 下载 `AniNest_<版本>_aarch64.dmg`，拖进「应用程序」（macOS 15+ 自带 mpv） |
| NAS / Docker（linux/amd64） | 服务端版 | `docker compose up -d`，浏览器打开 `http://<主机地址>:8686`。详见 [NAS / Docker 部署](deploy.md) |

安装包附带 `.sha256` 校验文件。

**macOS 注意**：安装包未签名，首次打开被拦截时，在应用上右键选「打开」。安装包自带 mpv（需要 macOS 15 及以上）；更低版本的系统需要另装 mpv：从 [mpv 官网](https://mpv.io/) 下载 mpv.app 拖进「应用程序」，或执行 `brew install --cask mpv`。

**NAS / Docker**：适用于绿联、群晖、威联通等 NAS，或任意装了 Docker 的电脑。

```bash
git clone https://github.com/1010323691/AniNest.git && cd AniNest/deploy
cp .env.example .env    # 按需修改端口、媒体目录、更新器口令
docker compose up -d
```

想从源码构建：桌面版见 [开发指南](../dev/development.md)，Windows 安装包见 [Windows 构建](../dev/build-windows.md)，Docker 镜像见 [NAS / Docker 部署](deploy.md#从源码构建)。

## 首次启动引导

桌面版全新安装首次打开会先让你选择**运行模式**：
- **本地一体模式**：在本机独立追番、下载与播放，选定后进入下方三步引导（老版本升级默认保留本地模式与原有数据）。
- **远程客户端模式**：填写家里 NAS / Docker 服务端地址并测试连通性，保存后直接登录共享服务端番剧库，不启动本地下载内核。

本地模式与服务端版随后进入三步引导（服务端版先设置网页访问密码）：

1. **选择存放位置**：下载目录与媒体库目录。两者放在同一块磁盘上，整理时用硬链接，不占双份空间。
2. **添加资源站**：粘贴你常用的资源站链接，自动识别格式。AniNest 不内置任何资源站，这一步不做就只能浏览、不会下载。见 [资源站](sources.md)。
3. **网络检测**：检测能否直连 Bangumi 番组计划。连不上时推荐可用的备用数据源，一键启用。见 [网络与备用数据源](network.md)。

引导可以跳过，之后在「设置」里补上即可。

## 必做配置

| 项目 | 位置 | 是否必需 | 不配置会怎样 |
| --- | --- | --- | --- |
| 保存位置 | 设置 → 存储位置 | 建议确认 | 桌面版默认放在系统「视频」文件夹下的 `AniNest/Downloads`（下载）与 `AniNest/Anime`（媒体库）；服务端版由 `.env` 的 `MEDIA_DIR` 决定 |
| 资源站 | 设置 → 资源站 | **必需** | 只能浏览番剧，追番后不会搜到、也不会下载任何资源 |
| 网络 | 设置 → 高级设置 → 网络 | **中国大陆必需** | 连不上 Bangumi，发现、时间表、番剧详情都加载不出来。选一个「备用数据源」或填写代理 |

所有设置都自动保存在本机的数据目录里，位置见 [数据与备份](data.md)。

## 开始追番

在「发现」或「时间表」里找到想看的番，点「追番」。之后的检查、下载、整理入库都自动完成，下载好的剧集在「我的番剧」里直接播放。

- 想先挑字幕组再追：在「设置 → 追番偏好 → 选种方式」改成「指定字幕组」，见 [追番与选种](subscription.md)。
- 想把提醒推到手机：在「设置 → 高级设置 → 通知」开启 Telegram 或 Bark（桌面版默认用系统通知），见 [功能详解](features.md#通知)。
- 已有的番剧文件夹：在「我的番剧 → 导入本地番剧」原地登记，见 [整理入库](library.md#导入已有番剧)。

## 更新

三端更新方式一致：启动后和之后每 6 小时检查一次新版本，发现时弹窗展示更新内容，点「立即更新」即可，数据不受影响；不想升级可以「跳过此版本」。也可以点左侧导航栏底部的「检查更新」手动检查（发现新版本时这里会变成粉色的「有新版本」）。Docker 版的一键更新依赖 compose 里的更新器容器，见 [NAS / Docker 部署](deploy.md#更新)。
