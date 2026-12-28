# 本机构建与发版

项目不运行 CI（2026-12-03 起）。提交前在本机自测，发版时在对应平台本机构建。

## 提交前自测（macOS）

按[开发指南的提交前自测](development.md#提交前自测)执行类型检查、Rust 格式检查、Clippy 和测试。涉及 Android 时按[设备回归清单](android.md#回归清单)核验。

仓库只放源码，安装包与许可证清单都在打包时生成，不入库。桌面端打包时必须带上 `--config src-tauri/tauri.release.conf.json`：它会先生成 `THIRD_PARTY_LICENSES.txt`（`npm run licenses`），再把它与 `LICENSE` 放进安装包。Docker 镜像构建时同样会生成并放到 `/usr/share/doc/aninest/`。

## 数据库升级检查

SQLx 按脚本原始字节计算 SHA-384。Windows 1.0.2、1.0.3 的第 1–39 号迁移曾使用 CRLF。其余构建统一使用 LF。兼容逻辑仅在内存中匹配这两种校验值。

1. 每台构建机运行 `git ls-files --eol -- 'src-tauri/migrations/*.sql'`，确认全部为 `i/lf`、`w/lf` 和 `eol=lf`。旧工作区若仍为 CRLF，先保留本地改动，再在干净工作区重新检出并构建。禁止关闭构建检查。
2. 在仓库根目录执行 `cargo test --manifest-path src-tauri/Cargo.toml --lib database::tests`。保留第 1–39 号迁移与 1.1.0 第 40 号迁移的固定摘要，后续发布新增迁移时为新批次追加摘要测试。历史摘要变化时检查脚本，禁止用更新预期值消除失败。
3. 用 Windows 1.0.1 和 1.0.2 或 1.0.3 分别新建测试库并写入记录，退出后覆盖安装候选版本。每个库启动两次，核对设置、追番和进度。已因校验失败退出的用户需手动覆盖安装，保留数据目录。

## 弹幕凭据

正式版的远端弹幕走 AniNest 云服务（[ADR 0012](adr/0012-cloud-service.md)），构建时设置 `ANINEST_CLOUD_URL=https://api.aninest.net` 即可（构建前先确认 `https://api.aninest.net/healthz` 返回 `ok`），不需要编入弹弹play凭据；`scripts/docker-release.sh` 会把它作为构建参数传给镜像构建，没设置时打印警告。下面的直连方式留给自部署。

远端弹幕使用弹弹play开放平台的 AppId 和 AppSecret，构建时从环境变量 `ANINEST_DANDANPLAY_APP_ID`、`ANINEST_DANDANPLAY_APP_SECRET` 编入程序。macOS、Windows 和 Android 构建只需在构建终端临时设置这两个变量；`scripts/docker-release.sh` 会把它们作为 BuildKit secret 传给 NAS 上的构建，不留在镜像构建历史里。不要写进 shell 配置、脚本或仓库。凭据会编进发布的程序（桌面版、APK 和镜像里的服务端），能被提取出来，签名只防请求被篡改；发现被滥用时到弹弹play开放平台更换 AppSecret 并重新发版。没设置时构建照常完成，但只显示本地弹幕，Docker 发版脚本会打印警告。自部署的服务端也可以在运行时设置同名环境变量。

## Android 安装包

按 [Android 开发指南](android.md) 准备 SDK、NDK 和签名密钥。执行 `npm run build:android` 构建并验签，在设备上覆盖安装，验证本次迭代受影响的入口、订阅和进度。发布时保持原签名，确保 npm 和 Cargo 版本一致，将 `src-tauri/target/AniNest-<版本>-android-arm64.apk` 按原名附在对应版本的 GitHub Release，供应用检查更新。密钥和密码仅保存在构建机或安全备份中。

## macOS 安装包

```bash
bash scripts/fetch-deps.sh        # 首次或依赖版本变化时
scripts/fetch-mpv-macos.sh --if-changed   # 随包 mpv（官方 Apple 芯片构建，固定版本与 SHA-256）
export TAURI_SIGNING_PRIVATE_KEY="$HOME/.tauri/aninest.key"   # 见下文「自动更新签名」
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD="$(security find-generic-password -s aninest-updater-key-password -w)"
npx tauri build --bundles app,dmg --config src-tauri/tauri.release.conf.json --config src-tauri/tauri.mpv.conf.json
```

产物：`src-tauri/target/release/bundle/dmg/AniNest_<版本>_aarch64.dmg`（没有开发者证书，构建时整包 ad-hoc 签名（`tauri.conf.json` 的 `bundle.macOS.signingIdentity: "-"`），封装随包 mpv 在内的全部资源；只有链接器签名时，从网上下载的包会被系统报「已损坏」。首次打开被拦截时，在「系统设置 → 隐私与安全性」里点「仍要打开」）。安装包自带 mpv.app（`Contents/Resources/mpv/`，约 110 MiB 解压后），需要 macOS 15 及以上；更低版本的系统上应用会改找用户自装的 mpv。升级随包 mpv 改 `scripts/fetch-mpv-macos.sh` 里的版本与 SHA-256。

## Windows 安装包（建议在一台 Windows 电脑上构建）

在 Windows 电脑上按[一次性准备](build-windows.md#1-一次性准备)配置环境，再从仓库根目录运行 `npm run build:win`。脚本默认读取 `%USERPROFILE%\.tauri\aninest.key` 并提示输入密码，也可在当前终端设置 `TAURI_SIGNING_PRIVATE_KEY` 与 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`。

打包参数、依赖检查和产物路径见[一键打包](build-windows.md#2-一键打包)。上传前完成[实机检查](build-windows.md#5-发布前实机检查)，按[发版步骤](#发版步骤)合并桌面更新清单。

## 插帧组件（不进安装包）

设置里的「2× 插帧」要一套运行环境，用户开启时从本仓库 GitHub Releases 下载。只有升级组件时才需要重新发布，平时发版不用管。Windows 版约 44 MiB（Python embeddable + VapourSynth R82 + RIFE ncnn Vulkan 插件与模型）：

1. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-vfi-runtime.ps1`：从各上游官方发布按固定 SHA-256 下载、组装、自检，产物在 `src-tauri/target/vfi-runtime/`（zip 与 `.sha256`）。
2. 在 GitHub 新建标签为 `vfi-runtime-<版本>` 的发布（不是 Latest，不影响自动更新），上传 zip。
3. 把 zip 的 SHA-256 与字节数填进 `src-tauri/src/player/enhance.rs` 的 `RUNTIME_*` 常量；换版本时脚本里的 `$Version`、发布标签、`RUNTIME_VERSION` 一起改。zip 每次打包的哈希都不同，以实际上传的那个为准。

macOS（Apple 芯片）版约 174 MiB（官方 mpv + 可移植 CPython + VapourSynth + rifeml 插件，用 CoreML 运行 RIFE），开插帧时用组件里的 mpv 播放：

1. `scripts/build-vfi-runtime-macos.sh`：需要 Xcode 和 uv。按固定 SHA-256 下载各件，编译 `scripts/vfi-macos/rifeml.m`，用临时虚拟环境把 RIFE 权重转成 CoreML 模型并编译，再自检一帧；产物在 `src-tauri/target/vfi-runtime-macos/`（zip 与 `.sha256`）。
2. 在 GitHub 新建标签为 `vfi-runtime-<版本>` 的发布（版本形如 `mac-r1`，不是 Latest），上传 zip。
3. 把 SHA-256、字节数和解压后大小（脚本最后会打印）填进 `enhance.rs` 里 macOS 版的 `RUNTIME_*` 常量；版本号三处一起改。

本机测试不用发布：设环境变量 `ANINEST_VFI_RUNTIME_ZIP` 指向本地 zip，应用会直接从它安装（不校验哈希）；安装流程的自动测试见 `src-tauri/src/commands/player.rs`（`cargo test --lib installs_enhance_runtime -- --ignored`）。

## 自动更新签名

发布版会生成自动更新包并用私钥签名，应用用 `tauri.conf.json` 里 `plugins.updater.pubkey` 的公钥校验，只接受签名正确的更新。没设置私钥时发布构建会失败（Windows 一键打包会在开头就报错）；`tauri dev` 不受影响。

- 私钥：`~/.tauri/aninest.key`（仓库外，权限 600），**绝不提交、不要发到聊天或网盘**。
- 密码：随机生成，存在 macOS 钥匙串，服务名 `aninest-updater-key-password`。查看：`security find-generic-password -s aninest-updater-key-password -w`。
- 两个环境变量：`TAURI_SIGNING_PRIVATE_KEY`（私钥文件路径或内容）与 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`。只在构建的终端里临时设置，不要写进 shell 配置或仓库。

**务必备份**：把私钥文件和密码一起存进密码管理器（或加密 U 盘）。私钥一旦丢失，已安装的用户就再也收不到更新，只能换密钥后让大家手动重装。

**Windows 构建机不需要私钥**：`scripts/release-windows.sh` 让构建机用一次性临时密钥打包，正式签名在 Mac 上做。以下只适用于直接在 Windows 上打发版包：

**拷到 Windows 电脑**：用 U 盘或密码管理器的安全附件，放到 `%USERPROFILE%\.tauri\aninest.key`，用完删掉 U 盘上的副本；不要用邮件、聊天软件或公开网盘传。密码在 Windows 上由一键打包脚本提示输入（不回显，只在本次打包进程里有效）。放好后收紧权限，只留当前用户可读：`icacls "$HOME\.tauri\aninest.key" /inheritance:r /grant:r "${env:USERNAME}:F"`。私钥不要放在仓库目录里，哪怕临时放：根目录的 `*.key` 已加入 `.gitignore` 兜底，但仍应立即移走。

### 发版步骤

桌面客户端启动 15 秒后、之后每 6 小时检查一次更新（左侧导航栏底部的「检查更新」也能手动检查），读的是 `https://github.com/1010323691/AniNest/releases/latest/download/latest.json`，即标为 Latest 的 Release 里的 `latest.json`。发现新版本会弹窗，用户点「立即更新」后下载、校验签名、安装并自动重启；Windows 安装前会先保存播放断点、关闭下载内核与数据库。

1. 同步递增 `src-tauri/Cargo.toml`、`package.json` 版本并更新锁文件，提交并推送到 `main`：

   ```bash
   npm install --package-lock-only --ignore-scripts
   cargo update --manifest-path src-tauri/Cargo.toml -p aninest --offline
   git add package.json package-lock.json src-tauri/Cargo.toml src-tauri/Cargo.lock
   git commit -m "版本升至 <版本> [skip ci]"
   git push origin main
   ```

   桌面打包读取 Cargo 版本，Android APK 文件名读取 npm 版本。发布 Android 时按上文构建、验签并验证覆盖安装。
2. Windows：在 Mac 上运行（构建机需开机，约 5–10 分钟）：

   ```bash
   ANINEST_CLOUD_URL=https://api.aninest.net /bin/bash scripts/release-windows.sh
   ```

   脚本通过 SSH 让 Windows 构建机更新到同一提交、完整自测并打包，取回安装包后在 Mac 上用正式私钥签名，生成 `latest.json` 并用客户端内置公钥验签。产物在 `~/AniNest-release/<版本>/`：`AniNest_<版本>_x64-setup.exe` 及其 `.sha256`、`.sig`，和 `latest.json`。构建机不需要正式私钥，也可以改在 Windows 上按 [Windows 打包](build-windows.md)手动打包（要有正式私钥）。
3. macOS（要同时发 Mac 版时）：按上文构建后，把更新包合并进同一份 `latest.json`，再验一次签名：

   ```bash
   R=~/AniNest-release/<版本>; M=src-tauri/target/release/bundle
   node scripts/updater-manifest.mjs --platform darwin-aarch64 --file $M/macos/AniNest.app.tar.gz --out $R/latest.json
   cp $M/macos/AniNest_<版本>_aarch64.app.tar.gz* $M/dmg/AniNest_<版本>_aarch64.dmg src-tauri/target/AniNest-<版本>-android-arm64.apk $R/
   node scripts/updater-verify.mjs $R
   ```

   `updater-manifest.mjs` 会在同目录复制出带版本与架构的 `AniNest_<版本>_aarch64.app.tar.gz` 及其 `.sig`（Tauri 生成的 `AniNest.app.tar.gz` 不分架构，Apple 芯片与 Intel 同名会在 Release 里互相覆盖），上传的是这两个文件。Mac 版只提供 Apple 芯片（aarch64），不出 Intel 版。Windows 与 macOS 谁先打包都行，同版本会自动合并。
4. 新建 Release（标签 `v<版本>`）并设为 **Latest**，上传全部 8 个文件（保留原文件名，不可改名）：

   | 平台 | 文件 |
   |---|---|
   | Windows x64 | `AniNest_<版本>_x64-setup.exe`、`AniNest_<版本>_x64-setup.exe.sha256`、`AniNest_<版本>_x64-setup.exe.sig` |
   | macOS (arm64) | `AniNest_<版本>_aarch64.dmg`、`AniNest_<版本>_aarch64.app.tar.gz`、`AniNest_<版本>_aarch64.app.tar.gz.sig` |
   | Android (arm64) | `AniNest-<版本>-android-arm64.apk` |
   | 桌面自动更新清单 | `latest.json`（含 `windows-x86_64` 与 `darwin-aarch64`） |

   示例命令：

   ```bash
   cd ~/AniNest-release/<版本>
   gh release create "v<版本>" --repo 1010323691/AniNest --target <发版提交的完整 SHA> --title "AniNest <版本>" --latest --notes-file release-notes.md \
     AniNest_<版本>_x64-setup.exe{,.sha256,.sig} AniNest_<版本>_aarch64.dmg AniNest_<版本>_aarch64.app.tar.gz{,.sig} \
     AniNest-<版本>-android-arm64.apk latest.json
   ```

   草稿或预发布不会被客户端看到。

   **更新说明写在 Release 正文里**，客户端「发现新版本」与升级后的「更新内容」弹窗都读它（GitHub API `releases?per_page=30`），发版不用改代码。格式：二级标题 `## 更新内容` 下的列表条目，每条一句话，面向用户写「能做什么了」；同时写 `## What's New` 英文版（必写；界面按语言自动选择，漏写时英文界面回退显示中文）。其他段落（下载、安装提示等）不会进弹窗。

   ```markdown
   ## 更新内容

   - 播放时可自动跳过片头片尾（数据来自 AniSkip）

   ## What's New

   - Skip openings and endings automatically during playback
   ```

   客户端发现新版本时就把说明存进本地缓存，升级后离线也能显示；从没取到过（如跳过更新提示、离线手动安装）时，等下次联网启动再弹。发布后再改正文，没看过的用户会看到新内容。

5. Docker 镜像（服务端版）

   在 Mac 上确认工作区干净，`src-tauri/Cargo.toml` 的版本与待发布的 GitHub Release 一致。脚本会同步工作区改动和未忽略的新文件到 NAS（`ssh nas`，目录 `/volume1/docker/aninest/build`）。**不要在旧版本上执行默认发布命令**，它会把 GHCR 的 `:latest` 指回旧版。

   - 预构建（可选）运行 `/bin/bash scripts/docker-release.sh --no-push`。NAS 只构建并保留本地 linux/amd64 版本标签，不推送、不清理，也不验证 GHCR 写权限或 Buildx 改标能力。
   - 首次发布前运行 `ssh -t nas 'docker login ghcr.io -u 1010323691'`（token 勾选 `write:packages`）。先发布 GitHub Release，网页更新弹窗才能读取更新说明。
   - 正式发布运行 `/bin/bash scripts/docker-release.sh`。脚本检查 NAS 上的 `docker buildx imagetools create`，重新同步并构建，推送 `ghcr.io/1010323691/aninest:<版本>`，再在 GHCR 更新 `:latest`，成功后尝试删除 NAS 上的本地版本标签。若改标失败，版本标签可能已推送，需核对两个远端标签。首次推送后到 GitHub「Packages → aninest → Package settings」把可见性改为 Public。
   - 验收时核对两个远端标签的 linux/amd64 镜像配置与版本，确认 NAS 上运行中的容器、本地 `:latest` 和 `RepoDigest` 未变。旧版网页应提示更新，点击「立即更新」后才由更新器拉取镜像（见 [NAS / Docker 部署](../guide/deploy.md#更新)）。若以前手工构建导致运行镜像缺少 `RepoDigest`，可执行 `docker compose pull aninest && docker compose up -d aninest` 切回 GHCR 镜像。
   - 单独测试更新流程时，`/bin/bash scripts/docker-release.sh --tag test` **会推送** `:test`。不能与 `--no-push` 混用，测试标签不能用 `latest` 或当前版本号。

`latest.json` 的 `url` 指向 `releases/download/v<版本>/<文件名>`，上传的文件名不能改。清单里不放更新说明；手写时格式如下：

```json
{
  "version": "0.2.0",
  "pub_date": "2026-12-05T00:00:00Z",
  "platforms": {
    "windows-x86_64": { "signature": "<setup.exe.sig 的全文>", "url": "https://github.com/1010323691/AniNest/releases/download/v0.2.0/AniNest_0.2.0_x64-setup.exe" },
    "darwin-aarch64": { "signature": "<AniNest.app.tar.gz.sig 的全文>", "url": "https://github.com/1010323691/AniNest/releases/download/v0.2.0/AniNest_0.2.0_aarch64.app.tar.gz" }
  }
}
```

### 本机测试自动更新（macOS）

不发 Release 也能在本机走一遍「检查→下载→验签→替换→重启→更新内容」，测试端点只放在仓库外的临时配置里，不进正式配置：

1. 仓库外建一个 `updatetest.json`：`{"plugins":{"updater":{"endpoints":["http://127.0.0.1:18765/latest.json"],"dangerousInsecureTransportProtocol":true}}}`。
2. 临时把 `Cargo.toml` 版本改低（如 `0.1.9`），`cd src-tauri && cargo update -p aninest --offline`，按上文设好签名环境变量后 `npx tauri build --bundles app --config src-tauri/tauri.release.conf.json --config <updatetest.json>`，把 `bundle/macos/AniNest.app` 拷到别处（不要覆盖 /Applications 里的正式版）。
3. `git checkout src-tauri/Cargo.toml src-tauri/Cargo.lock` 恢复版本，同样命令再打一次，然后生成清单并起本地服务器：

   ```bash
   node scripts/updater-manifest.mjs --platform darwin-aarch64 --file src-tauri/target/release/bundle/macos/AniNest.app.tar.gz --out <测试目录>/latest.json --base-url http://127.0.0.1:18765
   cp src-tauri/target/release/bundle/macos/AniNest_*_aarch64.app.tar.gz* <测试目录>/
   python3 -m http.server 18765 --bind 127.0.0.1 --directory <测试目录>
   ```

4. 打开第 2 步拷出的旧版，15 秒后弹出更新，点「立即更新」，应用重启后应弹出新版本的「更新内容」。测试版与正式版共用数据目录，跑完后「更新内容」已记为看过。

0.1.0 还没有自动更新功能：装了 0.1.0 的用户要手动下载安装一次新版本，之后的版本才会自动推送。

## 文档同步检查清单

- [ ] 对照本次变更和实际界面，更新双语首页、文档索引、使用指南、FAQ 和开发路线，区分正式版与主分支。
- [ ] 双语首页只写当前具备的能力，不写版本号、更新内容和修复记录，这些只放 Release 正文。新能力值得首页介绍时并入「功能亮点」等对应段落，细节写进使用指南；修复和小改动不改首页。
- [ ] 按桌面本地、远程、网页、Android 核对引导步骤、模式限制、网络、缓存与默认配置。检查截图、插画、流程图及替代文字。
- [ ] 核对命令、构建环境、签名与版本，检查中英文导航、相对路径、锚点和手机排版。
- [ ] 发布后用 `gh release view --json tagName,assets` 核对下载文件。确认镜像标签可用后再调整 Docker 指引。
