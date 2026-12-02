#!/usr/bin/env bash
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}
: "${sdk:?Set ANDROID_HOME to the Android SDK directory.}"
export ANDROID_HOME="$sdk"
build_tools="$sdk/build-tools/36.0.0"
mode=${1:-release}

case "$mode" in
    debug)
        android/gradlew -p android :app:assembleDebug
        echo "$root/android/app/build/outputs/apk/debug/app-debug.apk"
        exit
        ;;
    release) ;;
    *) echo "Usage: scripts/build-android.sh [debug|release]" >&2; exit 1 ;;
esac

android/gradlew -p android :app:assembleRelease
unsigned="$root/android/app/build/outputs/apk/release/app-release-unsigned.apk"
output_dir="${CHAT_ANALYZER_OUTPUT_DIR:-$root/dist}"
mkdir -p "$output_dir"
if [[ -n "${CHAT_ANALYZER_SIGNING_STORE:-}" ]]; then
    : "${CHAT_ANALYZER_SIGNING_STORE:?Specify an existing release keystore.}"
    : "${CHAT_ANALYZER_SIGNING_ALIAS:?Set the release signing alias.}"
    : "${CHAT_ANALYZER_SIGNING_STORE_PASSWORD:?Set the release keystore password.}"
    : "${CHAT_ANALYZER_SIGNING_KEY_PASSWORD:?Set the release key password.}"
    output="$output_dir/Chat-Analyzer-0.1.3-arm64.apk"
else
    if [[ "${CHAT_ANALYZER_LOCAL_SIGNING:-}" != 1 ]]; then
        cp "$unsigned" "$output_dir/Chat-Analyzer-0.1.3-arm64-unsigned.apk"
        echo "$output_dir/Chat-Analyzer-0.1.3-arm64-unsigned.apk"
        exit
    fi
    export CHAT_ANALYZER_SIGNING_STORE="$root/.local/signing/preview.p12"
    export CHAT_ANALYZER_SIGNING_ALIAS=preview
    export CHAT_ANALYZER_SIGNING_STORE_PASSWORD=preview-only
    export CHAT_ANALYZER_SIGNING_KEY_PASSWORD=preview-only
    mkdir -p "$(dirname "$CHAT_ANALYZER_SIGNING_STORE")"
    if [[ ! -f "$CHAT_ANALYZER_SIGNING_STORE" ]]; then
        ( umask 077
          "${JAVA_HOME:+$JAVA_HOME/bin/}keytool" -genkeypair -storetype PKCS12 \
            -keystore "$CHAT_ANALYZER_SIGNING_STORE" -alias "$CHAT_ANALYZER_SIGNING_ALIAS" \
            -storepass:env CHAT_ANALYZER_SIGNING_STORE_PASSWORD -keypass:env CHAT_ANALYZER_SIGNING_KEY_PASSWORD \
            -dname "CN=Chat Analyzer Local Preview" -keyalg RSA -keysize 2048 -validity 3650 )
    fi
    output="$output_dir/Chat-Analyzer-0.1.3-arm64-preview.apk"
fi

temporary=$(mktemp -d "$output_dir/.signing.XXXXXX")
trap 'rm -rf "$temporary"' EXIT
"$build_tools/zipalign" -P 16 -f 4 "$unsigned" "$temporary/aligned.apk"
"$build_tools/apksigner" sign --ks "$CHAT_ANALYZER_SIGNING_STORE" --ks-key-alias "$CHAT_ANALYZER_SIGNING_ALIAS" \
    --ks-pass env:CHAT_ANALYZER_SIGNING_STORE_PASSWORD --key-pass env:CHAT_ANALYZER_SIGNING_KEY_PASSWORD \
    --v4-signing-enabled false --out "$temporary/signed.apk" "$temporary/aligned.apk"
"$build_tools/apksigner" verify --verbose "$temporary/signed.apk"
"$build_tools/zipalign" -c -P 16 4 "$temporary/signed.apk"
mv -f "$temporary/signed.apk" "$output"
echo "$output"
