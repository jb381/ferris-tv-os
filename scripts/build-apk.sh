#!/usr/bin/env bash
set -euo pipefail

# Build a signed pure-Rust Android TV APK (zero Java/DEX, android:hasCode="false").
# Usage:
#   ./scripts/build-apk.sh [--abi universal|armv7|arm64] [--out path/to/output.apk]
#
# Environment variables:
#   ANDROID_NDK_HOME  Path to Android NDK (e.g. .../android-ndk-r27c)
#   ANDROID_SDK_ROOT  Path to Android SDK containing platforms/android-30+ and build-tools/
#   JAVA_HOME         Optional JDK/JRE path (for keytool & apksigner)
#   KEYSTORE_PATH     Optional path to signing .jks keystore (auto-generated in build/ if unset)
#   KEYSTORE_PASS     Optional keystore password (default: rusthome123)
#   KEY_ALIAS         Optional key alias (default: rusthome)

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ABI="universal"
OUT_APK=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --abi) ABI="$2"; shift 2 ;;
    --out) OUT_APK="$2"; shift 2 ;;
    -h|--help)
      sed -n '3,16p' "$0"
      exit 0
      ;;
    *) echo "Unknown arg: $1" >&2; exit 1 ;;
  esac
done

NDK="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}"
SDK="${ANDROID_SDK_ROOT:-${ANDROID_HOME:-}}"
if [[ -z "$NDK" || ! -d "$NDK" ]]; then
  echo "Error: Set ANDROID_NDK_HOME to your Android NDK directory." >&2
  exit 1
fi
if [[ -z "$SDK" || ! -d "$SDK" ]]; then
  echo "Error: Set ANDROID_SDK_ROOT to your Android SDK directory." >&2
  exit 1
fi

HOST_OS="$(uname -s | tr '[:upper:]' '[:lower:]')"
case "$HOST_OS" in
  linux) NDK_HOST="linux-x86_64" ;;
  darwin) NDK_HOST="darwin-x86_64" ;;
  *) echo "Unsupported host OS: $HOST_OS" >&2; exit 1 ;;
esac

NDK_BIN="$NDK/toolchains/llvm/prebuilt/$NDK_HOST/bin"
BT="$(find "$SDK/build-tools" -maxdepth 2 -name aapt2 -exec dirname {} \; | sort -V | tail -n 1)"
PLAT="$(find "$SDK/platforms" -maxdepth 2 -name android.jar | sort -V | tail -n 1)"

if [[ -z "$BT" || -z "$PLAT" ]]; then
  echo "Error: Could not find aapt2 in $SDK/build-tools or android.jar in $SDK/platforms." >&2
  exit 1
fi

if [[ -n "${JAVA_HOME:-}" && -d "$JAVA_HOME/bin" ]]; then
  export PATH="$JAVA_HOME/bin:$PATH"
fi
export PATH="$BT:$NDK_BIN:$PATH"

BUILD="$ROOT/build/$ABI"
mkdir -p "$BUILD"
OUT_APK="${OUT_APK:-$ROOT/build/ferris-tv-os-${ABI}.apk}"

build_target() {
  local rust_triple="$1"
  local clang_prefix="$2"
  echo "=== Compiling Rust ($rust_triple) ==="
  local env_triple
  env_triple="$(echo "$rust_triple" | tr '[:lower:]-' '[:upper:]_')"
  (
    cd "$ROOT"
    eval "export CARGO_TARGET_${env_triple}_LINKER=\"$NDK_BIN/${clang_prefix}30-clang\""
    eval "export CARGO_TARGET_${env_triple}_AR=\"$NDK_BIN/llvm-ar\""
    cargo build --release --target "$rust_triple"
  )
}

SO_ENTRIES=()
case "$ABI" in
  armv7)
    build_target "armv7-linux-androideabi" "armv7a-linux-androideabi"
    SO_ENTRIES+=("armeabi-v7a:$ROOT/target/armv7-linux-androideabi/release/libferris_tv_os.so")
    ;;
  arm64)
    build_target "aarch64-linux-android" "aarch64-linux-android"
    SO_ENTRIES+=("arm64-v8a:$ROOT/target/aarch64-linux-android/release/libferris_tv_os.so")
    ;;
  universal)
    build_target "armv7-linux-androideabi" "armv7a-linux-androideabi"
    build_target "aarch64-linux-android" "aarch64-linux-android"
    SO_ENTRIES+=("armeabi-v7a:$ROOT/target/armv7-linux-androideabi/release/libferris_tv_os.so")
    SO_ENTRIES+=("arm64-v8a:$ROOT/target/aarch64-linux-android/release/libferris_tv_os.so")
    ;;
  *)
    echo "Unsupported --abi '$ABI' (expected universal, armv7, or arm64)" >&2
    exit 1
    ;;
esac

echo "=== Packaging APK with aapt2 ==="
"$BT/aapt2" compile --dir "$ROOT/android/res" -o "$BUILD/res.zip"
"$BT/aapt2" link \
  -I "$PLAT" \
  --manifest "$ROOT/android/AndroidManifest.xml" \
  -o "$BUILD/unaligned.apk" \
  "$BUILD/res.zip"

python3 - "$BUILD/unaligned.apk" "${SO_ENTRIES[@]}" <<'PY'
import sys, zipfile
apk_path = sys.argv[1]
with zipfile.ZipFile(apk_path, "a") as z:
    for spec in sys.argv[2:]:
        abi, so_path = spec.split(":", 1)
        z.write(so_path, f"lib/{abi}/libferris_tv_os.so", compress_type=zipfile.ZIP_STORED)
PY

echo "=== Aligning & Signing APK ==="
"$BT/zipalign" -f -p 4 "$BUILD/unaligned.apk" "$BUILD/aligned.apk"

KEYSTORE="${KEYSTORE_PATH:-$ROOT/build/debug-ferristv.jks}"
KEYPASS="${KEYSTORE_PASS:-ferristv123}"
ALIAS="${KEY_ALIAS:-ferristv}"

if [[ ! -f "$KEYSTORE" ]]; then
  keytool -genkeypair -noprompt \
    -keystore "$KEYSTORE" \
    -storepass "$KEYPASS" \
    -keypass "$KEYPASS" \
    -alias "$ALIAS" \
    -keyalg RSA -keysize 2048 -validity 10000 \
    -dname "CN=FerrisTV OS, OU=TV, O=OpenSource, L=Local, ST=Local, C=DE"
fi

"$BT/apksigner" sign \
  --ks "$KEYSTORE" \
  --ks-pass "pass:$KEYPASS" \
  --key-pass "pass:$KEYPASS" \
  --ks-key-alias "$ALIAS" \
  --out "$OUT_APK" \
  "$BUILD/aligned.apk"

"$BT/apksigner" verify --verbose "$OUT_APK" | head -n 8
ls -lh "$OUT_APK"
