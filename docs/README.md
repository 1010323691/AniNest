# AniNest 文档

**简体中文** · [English](README.en.md)

[返回项目首页](../README.zh-CN.md)

> 本文介绍 `main` 分支。**在线追番和 Android 独立版尚未随正式版发布**。使用已发布的桌面版或 Docker 镜像时，请按资源库模式上手。

## 快速入门

1. [安装与首次播放](guide/getting-started.md) — 选平台，决定数据放在本机还是 NAS。
2. [资源站与网络设置](guide/sources.md) — 添加 RSS，检测番剧资料与封面能否加载。

## 使用指南

- [在线追番与播放兼容性](guide/online.md) — 选源、换源、缓存、字幕与音轨。
- [追番、下载与通知](guide/subscription.md) — 选字幕组、限定集数、自动换源、推送新集。
- [整理入库](guide/library.md) — 系列和剧场版命名、硬链接、媒体服务器与导入。

## 平台与部署

- [Windows 桌面版](guide/windows.md) · [macOS 安装](guide/getting-started.md#安装)
- [NAS / Docker、网页与桌面远程连接](guide/deploy.md)
- [Android 独立版](guide/android.md)

## 维护与排障

- [数据与备份](guide/data.md) — 找到数据目录，跨设备迁移，导出诊断信息。
- [常见问题](guide/faq.md) — 按安装、下载、播放问题排查。

## 开发文档

- [开发指南](dev/development.md)
- [Android 构建与回归](dev/android.md)
- [Windows 构建](dev/build-windows.md)
- [本机构建与发版](dev/release.md)
- [开发路线](dev/roadmap.md)
- [架构决策记录](dev/adr/)
- [UI 规范](dev/design/ui-spec.md)
- [插帧方案](dev/design/video-interpolation.md)
