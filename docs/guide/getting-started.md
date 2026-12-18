# 快速上手

**简体中文** · [English](getting-started.en.md) · [文档首页](../README.md)

> 从 [Releases](https://github.com/1010323691/AniNest/releases/latest) 下载桌面版或 Android 安装包。远程播放时，请同步更新桌面客户端和 Docker 服务端。

## 安装

<p align="center"><img src="../images/deploy.webp" alt="Windows、macOS 桌面版与 NAS / Docker 服务端版" width="100%"></p>

| 平台 | 形态 | 怎么装 |
| --- | --- | --- |
| Windows 10 / 11（x64） | 桌面版 | 从 [Releases](https://github.com/1010323691/AniNest/releases) 下载 `AniNest_<版本>_x64-setup.exe` 双击安装，自带 mpv 播放器。详见 [Windows 桌面版](windows.md) |
| macOS（Apple 芯片） | 桌面版 | 从 [Releases](https://github.com/1010323691/AniNest/releases) 下载 `AniNest_<版本>_aarch64.dmg`，拖进「应用程序」（macOS 15+ 自带 mpv） |
| NAS / Docker（linux/amd64） | 服务端版 | 按部署指南启动容器，浏览器打开 `http://<主机地址>:8686`。详见 [NAS / Docker 部署](deploy.md) |
| Android 8.0+（ARM64） | 独立版 | [安装 APK](android.md)，无需电脑或 NAS 常驻 |

Windows 安装包可用同版本的 `.sha256` 文件核对。

**macOS 注意**：安装包使用临时签名，未使用开发者证书，首次打开被拦截时，在应用上右键选「打开」。安装包自带 mpv（需要 macOS 15 及以上）；更低版本的系统需要另装 mpv：从 [mpv 官网](https://mpv.io/) 下载 mpv.app 拖进「应用程序」，或执行 `brew install --cask mpv`。

源码构建见[开发指南](../dev/development.md)和 [Windows 构建](../dev/build-windows.md)。

## 首次启动引导

先决定数据放在哪里，再选择如何追番。

- **桌面本地**：选「本地一体模式」，本机保存设置、进度和文件。
- **NAS 网页**：部署后访问 `http://<主机地址>:8686`，先设置访问密码，再配置服务端。手机浏览器也可登录。
- **桌面远程**：选「远程客户端模式」，输入上述地址，测试连接、保存并登录。使用服务端配置，原本机数据保留且独立。
- **[Android 独立版](android.md)**：只支持在线追番，直接添加资源站并检测网络，不连接 NAS。

## 必做配置

1. 在本机或服务端选择「资源库模式」或「在线追番模式」。前者确认下载与媒体库目录，建议放在同一文件系统（Docker 下共用 `/data` 挂载）。后者跳过目录设置。旧服务端没有模式选项时，仍可使用资源库。
2. 在引导或「设置 → 资源站」添加自己有权使用的[资源站](sources.md)。浏览资料不需要资源站，查找片源需要启用的站点或该番的自定义 RSS。
3. 运行网络检测。若 Bangumi 无法访问，按[网络指南](sources.md#网络检测)选择备用源或配置代理。

「设置 → 当前运行模式」切换当前电脑或服务端的追番方式，会影响连接它的其他客户端。桌面「运行模式与远程连接」决定使用本机还是服务端的数据。

## 开始追番

在「发现」按季度浏览或搜索番名，也可从「时间表」按本地放送时间查找。打开详情，核对简介与集数，点「追番」加入「我的番剧」。

- **在线**：选择已播集，核对版本，点选后等缓冲。已有文件优先播放。也可以直接点播而不订阅。见[在线追番](online.md)。
- **资源库**：超过 25 集的番先选下载范围。确认订阅后等候匹配、下载和[整理入库](library.md)，再从「我的番剧」播放。等待过久请检查[选种规则](subscription.md)和[常见问题](faq.md)。

**网络动画（WEB）**：默认不显示 Bangumi 的 WEB 条目（多为欧美动画、儿童片）；需要追网络首播的番剧时，在「设置 → 高级设置 → 网络」打开，开启后只在搜索结果中出现。

## 更新

桌面版可在应用内检查更新。远程客户端与服务端分别升级，Docker 一键更新依赖[更新器](deploy.md#更新)。Android 需使用同一签名的 APK 覆盖安装。

## 界面与系统

支持中英文和浅色、深色或跟随系统。桌面版可在「设置 → 通用」配置托盘与开机启动。追番和进度迁移见[数据与备份](data.md)，新集推送见[通知](subscription.md#通知)。
