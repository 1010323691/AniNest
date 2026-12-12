# 本机构建与发版

项目不运行 CI（2026-12-03 起）。提交前在本机自测，发版时在对应平台本机构建。

## 提交前自测（macOS）

```bash
npm run typecheck
cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

仓库只放源码，安装包与许可证清单都在打包时生成，不入库。桌面端打包时必须带上 `--config src-tauri/tauri.release.conf.json`：它会先生成 `THIRD_PARTY_LICENSES.txt`（`npm run licenses`），再把它与 `LICENSE` 放进安装包。Docker 镜像构建时同样会生成并放到 `/usr/share/doc/aninest/`。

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

逐步说明（winget 安装命令、mpv 版本与校验值怎么取、安装后验证清单、常见报错）见 [Windows 构建](build-windows.md)，这里只列要点。

libtorrent 是 C++ 代码，需要 MSVC 编译；在 Mac 上交叉编译（cargo-xwin + clang-cl）理论可行，但链接 C++ 运行库与 Windows SDK 的坑多、且无法在本机验证安装包，不推荐。

环境装好后（一次性准备见 [Windows 构建](build-windows.md#1-一次性准备)），在仓库目录的 PowerShell 中：

```powershell
npm run build:win
```

签名私钥默认取 `%USERPROFILE%\.tauri\aninest.key`，脚本开头会提示输入私钥密码（不回显，只在本次打包进程里有效）；也可以事先设好 `TAURI_SIGNING_PRIVATE_KEY` / `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`（当前终端或用户级环境变量都行）跳过默认值与提示。密码存成用户级环境变量较方便，但本机任何程序都能读到，介意的话打包完删掉。见下文「自动更新签名」。

`scripts/build-windows.ps1` 会依次获取前端依赖、下载内核源码、按 `scripts/mpv-windows.json` 固定的版本准备随包 mpv（含 Vulkan 加载器与许可证全文）、跑自测（typecheck / fmt / clippy / test）、构建 NSIS 安装包，最后检查产物并生成 `.sha256`。已就绪的步骤自动跳过。`-SkipChecks` 跳过自测，`-NoMpv` 不附带 mpv。

产物：`src-tauri/target/release/bundle/nsis/AniNest_<版本>_x64-setup.exe` 与同名 `.sha256`、`.sig`，以及自动更新清单 `latest.json`。升级随包 mpv 只改 `scripts/mpv-windows.json`。

安装包要能在没装过任何运行库的电脑上直接运行：仓库根目录的 `.cargo/config.toml` 让 MSVC 构建静态链接 C/C++ 运行库，一键打包会检查 `AniNest.exe` 不依赖 `MSVCP140.dll` / `VCRUNTIME140.dll`，发现依赖即报错。发布前再按 [Windows 构建](build-windows.md#5-发布前实机检查) 实装检查一遍。

### 插帧组件（不进安装包）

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

**拷到 Windows 电脑**：用 U 盘或密码管理器的安全附件，放到 `%USERPROFILE%\.tauri\aninest.key`，用完删掉 U 盘上的副本；不要用邮件、聊天软件或公开网盘传。密码在 Windows 上由一键打包脚本提示输入（不回显，只在本次打包进程里有效）。放好后收紧权限，只留当前用户可读：`icacls "$HOME\.tauri\aninest.key" /inheritance:r /grant:r "${env:USERNAME}:F"`。私钥不要放在仓库目录里，哪怕临时放：根目录的 `*.key` 已加入 `.gitignore` 兜底，但仍应立即移走。

### 发版步骤

客户端启动 15 秒后、之后每 6 小时检查一次更新（左侧导航栏底部的「检查更新」也能手动检查），读的是 `https://github.com/1010323691/AniNest/releases/latest/download/latest.json`，即标为 Latest 的 Release 里的 `latest.json`。发现新版本会弹窗，用户点「立即更新」后下载、校验签名、安装并自动重启；Windows 安装前会先保存播放断点、关闭下载内核与数据库。

1. 改 `src-tauri/Cargo.toml` 的 `version`。更新说明不写在代码里，见第 4 步。版本号只写 Cargo.toml 这一处：`tauri.conf.json` 不写版本，Tauri 自动取 Cargo.toml 的，界面显示、更新比较、安装包文件名都用它；`package.json` 可一并改，不影响打包。
2. Windows：`npm run build:win`。结束时自动生成 `bundle/nsis/latest.json`（签名、下载地址都已填好），产物共四个：`AniNest_<版本>_x64-setup.exe` 及其 `.sha256`、`.sig`，和 `latest.json`。
3. macOS（要同时发 Mac 版时）：把 Windows 生成的 `latest.json` 拷到 Mac 的 `src-tauri/target/release/bundle/macos/`，按上文构建后合并进去：

   ```bash
   node scripts/updater-manifest.mjs --platform darwin-aarch64 --file src-tauri/target/release/bundle/macos/AniNest.app.tar.gz
   ```

   脚本会在同目录复制出带版本与架构的 `AniNest_<版本>_aarch64.app.tar.gz` 及其 `.sig`（Tauri 生成的 `AniNest.app.tar.gz` 不分架构，Apple 芯片与 Intel 同名会在 Release 里互相覆盖），上传的是这两个文件。Mac 版只提供 Apple 芯片（aarch64），不出 Intel 版。

   先在 Mac 上打包也行，顺序反过来：把 Mac 的 `latest.json` 拷到 Windows 的 `bundle/nsis/` 再跑一键打包，同版本会自动合并。
4. 新建 Release（标签 `v<版本>`），上传安装包、`.sha256`、`.sig`（Mac 另传 `AniNest_<版本>_aarch64.app.tar.gz`、其 `.sig` 与 `.dmg`）和 `latest.json`，发布为 **Latest**。草稿或预发布不会被客户端看到。

   **更新说明写在 Release 正文里**，客户端「发现新版本」与升级后的「更新内容」弹窗都读它（GitHub API `releases?per_page=30`），发版不用改代码。格式：二级标题 `## 更新内容` 下的列表条目，每条一句话，面向用户写「能做什么了」；同时写 `## What's New` 英文版（必写；界面按语言自动选择，漏写时英文界面回退显示中文）。其他段落（下载、安装提示等）不会进弹窗。

   ```markdown
   ## 更新内容

   - 播放时可自动跳过片头片尾（数据来自 AniSkip）

   ## What's New

   - Skip openings and endings automatically during playback
   ```

   客户端发现新版本时就把说明存进本地缓存，升级后离线也能显示；从没取到过（如跳过更新提示、离线手动安装）时，等下次联网启动再弹。发布后再改正文，没看过的用户会看到新内容。

5. Docker 镜像（服务端版）：在 Mac 上执行 `scripts/docker-release.sh`。脚本把源码同步到 NAS（`ssh nas`，目录 `/volume1/docker/aninest/build`），在 NAS 上构建 linux/amd64 镜像，推送 `ghcr.io/1010323691/aninest:<版本>` 与 `:latest`，再删掉 NAS 上的本地标签。运行中的 AniNest 不会被直接替换，而是和其他用户一样在网页上看到新版本弹窗，点「立即更新」后由更新器从 GHCR 拉取（见 [NAS / Docker 部署](../guide/deploy.md#更新)）。网页版按 GHCR 上 `latest` 镜像的版本标签判断新版本（推送即提示），更新说明同样取 Release 正文，Release 还没发时弹窗不带说明，所以最好先发 Release 再推镜像。只想验证 Dockerfile 加 `--no-push`。

   首次使用前在 NAS 上登录 GHCR（token 只勾 `write:packages`）：`ssh -t nas 'docker login ghcr.io -u 1010323691'`；首次推送后到 GitHub 个人主页「Packages → aninest → Package settings」把可见性改为 Public。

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
