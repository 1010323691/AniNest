#!/bin/zsh
# 打包 macOS（Apple 芯片）的「插帧运行环境」zip，上传到 GitHub Releases 后由应用在用户首次开启插帧时下载。
# 内容：官方 mpv（带 VapourSynth 支持）+ 可移植 CPython 3.12 + VapourSynth R82 + rifeml 插件（CoreML 运行 RIFE v4.6）+ 许可证。
# 插帧脚本本身不在 zip 里：它随应用发布（src-tauri/src/player/interp.vpy），两端共用。
#
# 用法：scripts/build-vfi-runtime-macos.sh [下载缓存目录] [输出目录]
# 依赖：Xcode（clang、coremlcompiler）、uv（转换模型时临时装 torch / coremltools）、zip。
# 产物：<输出目录>/aninest-vfi-runtime-<版本>-macos-arm64.zip 和同名 .sha256。
# 发布：在 GitHub 上建标签为 vfi-runtime-<版本> 的发布并上传 zip，再把 SHA256 和字节数填进
#       src-tauri/src/player/enhance.rs 的 macOS 版 RUNTIME_* 常量。换版本时三处（这里的 VERSION、标签、常量）一起改。
#
# 每个下载件都按固定 SHA256 校验，任何一个不符就中止。
set -euo pipefail
setopt null_glob

ROOT=${0:A:h:h}
VERSION=mac-r1
CACHE=${1:-$ROOT/third-party/vfi-runtime-dl-macos}
OUT=${2:-$ROOT/src-tauri/target/vfi-runtime-macos}
SRC=$ROOT/scripts/vfi-macos

MPV_VER=0.42.0
PBS_TAG=20261201
PY_VER=3.12.16
VS_VER=82
# 模型转换用的 Python 包版本（只在打包机上用，不进 zip）
CONVERT_PKGS=(torch==2.15.0 coremltools==9.0 numpy==2.5.5)

# 名称 | SHA256 | 地址
FILES=(
  "mpv-v$MPV_VER-macos-15-arm.zip|be1b8d2445e6880860869c080b8710dee189721f1fa4689840db6a2c10d7be69|https://github.com/mpv-player/mpv/releases/download/v$MPV_VER/mpv-v$MPV_VER-macos-15-arm.zip"
  "cpython-$PY_VER-macos-arm64.tar.gz|36a3944fac60849b70a557f7b3ae6bbe71ffd8776a903b836e9517067de83f65|https://github.com/astral-sh/python-build-standalone/releases/download/$PBS_TAG/cpython-$PY_VER%2B$PBS_TAG-aarch64-apple-darwin-install_only_stripped.tar.gz"
  "vapoursynth-$VS_VER-cp312-abi3-macosx_13_0_arm64.whl|e6f0854e7de85b42426cb0889066c712455b6f1afde8d7328addfb2320bc3e80|https://files.pythonhosted.org/packages/04/d7/c87d07e85746747a7ce4669b0d491b9dfea9a9c4f7295f43a4f2c5a5003f/vapoursynth-$VS_VER-cp312-abi3-macosx_13_0_arm64.whl"
  "flownet_v4.6.pkl|008646e761f0e67cb77f0c6c44cfe3c3e5a05d9d9465311b9681ca650ce030db|https://github.com/HolyWu/vs-rife/releases/download/model/flownet_v4.6.pkl"
  "licenses/mpv-Copyright.txt|bfe9ee4cceabcb8ecbfadf208d04156f73d801e6a57369a5606bb8341e204a23|https://raw.githubusercontent.com/mpv-player/mpv/v$MPV_VER/Copyright"
  "licenses/mpv-LICENSE.GPL.txt|edaef632cbb643e4e7a221717a6c441a4c1a7c918e6e4d56debc3d8739b233f6|https://raw.githubusercontent.com/mpv-player/mpv/v$MPV_VER/LICENSE.GPL"
  "licenses/mpv-LICENSE.LGPL.txt|72b672113d642cbb8ef5dcc76938db801983c56e50b1400ab930f1a64d6dc8d9|https://raw.githubusercontent.com/mpv-player/mpv/v$MPV_VER/LICENSE.LGPL"
  "licenses/Practical-RIFE-LICENSE.txt|7932fb49341512b959b1744a6d9cbb39e5a1ec89da438a34d0454d5d8df9fecd|https://raw.githubusercontent.com/hzwer/Practical-RIFE/bbfd2ea90910789a860ea3e2b32a240cd577b75e/LICENSE"
  "licenses/vs-rife-LICENSE.txt|aea942caf766b16e6ef0b26e033fa92c0dea3124f6f7ad4a18ca1fb43e010d40|https://raw.githubusercontent.com/HolyWu/vs-rife/3488617283db7c428a83ba4a19382285da698b6a/LICENSE"
)

sha() { shasum -a 256 "$1" | cut -c1-64; }

echo "== 下载并校验（缓存：$CACHE）"
for spec in $FILES; do
  name=${spec%%|*}; rest=${spec#*|}; want=${rest%%|*}; url=${rest#*|}
  dest=$CACHE/$name
  mkdir -p ${dest:h}
  if [[ -f $dest && $(sha $dest) == $want ]]; then echo "  已缓存 $name"; continue; fi
  echo "  下载 $url"
  curl -fsSL -o $dest.part $url
  got=$(sha $dest.part)
  if [[ $got != $want ]]; then rm -f $dest.part; echo "SHA256 不匹配：$url\n  期望 $want\n  实际 $got" >&2; exit 1; fi
  mv $dest.part $dest
done

STAGE=$OUT/stage
rm -rf $STAGE && mkdir -p $STAGE/vs-plugins/models $STAGE/licenses

echo "== mpv $MPV_VER（官方构建，已带 VapourSynth 支持）"
tmp=$OUT/mpv-tmp && rm -rf $tmp && mkdir -p $tmp
unzip -q $CACHE/mpv-v$MPV_VER-macos-15-arm.zip -d $tmp
tar -xzf $tmp/mpv.tar.gz -C $STAGE
rm -rf $tmp
vfs=$($STAGE/mpv.app/Contents/MacOS/mpv --no-config --vf=help 2>/dev/null || true)
[[ $vfs == *vapoursynth* ]] || { echo "mpv 不带 VapourSynth 支持" >&2; exit 1; }

echo "== CPython $PY_VER + VapourSynth R$VS_VER"
tar -xzf $CACHE/cpython-$PY_VER-macos-arm64.tar.gz -C $STAGE
PY=$STAGE/python/bin/python3.12
$PY -I -m pip install -q --no-deps --no-index --no-compile $CACHE/vapoursynth-$VS_VER-cp312-abi3-macosx_13_0_arm64.whl
SITE=$STAGE/python/lib/python3.12/site-packages
# 精简：插帧只需要解释器、标准库和 VapourSynth
rm -rf $SITE/pip $SITE/pip-* $STAGE/python/share $STAGE/python/include $STAGE/python/lib/pkgconfig \
  $STAGE/python/lib/python3.12/{ensurepip,idlelib,tkinter,turtledemo,test,lib2to3,pydoc_data,config-3.12-darwin} \
  $STAGE/python/lib/{tcl,tk,itcl,thread}* $STAGE/python/lib/libtcl* $STAGE/python/lib/libtk* \
  $STAGE/python/lib/python3.12/lib-dynload/_tkinter*
find $STAGE/python/bin -mindepth 1 ! -name python3.12 -delete
find $STAGE/python -name __pycache__ -type d -prune -exec rm -rf {} +
$PY -I -c 'import vapoursynth as vs; vs.core.std.BlankClip().get_frame(0)' || { echo "精简后的 Python 无法运行 VapourSynth" >&2; exit 1; }

echo "== rifeml 插件"
clang -O2 -fobjc-arc -dynamiclib -arch arm64 -mmacosx-version-min=15.0 -Wall -Wextra -Werror \
  -I$SITE/vapoursynth/include $SRC/rifeml.m -framework Foundation -framework CoreML -framework Accelerate \
  -o $STAGE/vs-plugins/librifeml.dylib

echo "== RIFE v4.6 → CoreML"
VENV=$OUT/convert-venv
[[ -x $VENV/bin/python ]] || uv venv -q -p 3.12 $VENV
VIRTUAL_ENV=$VENV uv pip install -q $CONVERT_PKGS
rm -rf $OUT/rife-v4.6.mlpackage
$VENV/bin/python -W ignore $SRC/convert_rife_coreml.py $CACHE/flownet_v4.6.pkl $OUT/rife-v4.6.mlpackage
xcrun coremlcompiler compile $OUT/rife-v4.6.mlpackage $STAGE/vs-plugins/models >/dev/null
[[ -d $STAGE/vs-plugins/models/rife-v4.6.mlmodelc ]] || { echo "模型编译失败" >&2; exit 1; }

echo "== 自检：插件 + 模型跑一帧"
$PY -I -c "
import vapoursynth as vs
c = vs.core
c.std.LoadPlugin('$STAGE/vs-plugins/librifeml.dylib')
clip = c.std.BlankClip(format=vs.RGBS, width=1280, height=720, length=2, color=[0.2, 0.4, 0.6])
out = c.rifeml.RIFE(clip, model='$STAGE/vs-plugins/models/rife-v4.6.mlmodelc', sc=0)
assert out.num_frames == 4
f = out.get_frame(1)
v = f[1][100, 100]
assert abs(v - 0.4) < 0.01, v
print('  插件自检通过')
"

echo "== 许可证"
cp $CACHE/licenses/* $STAGE/licenses/
cp $STAGE/python/lib/python3.12/LICENSE.txt $STAGE/licenses/Python-LICENSE.txt
for f in $SITE/vapoursynth-$VS_VER.dist-info/licenses/*; do cp $f $STAGE/licenses/VapourSynth-${f:t}; done
cat > $STAGE/licenses/README.txt <<EOF
AniNest 插帧运行环境（macOS）$VERSION
- mpv $MPV_VER：官方 macOS 构建（https://github.com/mpv-player/mpv/releases/tag/v$MPV_VER），GPL-2.0+，见 mpv-*.txt；
  其中包含的 FFmpeg、libass、libplacebo 等库的许可证见 mpv 源码 Copyright 文件。
- CPython $PY_VER：python-build-standalone $PBS_TAG，PSF 许可，见 Python-LICENSE.txt。
- VapourSynth R$VS_VER：LGPL-2.1+，见 VapourSynth-*。
- RIFE v4.6 模型与网络结构：hzwer/Practical-RIFE（MIT）、HolyWu/vs-rife（MIT），见对应许可证。
- rifeml 插件：AniNest 项目源码 scripts/vfi-macos/rifeml.m。
EOF
cat > $STAGE/SOURCES.txt <<EOF
本组件各部分的上游源码（均为未修改的官方发布，rifeml 插件与转换后的模型除外）：
- mpv $MPV_VER：https://github.com/mpv-player/mpv/tree/v$MPV_VER
  二进制取自官方发布 mpv-v$MPV_VER-macos-15-arm.zip（https://github.com/mpv-player/mpv/releases/tag/v$MPV_VER），
  由 mpv 官方 CI（.github/workflows/build.yml 的 macos 任务）构建；其中的 FFmpeg、libass、libplacebo 等库来自 Homebrew，
  源码见 https://github.com/Homebrew/homebrew-core 对应配方列出的上游地址。
- CPython $PY_VER：https://github.com/python/cpython/tree/v$PY_VER；构建方式见
  https://github.com/astral-sh/python-build-standalone/releases/tag/$PBS_TAG
- VapourSynth R$VS_VER：https://github.com/vapoursynth/vapoursynth/tree/R$VS_VER
- RIFE v4.6：https://github.com/hzwer/Practical-RIFE；权重 flownet_v4.6.pkl 取自 https://github.com/HolyWu/vs-rife/releases/tag/model
- rifeml 插件与模型转换脚本：https://github.com/1010323691/AniNest/tree/main/scripts/vfi-macos
如需获取与所分发版本完全对应的源码，请在 AniNest 仓库提交 issue，我们会在三年内提供。
EOF
echo $VERSION > $STAGE/aninest-vfi-runtime.txt

echo "== 打包"
ZIP=$OUT/aninest-vfi-runtime-$VERSION-macos-arm64.zip
rm -f $ZIP
(cd $STAGE && zip -qry -X $ZIP .)
sha $ZIP > $ZIP.sha256
echo "完成：$ZIP"
echo "  SHA256 $(cat $ZIP.sha256)"
echo "  字节数 $(stat -f %z $ZIP)"
echo "  解压后 $(( $(du -sk $STAGE | cut -f1) * 1024 )) 字节"
