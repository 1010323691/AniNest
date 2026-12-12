#!/usr/bin/env bash
# Build a single-ABI installable APK. Keys and passwords stay outside the checkout.
set -euo pipefail
cd "$(dirname "$0")/.."
export ANDROID_HOME="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
export NDK_HOME="${NDK_HOME:-$ANDROID_HOME/ndk/28.2.13676358}"
if [[ -z "${JAVA_HOME:-}" && -d "$HOME/Library/Android/jdk/Contents/Home" ]]; then
  export JAVA_HOME="$HOME/Library/Android/jdk/Contents/Home"
fi
tools="$ANDROID_HOME/build-tools/${ANDROID_BUILD_TOOLS:-36.0.0}"
export PATH="${JAVA_HOME:-/usr}/bin:$tools:$ANDROID_HOME/platform-tools:$PATH"
keydir="${ANINEST_ANDROID_SIGNING_DIR:-$HOME/.android/aninest}"
[[ -x "$tools/apksigner" && -d "$NDK_HOME" ]] || { echo 'Missing Android SDK / NDK'; exit 1; }
if [[ ! -e "$keydir" ]]; then
  (
    umask 077
    mkdir -p "$keydir"
    openssl rand -hex 32 > "$keydir/password"
    keytool -genkeypair -keystore "$keydir/aninest.p12" -alias aninest -storetype PKCS12 \
      -keyalg RSA -keysize 3072 -validity 10000 -dname "CN=AniNest Local Build" \
      -storepass:file "$keydir/password"
  )
fi
[[ -s "$keydir/aninest.p12" && -s "$keydir/password" ]] || { echo "Check signing directory $keydir"; exit 1; }
if [[ "${1:-}" != --sign-only ]]; then
  bash scripts/android-audio.sh
  npm run tauri -- android build --apk --target aarch64
fi
apk=src-tauri/gen/android/app/build/outputs/apk/universal/release/app-universal-release-unsigned.apk
out="src-tauri/target/AniNest-$(node -p 'require("./package.json").version')-android-arm64.apk"
apksigner sign --ks "$keydir/aninest.p12" --ks-pass "file:$keydir/password" --out "$out" "$apk"
apksigner verify --verbose "$out"
zipalign -c -P 16 4 "$out"
shasum -a 256 "$out"
