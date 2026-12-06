<#
Windows 一键打包：环境检查 → 前端依赖 → 下载内核源码 → 随包 mpv → 自测 → 构建 NSIS 安装包 → 产物校验。
每一步都可重复执行，已就绪的部分会跳过；任何一步失败都会中止并给出原因。

用法（在仓库任意位置）：
  npm run build:win                      完整流程（含自测）
  npm run build:win -- -SkipChecks       跳过 typecheck / fmt / clippy / test，只打包
  npm run build:win -- -NoMpv            不附带 mpv（使用者需自行安装 mpv）
也可以直接运行：
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-windows.ps1 [-SkipChecks] [-NoMpv]

产物：src-tauri\target\release\bundle\nsis\AniNest_<版本>_x64-setup.exe，以及同名 .sha256、.sig 与自动更新清单 latest.json。
环境准备见 docs/dev/build-windows.md「一次性准备」。本文件须保存为带 BOM 的 UTF-8。
#>
param(
  [switch]$SkipChecks,
  [switch]$NoMpv
)
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
$root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Set-Location $root
$clock = [Diagnostics.Stopwatch]::StartNew()

function Write-Step([string]$Title) {
  Write-Host ""
  Write-Host "==> $Title  [$([int]$clock.Elapsed.TotalSeconds)s]" -ForegroundColor Cyan
}

# 运行外部命令，非零退出码即中止（PowerShell 不会因外部命令失败而自动停止）
function Invoke-Checked([string]$What, [scriptblock]$Command) {
  & $Command
  if ($LASTEXITCODE -ne 0) { throw "$What 失败（退出码 $LASTEXITCODE）" }
}

# ---------------------------------------------------------------- 1. 环境
Write-Step "检查构建环境"
$cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
if (-not (Get-Command cargo -ErrorAction SilentlyContinue) -and (Test-Path (Join-Path $cargoBin "cargo.exe"))) {
  $env:Path = "$cargoBin;$env:Path"   # 刚装完 Rust、终端还没重开时
}
$missing = @()
foreach ($c in "cargo", "rustc", "node", "npm", "git") {
  if (-not (Get-Command $c -ErrorAction SilentlyContinue)) { $missing += $c }
}
$vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
$vsPath = if (Test-Path $vswhere) {
  & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
}
if (-not $vsPath) { $missing += "VS 2022 生成工具（「使用 C++ 的桌面开发」工作负载）" }
# Git Bash（不能用 System32 里的 WSL bash）
$gitBash = $null
if (Get-Command git -ErrorAction SilentlyContinue) {
  # git.exe 可能在 Git\cmd、Git\ucrt64\bin 或 Git\mingw64\bin（从 Git Bash 里运行时），逐级向上找含 bin\bash.exe 的安装目录
  $dir = Split-Path (Get-Command git).Source
  while ($dir -and -not $gitBash) {
    if (Test-Path (Join-Path $dir "bin\bash.exe")) { $gitBash = Join-Path $dir "bin\bash.exe" }
    $dir = Split-Path $dir
  }
  if (-not $gitBash) { $missing += "Git Bash（Git for Windows 自带）" }
}
$sevenZip = (Get-Command 7z -ErrorAction SilentlyContinue).Source
if (-not $sevenZip -and (Test-Path "$env:ProgramFiles\7-Zip\7z.exe")) { $sevenZip = "$env:ProgramFiles\7-Zip\7z.exe" }
if (-not $NoMpv -and -not $sevenZip) { $missing += "7-Zip（附带 mpv 时需要；或加 -NoMpv）" }
if ($missing) { throw "缺少：$($missing -join '、')。安装方法见 docs/dev/build-windows.md「一次性准备」" }
# 安装包要带自动更新签名，私钥不在仓库里（打包到最后一步才报错太晚，开头就检查，前端依赖就绪后再验证密码）
# 取值顺序：当前进程环境变量 → 用户级环境变量 → 私钥用 %USERPROFILE%\.tauri\aninest.key、密码在这里提示输入（不回显）。
# 用户级环境变量在启动得早的终端里看不到（终端启动时才继承），所以再从注册表读一次。
foreach ($name in "TAURI_SIGNING_PRIVATE_KEY", "TAURI_SIGNING_PRIVATE_KEY_PASSWORD") {
  if (-not [Environment]::GetEnvironmentVariable($name)) {
    $saved = [Environment]::GetEnvironmentVariable($name, "User")
    if ($saved) { [Environment]::SetEnvironmentVariable($name, $saved) }
  }
}
if (-not $env:TAURI_SIGNING_PRIVATE_KEY) {
  $defaultKey = Join-Path $env:USERPROFILE ".tauri\aninest.key"
  if (-not (Test-Path $defaultKey)) { throw "未找到更新签名私钥：$defaultKey（或设置 TAURI_SIGNING_PRIVATE_KEY），见 docs/dev/release.md「自动更新签名」" }
  $env:TAURI_SIGNING_PRIVATE_KEY = $defaultKey
}
if (-not $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD) {
  $secure = Read-Host "更新签名私钥密码（不回显）" -AsSecureString
  $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = [Net.NetworkCredential]::new("", $secure).Password
  Remove-Variable secure
  if (-not $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD) { throw "未输入更新签名私钥密码" }
}
Write-Host "更新签名私钥：$env:TAURI_SIGNING_PRIVATE_KEY"
$dumpbin = Get-ChildItem (Join-Path $vsPath "VC\Tools\MSVC\*\bin\Hostx64\x64\dumpbin.exe") | Sort-Object FullName | Select-Object -Last 1 -ExpandProperty FullName
Write-Host "$(rustc -V) · node $(node -v) · MSVC：$vsPath"

# 版本号只在 src-tauri/Cargo.toml 写一处：tauri.conf.json 不写 version，Tauri 会取 Cargo.toml 的
$cargoVersion = Select-String -Path "src-tauri\Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
if (-not $cargoVersion) { throw "无法从 src-tauri\Cargo.toml 读取版本号" }
$version = $cargoVersion.Matches[0].Groups[1].Value
Write-Host "打包版本：$version$(if ($NoMpv) { '（不附带 mpv）' })"
# 刚改过版本号时 Cargo.lock 还是旧的，生成许可证清单（cargo metadata --locked）会失败，先同步（记得一起提交 Cargo.lock）
Invoke-Checked "同步 Cargo.lock" { cargo metadata --format-version 1 --manifest-path src-tauri/Cargo.toml | Out-Null }

# ---------------------------------------------------------------- 2. 前端依赖
Write-Step "前端依赖"
$lockStamp = "node_modules\.package-lock.json"
if (-not (Test-Path $lockStamp) -or (Get-Item "package-lock.json").LastWriteTime -gt (Get-Item $lockStamp).LastWriteTime) {
  Invoke-Checked "npm ci" { npm ci }
} else {
  Write-Host "node_modules 与 package-lock.json 一致，跳过 npm ci"
}

# 先用私钥签一个临时文件，密码错了当场重输（否则要等整个构建跑完才在最后一步报错）
Write-Step "验证更新签名私钥"
$keyArgs = if (Test-Path $env:TAURI_SIGNING_PRIVATE_KEY) { @("-f", $env:TAURI_SIGNING_PRIVATE_KEY) } else { @("-k", $env:TAURI_SIGNING_PRIVATE_KEY) }
$probe = [IO.Path]::GetTempFileName()
# signer 也会读 TAURI_SIGNING_PRIVATE_KEY（当作 -k），与 -f 冲突，验证期间先拿掉；
# 它的报错走 stderr，在 Stop 模式下 2>&1 会直接抛异常，验证期间改为 Continue
$keyEnv = $env:TAURI_SIGNING_PRIVATE_KEY
$env:TAURI_SIGNING_PRIVATE_KEY = $null
$ErrorActionPreference = "Continue"
try {
  for ($try = 1; ; $try++) {
    $out = & npx tauri signer sign @keyArgs $probe 2>&1 | Out-String
    if ($LASTEXITCODE -eq 0) { Write-Host "私钥与密码匹配"; break }
    if ($out -notmatch "password" -or $try -ge 3) { throw "更新签名私钥无法使用：$($out.Trim())" }
    Write-Warning "私钥密码不对，请重新输入（第 $($try + 1)/3 次）"
    $secure = Read-Host "更新签名私钥密码（不回显）" -AsSecureString
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = [Net.NetworkCredential]::new("", $secure).Password
    Remove-Variable secure
  }
} finally {
  $ErrorActionPreference = "Stop"
  $env:TAURI_SIGNING_PRIVATE_KEY = $keyEnv
  Remove-Item $probe, "$probe.sig" -ErrorAction SilentlyContinue
}

# ---------------------------------------------------------------- 3. 下载内核源码
Write-Step "下载内核源码（libtorrent + Boost）"
Invoke-Checked "获取下载内核源码" { & $gitBash "scripts/fetch-deps.sh" }

# ---------------------------------------------------------------- 4. mpv
if (-not $NoMpv) {
  Write-Step "随包 mpv（版本见 scripts/mpv-windows.json）"
  & (Join-Path $PSScriptRoot "fetch-mpv.ps1") -IfChanged
}
Write-Step "随包 ffmpeg（播放页抽取内封字幕，版本见 scripts/ffmpeg-windows.json）"
& (Join-Path $PSScriptRoot "fetch-ffmpeg.ps1") -IfChanged

# ---------------------------------------------------------------- 5. 自测
if ($SkipChecks) {
  Write-Step "跳过自测（-SkipChecks）"
} else {
  Write-Step "自测：typecheck"
  Invoke-Checked "TypeScript 类型检查" { npm run typecheck }
  Push-Location "src-tauri"
  try {
    Write-Step "自测：cargo fmt"
    Invoke-Checked "cargo fmt --check" { cargo fmt --check }
    Write-Step "自测：cargo clippy"
    Invoke-Checked "cargo clippy" { cargo clippy --all-targets -- -D warnings }
    Write-Step "自测：cargo test"
    Invoke-Checked "cargo test" { cargo test }
  } finally {
    Pop-Location
  }
}

# ---------------------------------------------------------------- 6. 构建
Write-Step "构建 NSIS 安装包"
# 上次的安装包正被运行时，打包到最后一步才会报「拒绝访问」，提前说明
$oldSetup = Join-Path $root "src-tauri\target\release\bundle\nsis\AniNest_${version}_x64-setup.exe"
if (Test-Path $oldSetup) {
  try { [IO.File]::Open($oldSetup, "Open", "ReadWrite", "None").Dispose() }
  catch { throw "上次打出的安装包正在运行或被占用，请先关闭它：$oldSetup" }
}
$configs = @("--config", "src-tauri/tauri.release.conf.json", "--config", "src-tauri/tauri.ffmpeg.conf.json")
if (-not $NoMpv) { $configs += @("--config", "src-tauri/tauri.mpv.conf.json") }
Invoke-Checked "tauri build" { npx tauri build --bundles nsis @configs }

# ---------------------------------------------------------------- 7. 产物校验
Write-Step "校验产物"
$exe = Join-Path $root "src-tauri\target\release\AniNest.exe"
$setup = Join-Path $root "src-tauri\target\release\bundle\nsis\AniNest_${version}_x64-setup.exe"
if (-not (Test-Path $setup)) { throw "未找到安装包：$setup" }

# 不得依赖 VC++ 运行库（.cargo/config.toml 开启了静态链接）
$deps = & $dumpbin /nologo /dependents $exe
# dumpbin 出错时输出里没有依赖列表，不能当作「不依赖」
if ($LASTEXITCODE -ne 0 -or -not ($deps | Select-String "KERNEL32.dll" -SimpleMatch)) { throw "无法读取 AniNest.exe 的依赖列表（dumpbin 退出码 $LASTEXITCODE）" }
$vcDeps = $deps | Select-String "MSVCP|VCRUNTIME|VCOMP|CONCRT" | ForEach-Object { $_.Line.Trim() }
if ($vcDeps) { throw "AniNest.exe 依赖 VC++ 运行库：$($vcDeps -join ', ')。检查 .cargo/config.toml 的 crt-static 是否生效" }
Write-Host "AniNest.exe 不依赖 VC++ 运行库"

# 安装包里必须有的文件
$required = @("AniNest.exe", "uninstall.exe", "LICENSE.txt", "THIRD_PARTY_LICENSES.txt")
if (-not $NoMpv) {
  $required += @("mpv\mpv.exe", "mpv\vulkan-1.dll", "mpv\licenses\mpv-LICENSE.GPL.txt", "mpv\licenses\mpv-LICENSE.LGPL.txt",
    "mpv\licenses\libass-COPYING.txt", "mpv\licenses\vulkan-runtime-LICENSE.txt")
}
if ($sevenZip) {
  $entries = & $sevenZip l -ba $setup | ForEach-Object { ($_ -split "\s+", 6)[-1] }
  $absent = $required | Where-Object { $entries -notcontains $_ }
  if ($absent) { throw "安装包缺少文件：$($absent -join ', ')" }
  if ($NoMpv -and ($entries | Where-Object { $_ -like "mpv\*" })) { throw "使用了 -NoMpv，但安装包里仍有 mpv" }
  Write-Host "安装包文件齐全（$($required.Count) 项必需文件）"
} else {
  Write-Warning "未安装 7-Zip，跳过安装包内容检查"
}

$hash = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLower()
$name = Split-Path $setup -Leaf
Set-Content -Path "$setup.sha256" -Value "$hash  $name" -Encoding ASCII
$sizeMiB = [math]::Round((Get-Item $setup).Length / 1MB, 2)

# 自动更新清单：签名与下载地址，随安装包一起上传到 Release（更新说明写在 Release 正文）
$manifest = Join-Path (Split-Path $setup) "latest.json"
Invoke-Checked "生成 latest.json" { node scripts/updater-manifest.mjs --platform windows-x86_64 --file $setup --out $manifest }

Write-Host ""
Write-Host "打包完成，用时 $([math]::Floor($clock.Elapsed.TotalMinutes)) 分 $($clock.Elapsed.Seconds) 秒" -ForegroundColor Green
Write-Host "  安装包：$setup（$sizeMiB MiB）"
Write-Host "  SHA-256：$hash（已写入 $name.sha256）"
Write-Host "  更新签名：$name.sig；更新清单：$manifest"
Write-Host "  发版：把以上四个文件传到 v$version 的 Release 并设为 Latest，见 docs/dev/release.md「发版步骤」"
