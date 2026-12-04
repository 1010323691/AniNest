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

`scripts/build-windows.ps1` 会依次获取前端依赖、下载内核源码、按 `scripts/mpv-windows.json` 固定的版本准备随包 mpv（含 Vulkan 加载器与许可证全文）、跑自测（typecheck / fmt / clippy / test）、构建 NSIS 安装包，最后检查产物并生成 `.sha256`。已就绪的步骤自动跳过。`-SkipChecks` 跳过自测，`-NoMpv` 不附带 mpv。

产物：`src-tauri/target/release/bundle/nsis/AniNest_<版本>_x64-setup.exe` 与同名 `.sha256`。升级随包 mpv 只改 `scripts/mpv-windows.json`。

安装包要能在没装过任何运行库的电脑上直接运行：仓库根目录的 `.cargo/config.toml` 让 MSVC 构建静态链接 C/C++ 运行库，一键打包会检查 `AniNest.exe` 不依赖 `MSVCP140.dll` / `VCRUNTIME140.dll`，发现依赖即报错。发布前再按 [Windows 部署](windows.md#5-发布前实机检查) 实装检查一遍。