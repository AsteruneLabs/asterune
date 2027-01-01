#!/usr/bin/env bash
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
source "$HOME/.cargo/android-env.sh"
abi="${ABI:-x86_64}"
case "$abi" in
  x86_64) target=x86_64-linux-android ;;
  arm64-v8a) target=aarch64-linux-android ;;
  *) echo "unknown ABI $abi" >&2; exit 2 ;;
esac
cd "$here/.."
cargo build -p asterune-android -p asterune-bridge-jni --target "$target" --profile "${PROFILE:-release}"
libs="engine/platform/android/app/src/main/jniLibs/$abi"
mkdir -p "$libs"
cp "target/$target/${PROFILE:-release}/libasterune_game.so" "$libs/"
cp "target/$target/${PROFILE:-release}/libasterune_bridge.so" "$libs/"
cp "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/sysroot/usr/lib/$target/libc++_shared.so" "$libs/"
export JAVA_HOME="${JAVA_HOME:-/var/lib/flatpak/app/com.google.AndroidStudio/current/active/files/extra/jbr}"
(cd engine/platform/android && ./gradlew -q assembleBridgeDebug)
adb="$ANDROID_HOME/platform-tools/adb"
"$adb" install -r engine/platform/android/app/build/outputs/apk/bridge/debug/app-bridge-debug.apk
if [ "${PLAY:-1}" = 1 ]; then
  "$adb" logcat -c
  "$adb" shell am start -n com.asterune.bridge/.MainActivity ${PLAY_ARGS:---ez play_files true}
fi
