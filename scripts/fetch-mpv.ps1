# 下载并解压 Windows 版 mpv 到 src-tauri/resources/mpv/，随安装包分发。
# 必须提供 SHA-256，校验失败即中止，保证来源与完整性。
# 同时放入 mpv 与 libass 的许可证全文（GPL/LGPL 要求随二进制分发；FFmpeg 采用相同的 GPL/LGPL 文本）。
# -MpvRef：与所分发构建对应的 mpv 版本标签或完整提交（如 v0.40.0），保证许可证文本与二进制一致。
# 三个参数都不传时，使用 scripts/mpv-windows.json 里固定的版本（推荐，升级 mpv 只改该文件）。
# -IfChanged：已放好同一版本时跳过下载（scripts/build-windows.ps1 用它）。
#
# mpv 的 Windows 构建硬依赖 Vulkan 加载器 vulkan-1.dll。它通常随显卡驱动安装，但老款核显、虚拟机、
# 只装了系统默认显卡驱动的电脑上没有，mpv 会无法启动。这里一并放入 Khronos 官方加载器（固定版本并校验）；
# 没有 Vulkan 驱动时 mpv 照常使用默认的 D3D11 渲染。
# 本文件须保存为带 BOM 的 UTF-8，Windows PowerShell 5.1 才能正确显示中文。
param(
  [string]$Url,
  [string]$Sha256,
  [string]$MpvRef,
  [switch]$IfChanged
)
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

# Vulkan 运行时组件（LunarG 发布，MIT / Apache-2.0）
$VulkanVer = "1.4.363.0"
$VulkanSha256 = "a25a927aa8b9f0371048f1861cf88ac3b9bc9b1fb332c42d897c8ab32695769a"

if (-not ($Url -or $Sha256 -or $MpvRef)) {
  $pin = Get-Content (Join-Path $PSScriptRoot "mpv-windows.json") -Raw -Encoding UTF8 | ConvertFrom-Json
  $Url, $Sha256, $MpvRef = $pin.url, $pin.sha256, $pin.ref
} elseif (-not ($Url -and $Sha256 -and $MpvRef)) {
  throw "-Url、-Sha256、-MpvRef 要么都传，要么都不传（使用 scripts/mpv-windows.json）"
}

$resources = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot "..\src-tauri\resources"))
$dest = Join-Path $resources "mpv"
# 版本标记放在 mpv/ 之外，不会被打进安装包
$stampFile = Join-Path $resources ".mpv-source"
$stamp = "$($Sha256.ToLower())|$MpvRef|$VulkanVer|$VulkanSha256"
if ($IfChanged -and (Test-Path (Join-Path $dest "mpv.exe")) -and (Test-Path (Join-Path $dest "vulkan-1.dll")) -and
    (Test-Path $stampFile) -and ((Get-Content $stampFile -Raw).Trim() -eq $stamp)) {
  Write-Host "mpv 已是固定版本，跳过下载：$dest"
  return
}

function Get-Verified([string]$From, [string]$To, [string]$Expect, [string]$Name) {
  Invoke-WebRequest -Uri $From -OutFile $To -UseBasicParsing
  $actual = (Get-FileHash $To -Algorithm SHA256).Hash.ToLower()
  if ($actual -ne $Expect.ToLower()) { throw "$Name 校验失败：期望 $Expect，实际 $actual" }
}

$sevenZip = (Get-Command 7z -ErrorAction SilentlyContinue).Source
if (-not $sevenZip -and (Test-Path "$env:ProgramFiles\7-Zip\7z.exe")) { $sevenZip = "$env:ProgramFiles\7-Zip\7z.exe" }
if (-not $sevenZip) { throw "未找到 7-Zip：请先安装（winget install --id 7zip.7zip）" }

$tmpDir = Join-Path $env:TEMP ("aninest-mpv-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmpDir | Out-Null
try {
  # 1. mpv：清空旧文件后解压，避免换版本时残留
  $mpvArchive = Join-Path $tmpDir "mpv.7z"
  Get-Verified $Url $mpvArchive $Sha256 "mpv"
  if (Test-Path $stampFile) { Remove-Item -Force $stampFile }
  if (Test-Path $dest) { Remove-Item -Recurse -Force $dest }
  New-Item -ItemType Directory -Force -Path $dest | Out-Null
  & $sevenZip x $mpvArchive "-o$dest" -y | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "解压 mpv 失败（7z 退出码 $LASTEXITCODE）" }
  if (-not (Test-Path (Join-Path $dest "mpv.exe"))) { throw "压缩包中未找到 mpv.exe" }
  # 去掉面向独立安装的文件：文件关联、自更新脚本（会去改随包的 mpv）
  foreach ($extra in @("installer", "updater.bat", "mpv-register.bat", "mpv-unregister.bat")) {
    $p = Join-Path $dest $extra
    if (Test-Path $p) { Remove-Item -Recurse -Force $p }
  }

  # 2. Vulkan 加载器，与 mpv.exe 同目录（DLL 搜索顺序中程序目录最先）
  $vkArchive = Join-Path $tmpDir "vulkan-rt.zip"
  Get-Verified "https://sdk.lunarg.com/sdk/download/$VulkanVer/windows/VulkanRT-X64-$VulkanVer-Components.zip" $vkArchive $VulkanSha256 "Vulkan 运行时"
  Expand-Archive $vkArchive (Join-Path $tmpDir "vulkan") -Force
  $vkRoot = Join-Path $tmpDir "vulkan\VulkanRT-X64-$VulkanVer-Components"
  Copy-Item (Join-Path $vkRoot "x64\vulkan-1.dll") $dest

  # 3. 许可证全文
  $licenses = Join-Path $dest "licenses"
  New-Item -ItemType Directory -Force -Path $licenses | Out-Null
  foreach ($f in @("Copyright", "LICENSE.GPL", "LICENSE.LGPL")) {
    Invoke-WebRequest -Uri "https://raw.githubusercontent.com/mpv-player/mpv/$MpvRef/$f" -OutFile (Join-Path $licenses "mpv-$f.txt") -UseBasicParsing
  }
  Invoke-WebRequest -Uri "https://raw.githubusercontent.com/libass/libass/master/COPYING" -OutFile (Join-Path $licenses "libass-COPYING.txt") -UseBasicParsing
  Copy-Item (Join-Path $vkRoot "VulkanRT-License.txt") (Join-Path $licenses "vulkan-runtime-LICENSE.txt")

  # 全部就绪后才写版本标记：中途失败时下次会重新下载
  Set-Content -Path $stampFile -Value $stamp -Encoding ASCII
} finally {
  Remove-Item -Recurse -Force $tmpDir -ErrorAction SilentlyContinue
}
Write-Host "mpv 已就绪：$dest（含 Vulkan 加载器 $VulkanVer）"
