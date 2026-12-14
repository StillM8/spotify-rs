# Rune Music for Android (preview)

The Android app uses the same Rust state, views, local decoder, and OpenSubsonic client as desktop. Rune's native Android Activity hosts it directly, without Electron or a WebView.

- Package: `com.stillm8.runemusic.preview`. The phone build is ARM64 (Android 8.0 or newer). The x86_64 variant is for emulator testing.
- Local audio uses Android's document picker for MP3/FLAC, copies only the selected file into the active profile, and plays the copy. Deleting a library entry does not delete the source file. Imported audio is app-private and doesn't survive uninstall.
- OpenSubsonic connections require HTTPS (HTTP is available for loopback fixtures). The preview uses the existing buffered server playback and does not claim progressive streaming.
- Spotify opens the official service. There is no in-app Spotify login/playback in the Android preview. Background audio, lock-screen controls, and native phone/device coverage are not release-tested.
- Android owns system bars, document picker, and its keyboard. The Rune UI respects their insets. The preview does not need broad filesystem permissions.

## Building

Use `android/build-preview.sh arm64-v8a` with the signing environment variables it names. Use Rust with `aarch64-linux-android` and/or `x86_64-linux-android`, Android SDK API 36 and Build Tools 36, NDK r28c, JDK, and Kotlin compiler. Use the exact Rune upstream revision pinned in the workspace Cargo.toml for the Kotlin sources; do not mix Kotlin from one revision with the Rust host from another.

`cargo build --locked -p spotify-rune --lib --target aarch64-linux-android`: set Cargo's target linker and cc-rs's CC to the NDK API-26 clang for the chosen target, AR to LLVM ar, and ANDROID_NDK_HOME to the NDK directory for vendored OpenSSL. For a preview, Rune's development renderer can be built with its dev-package debug assertions and overflow checks disabled if needed.

Compile `android/RuneMusicApplication.kt` with the pinned toolkit's `crates/rune/android/src/main/java/dev/rune/*.kt` against `android.jar`. Run D8 with the Kotlin standard library and `--min-api 26`. Package its dex and `lib/<ABI>/libspotify_rune.so` using `android/AndroidManifest.xml` and `android/res`, align, and sign with the preview certificate. Verify signatures, ABI, 16 KiB ELF load alignment, and the JNI exports before installing. Never commit signing keys, passwords, audio files or build outputs.
