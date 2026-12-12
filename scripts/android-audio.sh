#!/usr/bin/env bash
# AndroidX Media3 decoder extension, ARM64 audio-only FFmpeg (LGPL).
set -euo pipefail
mkdir -p third-party/android
cd third-party/android
media=media-1.9.2/libraries/decoder_ffmpeg
ffmpeg=ffmpeg-8.1.4
dest=$PWD/libs/arm64-v8a
if [[ -s "$dest/libffmpegJNI.so" && -d "$media" && "$dest/libffmpegJNI.so" -nt "../../scripts/android-audio.sh" ]]; then exit 0; fi
fetch() {
  [[ -s "$1" ]] || curl -fL --retry 3 "$2" -o "$1.part" && { [[ -s "$1" ]] || mv "$1.part" "$1"; }
  echo "$3  $1" | shasum -a 256 -c -
}
if [[ ! -d "$media" ]]; then
  fetch media.tgz https://codeload.github.com/androidx/media/tar.gz/refs/tags/1.9.2 98a8e5a68d06f05db4a822dd99849fafa23792aadab63baee41ce07ca52c03f2
  tar -xzf media.tgz "$media"
fi
if [[ ! -d "$ffmpeg" ]]; then
  fetch ffmpeg.tar.xz https://ffmpeg.org/releases/$ffmpeg.tar.xz 8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac
  tar -xf ffmpeg.tar.xz
fi
export PATH="$(echo "$NDK_HOME"/toolchains/llvm/prebuilt/*/bin):$PATH"
mkdir -p "$dest"
jni=$PWD/$media/src/main/jni/ffmpeg_jni.cc
cd "$ffmpeg"
./configure --target-os=android --arch=aarch64 --enable-cross-compile --enable-pic \
 --cc=aarch64-linux-android26-clang --cxx=aarch64-linux-android26-clang++ \
 --ar=llvm-ar --ranlib=llvm-ranlib --strip=llvm-strip --nm=llvm-nm \
 --disable-everything --disable-autodetect --disable-programs --disable-doc --disable-debug \
 --disable-avformat --disable-avdevice --disable-avfilter --disable-swscale --disable-network \
 --enable-decoder=aac,ac3,eac3,dca,truehd,mlp,alac,flac,opus,vorbis --enable-small
make -j6
aarch64-linux-android26-clang++ -std=c++17 -shared -fPIC -O2 -idirafter . "$jni" \
 libavcodec/libavcodec.a libswresample/libswresample.a libavutil/libavutil.a \
 -Wl,-Bsymbolic,-z,max-page-size=16384 -landroid -llog -lm -o "$dest/libffmpegJNI.so"
llvm-strip "$dest/libffmpegJNI.so"
