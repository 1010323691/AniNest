<#
打包「插帧运行环境」zip（Windows x64），上传到 GitHub Releases 后由应用在用户首次开启插帧时下载。
内容：Python embeddable + VapourSynth R82 + RIFE ncnn Vulkan 插件（含 v4.6 模型）+ MiscFilters（切镜检测）+ 许可证。
插帧脚本本身不在 zip 里：它随应用发布（src-tauri/src/player/interp.vpy），调参不用重新打运行环境。

用法：
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-vfi-runtime.ps1 [-CacheDir <下载缓存>] [-OutDir <输出目录>]
产物：<OutDir>\aninest-vfi-runtime-<版本>-win64.zip 和同名 .sha256。
发布：在 GitHub 上建标签为 vfi-runtime-<版本> 的发布，上传 zip；再把 SHA256 和字节数填进
      src-tauri/src/player/enhance.rs 的 RUNTIME_* 常量。换版本时三处（这里的 $Version、标签、常量）一起改。

每个下载件都按固定 SHA256 校验，任何一个不符就中止。本文件须保存为带 BOM 的 UTF-8。
#>
param(
  [string]$CacheDir,
  [string]$OutDir
)
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$Version = "r1"
if (-not $CacheDir) { $CacheDir = Join-Path $root "third-party\vfi-runtime-dl" }
if (-not $OutDir) { $OutDir = Join-Path $root "src-tauri\target\vfi-runtime" }

$RifeTag = "r9_mod_v33"
$RifeRaw = "https://raw.githubusercontent.com/styler00dollar/VapourSynth-RIFE-ncnn-Vulkan/$RifeTag"
$Model = "rife-v4.6_ensembleFalse"
$Files = @(
  @{ name = "python-3.14.10-embed-amd64.zip"; sha = "90905e64a840557d8c1bc4f5b74db3d7ee85e3ffb217611cac1c7813acea4159"
     url = "https://www.python.org/ftp/python/3.14.10/python-3.14.10-embed-amd64.zip" },
  @{ name = "VapourSynth64-Portable-R82.zip"; sha = "f97ea50c4c9f778eeac4bc4e3e43f86fb3b71787371d06e584e0c47f396874ca"
     url = "https://github.com/vapoursynth/vapoursynth/releases/download/R82/VapourSynth64-Portable-R82.zip" },
  @{ name = "librife_windows_x86-64.dll"; sha = "36a25b471be88e6f915320c818022dc8657dd9beac22a8c3158bd7f4260cc410"
     url = "https://github.com/styler00dollar/VapourSynth-RIFE-ncnn-Vulkan/releases/download/$RifeTag/librife_windows_x86-64.dll" },
  @{ name = "LICENSE-rife.txt"; sha = "d37437f9a9276c5b5f966a4a314c8b08128b06d3fa5b7b5716b8db489dc4136a"
     url = "$RifeRaw/LICENSE" },
  @{ name = "miscfilters-r2.7z"; sha = "54cf54c4d66151c01c1c663ed0d47ca99c7f1b0a94927bd99b35362c02172bd2"
     url = "https://github.com/vapoursynth/vs-miscfilters-obsolete/releases/download/R2/miscfilters-r2.7z" },
  @{ name = "models\$Model\flownet.param"; sha = "ae9b08af43fba97e27aa2c40c04c35b1a75f637b2d2b01a941fa94361ab25cbd"
     url = "$RifeRaw/models/$Model/flownet.param" },
  @{ name = "models\$Model\flownet.bin"; sha = "03393cf14fe6d0af015d24d93bae1e5925f2828cb3b6555300a132643c617aa5"
     url = "$RifeRaw/models/$Model/flownet.bin" }
)

function Get-Sha256([string]$Path) { (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLowerInvariant() }

Write-Host "== 下载并校验（缓存：$CacheDir）"
foreach ($f in $Files) {
  $dest = Join-Path $CacheDir $f.name
  New-Item -ItemType Directory -Force (Split-Path $dest) | Out-Null
  if ((Test-Path -LiteralPath $dest) -and (Get-Sha256 $dest) -eq $f.sha) { Write-Host "  已缓存 $($f.name)"; continue }
  Write-Host "  下载 $($f.url)"
  Invoke-WebRequest -UseBasicParsing -Uri $f.url -OutFile "$dest.part"
  $got = Get-Sha256 "$dest.part"
  if ($got -ne $f.sha) { Remove-Item -LiteralPath "$dest.part" -Force; throw "SHA256 不匹配：$($f.url)`n  期望 $($f.sha)`n  实际 $got" }
  Move-Item -LiteralPath "$dest.part" $dest -Force
}

$stage = Join-Path $OutDir "stage"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force $stage | Out-Null
Add-Type -AssemblyName System.IO.Compression.FileSystem

Write-Host "== Python embeddable"
Expand-Archive -LiteralPath (Join-Path $CacheDir "python-3.14.10-embed-amd64.zip") -DestinationPath $stage -Force
Add-Content -LiteralPath (Join-Path $stage "python314._pth") -Value "Lib\site-packages" -Encoding Ascii
# VapourSynth 与插帧脚本用不到 SSL / sqlite（约省 9 MiB）
foreach ($n in "libcrypto-3.dll", "libssl-3.dll", "_ssl.pyd", "_hashlib.pyd", "sqlite3.dll", "_sqlite3.pyd") {
  $p = Join-Path $stage $n; if (Test-Path -LiteralPath $p) { Remove-Item -LiteralPath $p -Force }
}

Write-Host "== VapourSynth R82（去掉 .pdb、头文件、VFW）"
$site = Join-Path $stage "Lib\site-packages"
New-Item -ItemType Directory -Force $site | Out-Null
$whlPath = Join-Path $OutDir "vapoursynth.whl"
$outer = [IO.Compression.ZipFile]::OpenRead((Join-Path $CacheDir "VapourSynth64-Portable-R82.zip"))
try {
  $entry = $outer.Entries | Where-Object { $_.FullName -eq "wheel/vapoursynth-82-cp312-abi3-win_amd64.whl" }
  if (-not $entry) { throw "VapourSynth 便携包里没有预期的 wheel" }
  [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $whlPath, $true)
} finally { $outer.Dispose() }
$whl = [IO.Compression.ZipFile]::OpenRead($whlPath)
try {
  foreach ($e in $whl.Entries) {
    $n = $e.FullName
    if ($n.EndsWith("/") -or $n -match "\.pdb$" -or $n -match "^vapoursynth/(include|pkgconfig)/" -or
        $n -match "^vapoursynth/(vsvfw\.dll|vapoursynth\.pyi)$") { continue }
    $dst = Join-Path $site ($n -replace "/", "\")
    New-Item -ItemType Directory -Force (Split-Path $dst) | Out-Null
    [IO.Compression.ZipFileExtensions]::ExtractToFile($e, $dst, $true)
  }
} finally { $whl.Dispose() }
Remove-Item -LiteralPath $whlPath -Force

Write-Host "== 插件与模型"
$plug = Join-Path $stage "vs-plugins"
New-Item -ItemType Directory -Force (Join-Path $plug "models\$Model") | Out-Null
Copy-Item -LiteralPath (Join-Path $CacheDir "librife_windows_x86-64.dll") (Join-Path $plug "librife.dll")
Copy-Item -Path (Join-Path $CacheDir "models\$Model\*") (Join-Path $plug "models\$Model")
$tmp7 = Join-Path $OutDir "miscfilters"
if (Test-Path $tmp7) { Remove-Item -Recurse -Force $tmp7 }
New-Item -ItemType Directory -Force $tmp7 | Out-Null
& "$env:SystemRoot\System32\tar.exe" -xf (Join-Path $CacheDir "miscfilters-r2.7z") -C $tmp7
if ($LASTEXITCODE -ne 0) { throw "解压 miscfilters-r2.7z 失败（需要 Windows 自带的 tar.exe）" }
Copy-Item -LiteralPath (Join-Path $tmp7 "win64\MiscFilters.dll") (Join-Path $plug "MiscFilters.dll")
Remove-Item -Recurse -Force $tmp7

Write-Host "== 许可证与来源说明"
$lic = Join-Path $stage "licenses"
New-Item -ItemType Directory -Force $lic | Out-Null
Copy-Item -LiteralPath (Join-Path $stage "LICENSE.txt") (Join-Path $lic "Python.PSF.txt")
Copy-Item -LiteralPath (Join-Path $site "vapoursynth-82.dist-info\licenses\COPYING.LESSER") (Join-Path $lic "VapourSynth.LGPL-2.1.txt")
Copy-Item -LiteralPath (Join-Path $site "vapoursynth-82.dist-info\licenses\COPYING.LESSER") (Join-Path $lic "MiscFilters.LGPL-2.1.txt")
Copy-Item -LiteralPath (Join-Path $CacheDir "LICENSE-rife.txt") (Join-Path $lic "VapourSynth-RIFE-ncnn-Vulkan.MIT.txt")
@"
AniNest 插帧运行环境 $Version（Windows x64）

本目录各组件均为原样再分发（Python 只删去了 SSL 与 sqlite 模块，VapourSynth 只删去了调试符号、头文件和 VFW 模块），对应源码见：

- Python 3.14.10 embeddable（PSF License，含 libffi、zlib、bzip2、xz 等，见 LICENSE.txt）
  https://www.python.org/ftp/python/3.14.10/  源码：https://www.python.org/downloads/source/
- VapourSynth R82（LGPL-2.1）
  https://github.com/vapoursynth/vapoursynth/releases/tag/R82  源码：https://github.com/vapoursynth/vapoursynth/tree/R82
- MiscFilters R2（LGPL-2.1）
  https://github.com/vapoursynth/vs-miscfilters-obsolete/releases/tag/R2  源码：https://github.com/vapoursynth/vs-miscfilters-obsolete/tree/R2
- VapourSynth-RIFE-ncnn-Vulkan $RifeTag（MIT，内含 ncnn，BSD-3-Clause）与 RIFE v4.6 模型（MIT）
  https://github.com/styler00dollar/VapourSynth-RIFE-ncnn-Vulkan/tree/$RifeTag

LGPL 组件以独立 DLL 动态加载，可以用同版本自行编译的 DLL 替换。
"@ | Set-Content -LiteralPath (Join-Path $stage "SOURCES.txt") -Encoding UTF8
# 应用据此判断解压完整、版本正确
Set-Content -LiteralPath (Join-Path $stage "aninest-vfi-runtime.txt") -Value $Version -Encoding Ascii

Write-Host "== 自检"
& (Join-Path $stage "python.exe") -I -c "import vapoursynth as vs, os; c = vs.core; c.std.LoadPlugin(os.path.join(r'$plug', 'librife.dll')); c.std.LoadPlugin(os.path.join(r'$plug', 'MiscFilters.dll')); print(str(c).splitlines()[0])"
if ($LASTEXITCODE -ne 0) { throw "VapourSynth 自检失败" }
Get-ChildItem $stage -Recurse -Directory -Filter "__pycache__" | Remove-Item -Recurse -Force

Write-Host "== 打包"
$zip = Join-Path $OutDir "aninest-vfi-runtime-$Version-win64.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
[IO.Compression.ZipFile]::CreateFromDirectory($stage, $zip, [IO.Compression.CompressionLevel]::Optimal, $false)
$sha = Get-Sha256 $zip
$size = (Get-Item $zip).Length
$unpacked = (Get-ChildItem -Recurse -File $stage | Measure-Object -Sum Length).Sum
"$sha  $(Split-Path $zip -Leaf)" | Set-Content -LiteralPath "$zip.sha256" -Encoding Ascii
Remove-Item -Recurse -Force $stage
Write-Host ("完成：{0}`n  SHA256 {1}`n  {2} 字节（解压后 {3:N1} MiB）" -f $zip, $sha, $size, ($unpacked / 1MB))
