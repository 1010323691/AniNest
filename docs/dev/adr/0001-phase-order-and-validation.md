# ADR 0001：阶段顺序与平台验证策略

- 状态：已接受（qBittorrent 托管与 CI 相关部分已被 ADR 0003 及「项目不运行 CI」的决定取代）
- 日期：2026-12-03

## 背景

`plan.md` 将 Windows 专属的可行性验证（qBittorrent 托管、libmpv 与 WebView2 叠加渲染、安装包）列为 Phase 0。当前开发机为 macOS，无法实测这些项目。

## 决策

1. 先完成 Phase 1 基础框架（跨平台部分），macOS 上可完整构建、测试、运行。
2. qBittorrent 托管与 libmpv 渲染的可行性验证分别作为 Phase 3、Phase 4 的第一步，在 Windows 实机或 GitHub Actions `windows-latest` 上进行，并各自产出 ADR。
3. 未在目标平台实测的功能，文档与汇报中一律标注「未验证」。

## 影响

- 风险最高的两项（libmpv 嵌入、qBittorrent 打包）后置，若验证失败可能调整 P3/P4 实现方式，但不影响 P1/P2 的代码。
- 需要尽早准备 Windows 验证环境（Windows 实机）。
