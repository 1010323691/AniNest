# 下载 Windows 版 ffmpeg / ffprobe 到 src-tauri/resources/ffmpeg/，随安装包分发（播放页抽取 MKV 内封字幕与字体附件，
# 与 Docker 镜像里 apt 安装的 ffmpeg 作用相同，见 src-tauri/src/web_subtitles.rs）。
# 版本固定在 scripts/ffmpeg-windows.json，校验 SHA-256 失败即中止。只取 ffmpeg.exe、ffprobe.exe 与它们依赖的 DLL，
# 不要 ffplay；LGPL 构建，许可证全文一并放入。
# -IfChanged：已放好同一版本时跳过下载（scripts/build-windows.ps1 用它）。
# 本文件须保存为带 BOM 的 UTF-8，Windows PowerShell 5.1 才能正确显示中文。
param([switch]$IfChanged)
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

$pin = Get-Content (Join-Path $PSScriptRoot "ffmpeg-windows.json") -Raw -Encoding UTF8 | ConvertFrom-Json
$Url, $Sha256 = $pin.url, $pin.sha256

$resources = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot "..\src-tauri\resources"))
$dest = Join-Path $resources "ffmpeg"
# 版本标记放在 ffmpeg/ 之外，不会被打进安装包
$stampFile = Join-Path $resources ".ffmpeg-source"
$stamp = $Sha256.ToLower()
if ($IfChanged -and (Test-Path (Join-Path $dest "ffmpeg.exe")) -and (Test-Path (Join-Path $dest "ffprobe.exe")) -and
    (Test-Path $stampFile) -and ((Get-Content $stampFile -Raw).Trim() -eq $stamp)) {
  Write-Host "ffmpeg 已是固定版本，跳过下载：$dest"
  return
}

$tmpDir = Join-Path $env:TEMP ("aninest-ffmpeg-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmpDir | Out-Null
try {
  $archive = Join-Path $tmpDir "ffmpeg.zip"
  Invoke-WebRequest -Uri $Url -OutFile $archive -UseBasicParsing
  $actual = (Get-FileHash $archive -Algorithm SHA256).Hash.ToLower()
  if ($actual -ne $Sha256.ToLower()) { throw "ffmpeg 校验失败：期望 $Sha256，实际 $actual" }
  Expand-Archive $archive (Join-Path $tmpDir "x") -Force
  $bin = Get-ChildItem (Join-Path $tmpDir "x") -Recurse -Filter "ffprobe.exe" | Select-Object -First 1 | ForEach-Object { $_.DirectoryName }
  if (-not $bin) { throw "压缩包中未找到 ffprobe.exe" }
  $root = Split-Path $bin -Parent

  # 清空旧文件后放入，避免换版本时残留
  if (Test-Path $stampFile) { Remove-Item -Force $stampFile }
  if (Test-Path $dest) { Remove-Item -Recurse -Force $dest }
  New-Item -ItemType Directory -Force -Path $dest | Out-Null
  Copy-Item (Join-Path $bin "ffmpeg.exe"), (Join-Path $bin "ffprobe.exe") $dest
  Get-ChildItem $bin -Filter "*.dll" | Copy-Item -Destination $dest
  $licenses = Join-Path $dest "licenses"
  New-Item -ItemType Directory -Force -Path $licenses | Out-Null
  Copy-Item (Join-Path $root "LICENSE.txt") (Join-Path $licenses "ffmpeg-LICENSE.txt")

  # 冒烟测试：DLL 齐全时能打印版本
  & (Join-Path $dest "ffprobe.exe") -hide_banner -version | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "ffprobe 无法运行（退出码 $LASTEXITCODE）" }

  # 全部就绪后才写版本标记：中途失败时下次会重新下载
  Set-Content -Path $stampFile -Value $stamp -Encoding ASCII
} finally {
  Remove-Item -Recurse -Force $tmpDir -ErrorAction SilentlyContinue
}
Write-Host "ffmpeg 已就绪：$dest"
