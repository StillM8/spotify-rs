#!/usr/bin/env bash
# Builds the native Stillwave preview without Gradle. See docs/android-preview.md.
set -euo pipefail
cd "$(dirname "$0")/.."
app="$(pwd -P)"
abi="${1:-arm64-v8a}"
case "$abi" in
  arm64-v8a) target=aarch64-linux-android ;;
  x86_64) target=x86_64-linux-android ;;
  *) echo "Expected arm64-v8a or x86_64" >&2; exit 2 ;;
esac
: "${ANDROID_HOME:?Set ANDROID_HOME to the SDK}"
: "${ANDROID_NDK_HOME:?Set ANDROID_NDK_HOME to NDK r28c}"
: "${RUNE_TOOLKIT:?Set RUNE_TOOLKIT to the pinned toolkit checkout}"
: "${RUNE_PREVIEW_KEYSTORE:?Set RUNE_PREVIEW_KEYSTORE to the signing keystore}"
: "${RUNE_PREVIEW_KEY_PASS:?Export the signing password before building}"
export RUNE_PREVIEW_KEY_PASS
buildtools="${ANDROID_BUILD_TOOLS:-$ANDROID_HOME/build-tools/36.0.0}"
android_jar="$ANDROID_HOME/platforms/android-36/android.jar"
ndk_bin="$(find "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt" -maxdepth 2 -name bin -type d | head -n 1)"
compiler="$ndk_bin/${target}26-clang"
[ -x "$compiler" ] && [ -f "$android_jar" ] && [ -x "$buildtools/apksigner" ]
pinned="$(sed -n 's/.*\brev = "\([a-f0-9]\{40\}\)".*/\1/p' Cargo.toml | sort -u)"
actual="$(git -C "$RUNE_TOOLKIT" rev-parse HEAD)"
if [ "$pinned" != "$actual" ] || [ -n "$(git -C "$RUNE_TOOLKIT" status --porcelain --untracked-files=no -- crates/rune/android)" ]; then
  echo "Kotlin host must match the Rune revision in Cargo.toml without local Android edits." >&2
  exit 1
fi
export PATH="$ndk_bin:$PATH"
export ANDROID_NDK_ROOT="$ANDROID_NDK_HOME"
target_env="${target//-/_}"
upper="$(printf '%s' "$target_env" | tr '[:lower:]' '[:upper:]')"
export "CC_$target_env=$compiler" "AR_$target_env=$ndk_bin/llvm-ar" "CARGO_TARGET_${upper}_LINKER=$compiler"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$app/target}"
if [ "${RUNE_PACK_OPEN_MUSIC:-1}" = "1" ]; then
  export RUNE_OPEN_MUSIC_DIR="$CARGO_TARGET_DIR/open-music"
  python3 android/prepare-open-music.py "$RUNE_OPEN_MUSIC_DIR"
else
  unset RUNE_OPEN_MUSIC_DIR
fi
cargo build --locked --target "$target" -p spotify-rune --lib \
  --config 'profile.dev.package.rune.debug-assertions=false' \
  --config 'profile.dev.package.rune.overflow-checks=false' \
  --config 'profile.dev.package.spotify-rune.opt-level=2' \
  --config 'profile.dev.package.rodio.opt-level=3' \
  --config 'profile.dev.package.cpal.opt-level=2' \
  --config 'profile.dev.package.symphonia-core.opt-level=3' \
  --config 'profile.dev.package.symphonia-bundle-flac.opt-level=3' \
  --config 'profile.dev.package.symphonia-bundle-mp3.opt-level=3'

destination="$CARGO_TARGET_DIR/android-preview/$abi"
mkdir -p "$destination"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/dex" "$work/input/lib/$abi" "$work/input/assets/notices"
so="$work/input/lib/$abi/libspotify_rune.so"
cp "$CARGO_TARGET_DIR/$target/debug/libspotify_rune.so" "$so"
"$ndk_bin/llvm-strip" --strip-unneeded "$so"
python3 "$RUNE_TOOLKIT/scripts/check_android_so.py" --so "$so" --clang "$compiler" \
  --nm "$ndk_bin/llvm-nm" --readelf "$ndk_bin/llvm-readelf" --require-symbol JNI_OnLoad \
  --require-symbol Java_com_stillm8_runemusic_preview_RuneMusicApplication_installAudioContext \
  --require-symbol Java_com_stillm8_runemusic_preview_RuneMusicApplication_playbackCommand \
  --require-symbol Java_com_stillm8_runemusic_preview_RuneMusicApplication_setPlaybackVisible
kotlinc -cp "$android_jar" -jvm-target 11 -d "$work/host.jar" \
  "$RUNE_TOOLKIT"/crates/rune/android/src/main/java/dev/rune/*.kt android/*.kt
kotlin_root="${KOTLIN_HOME:-$(cd "$(dirname "$(command -v kotlinc)")/.." && pwd -P)}"
"$buildtools/d8" --lib "$android_jar" --min-api 26 --output "$work/dex" "$work/host.jar" "$kotlin_root/lib/kotlin-stdlib.jar"
cp "$work"/dex/*.dex "$work/input/"
cp "$RUNE_TOOLKIT/LICENSE" "$work/input/assets/notices/Rune-LICENSE.txt"
cp "$RUNE_TOOLKIT/THIRD_PARTY_NOTICES.md" "$work/input/assets/notices/Rune-THIRD-PARTY-NOTICES.md"
cp android/OPEN-MUSIC-NOTICES.txt "$work/input/assets/notices/OPEN-MUSIC.txt"
"$buildtools/aapt2" compile --dir android/res -o "$work/res.zip"
"$buildtools/aapt2" link -I "$android_jar" --manifest android/AndroidManifest.xml "$work/res.zip" -o "$work/unbound.apk"
(cd "$work/input"; zip -q -8 "$work/unbound.apk" ./*.dex "lib/$abi/libspotify_rune.so" assets/notices/*)
"$buildtools/zipalign" -f 4 "$work/unbound.apk" "$work/aligned.apk"
"$buildtools/zipalign" -c 4 "$work/aligned.apk"
"$buildtools/apksigner" sign --ks "$RUNE_PREVIEW_KEYSTORE" --ks-pass env:RUNE_PREVIEW_KEY_PASS \
  --ks-key-alias "${RUNE_PREVIEW_KEY_ALIAS:-runepreview}" --out "$work/signed.apk" "$work/aligned.apk"
"$buildtools/apksigner" verify --verbose "$work/signed.apk"
apk="$destination/Stillwave-Android-Preview-$abi.apk"
cp "$work/signed.apk" "$apk"
sha256sum "$apk"
