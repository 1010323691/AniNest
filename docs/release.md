# 本机构建与发版

项目不运行 CI（2026-12-03 起）。提交前在本机自测，发版时在对应平台本机构建。

## 提交前自测（macOS）

```bash
npm run typecheck
cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

仓库只放源码，安装包与许可证清单都在打包时生成，不入库。打包时必须带上 `--config src-tauri/tauri.release.conf.json`：它会先生成 `THIRD_PARTY_LICENSES.txt`（`npm run licenses`），再把它与 `LICENSE` 放进安装包。Docker 镜像构建时同样会生成并放到 `/usr/share/doc/aninest/`。

## macOS 安装包

```bash
bash scripts/fetch-deps.sh        # 首次或依赖版本变化时
export TAURI_SIGNING_PRIVATE_KEY="$HOME/.tauri/aninest.key"   # 见下文「自动更新签名」
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD="$(security find-generic-password -s aninest-updater-key-password -w)"
npx tauri build --bundles app,dmg --config src-tauri/tauri.release.conf.json
```

产物：`src-tauri/target/release/bundle/dmg/AniNest_<版本>_aarch64.dmg`（未签名；首次打开如被拦截，在应用上右键选「打开」）。播放需要用户自行安装 mpv.app。

## Windows 安装包（建议在一台 Windows 电脑上构建）

逐步说明（winget 安装命令、mpv 版本与校验值怎么取、安装后验证清单、常见报错）见 [Windows 部署](windows.md)，这里只列要点。

libtorrent 是 C++ 代码，需要 MSVC 编译；在 Mac 上交叉编译（cargo-xwin + clang-cl）理论可行，但链接 C++ 运行库与 Windows SDK 的坑多、且无法在本机验证安装包，不推荐。

环境装好后（一次性准备见 [Windows 部署](windows.md#1-一次性准备)），在仓库目录的 PowerShell 中：

```powershell
npm run build:win
```

签名私钥默认取 `%USERPROFILE%\.tauri\aninest.key`，脚本开头会提示输入私钥密码（不回显，只在本次打包进程里有效）；也可以事先设好 `TAURI_SIGNING_PRIVATE_KEY` / `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`（当前终端或用户级环境变量都行）跳过默认值与提示。密码存成用户级环境变量较方便，但本机任何程序都能读到，介意的话打包完删掉。见下文「自动更新签名」。

`scripts/build-windows.ps1` 会依次获取前端依赖、下载内核源码、按 `scripts/mpv-windows.json` 固定的版本准备随包 mpv（含 Vulkan 加载器与许可证全文）、跑自测（typecheck / fmt / clippy / test）、构建 NSIS 安装包，最后检查产物并生成 `.sha256`。已就绪的步骤自动跳过。`-SkipChecks` 跳过自测，`-NoMpv` 不附带 mpv。

产物：`src-tauri/target/release/bundle/nsis/AniNest_<版本>_x64-setup.exe` 与同名 `.sha256`。升级随包 mpv 只改 `scripts/mpv-windows.json`。

安装包要能在没装过任何运行库的电脑上直接运行：仓库根目录的 `.cargo/config.toml` 让 MSVC 构建静态链接 C/C++ 运行库，一键打包会检查 `AniNest.exe` 不依赖 `MSVCP140.dll` / `VCRUNTIME140.dll`，发现依赖即报错。发布前再按 [Windows 部署](windows.md#5-发布前实机检查) 实装检查一遍。

## 自动更新签名

发布版会生成自动更新包并用私钥签名，应用用 `tauri.conf.json` 里 `plugins.updater.pubkey` 的公钥校验，只接受签名正确的更新。没设置私钥时发布构建会失败（Windows 一键打包会在开头就报错）；`tauri dev` 不受影响。

- 私钥：`~/.tauri/aninest.key`（仓库外，权限 600），**绝不提交、不要发到聊天或网盘**。
- 密码：随机生成，存在 macOS 钥匙串，服务名 `aninest-updater-key-password`。查看：`security find-generic-password -s aninest-updater-key-password -w`。
- 两个环境变量：`TAURI_SIGNING_PRIVATE_KEY`（私钥文件路径或内容）与 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`。只在构建的终端里临时设置，不要写进 shell 配置或仓库。

**务必备份**：把私钥文件和密码一起存进密码管理器（或加密 U 盘）。私钥一旦丢失，已安装的用户就再也收不到更新，只能换密钥后让大家手动重装。

**拷到 Windows 电脑**：用 U 盘或密码管理器的安全附件，放到 `%USERPROFILE%\.tauri\aninest.key`，用完删掉 U 盘上的副本；不要用邮件、聊天软件或公开网盘传。密码在 Windows 上由一键打包脚本提示输入（不回显，只在本次打包进程里有效）。放好后收紧权限，只留当前用户可读：`icacls "$HOME\.tauri\aninest.key" /inheritance:r /grant:r "${env:USERNAME}:F"`。私钥不要放在仓库目录里，哪怕临时放：根目录的 `*.key` 已加入 `.gitignore` 兜底，但仍应立即移走。

### 发版步骤

更新端点是 `https://github.com/1010323691/AniNest/releases/latest/download/latest.json`，即最新一个 GitHub Release 里的 `latest.json`。

1. 改 `src-tauri/tauri.conf.json` 的 `version`，按上文在两台电脑上分别构建。
2. 收集产物（`<版本>` 换成实际版本号）：
   - macOS：`bundle/macos/AniNest.app.tar.gz` 与 `.sig`（另附 `.dmg` 供首次安装）
   - Windows：`bundle/nsis/AniNest_<版本>_x64-setup.exe` 与 `.sig`
3. 写 `latest.json`，`signature` 填对应 `.sig` 文件的**全文**，`url` 指向该 Release 里的文件：

```json
{
  "version": "0.2.0",
  "notes": "本次更新说明",
  "pub_date": "2026-12-05T00:00:00Z",
  "platforms": {
    "darwin-aarch64": { "signature": "<AniNest.app.tar.gz.sig 的内容>", "url": "https://github.com/1010323691/AniNest/releases/download/v0.2.0/AniNest.app.tar.gz" },
    "windows-x86_64": { "signature": "<setup.exe.sig 的内容>", "url": "https://github.com/1010323691/AniNest/releases/download/v0.2.0/AniNest_0.2.0_x64-setup.exe" }
  }
}
```

4. 新建 Release（标签 `v<版本>`），上传安装包、`.sig`、`.sha256` 与 `latest.json`，发布为 Latest。

应用内「检查更新」尚未接入（还没注册 `tauri-plugin-updater`），目前只是把签名与更新包准备好。
