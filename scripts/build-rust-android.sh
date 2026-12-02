#!/usr/bin/env bash
set -euo pipefail

mode=${1:?Specify bindings, debug or release}
destination=${2:?Specify output directory}
mkdir -p "$destination"

if [[ "$mode" == bindings ]]; then
    cargo build --locked -p analyzer-ffi --features bindgen --lib --bin uniffi-bindgen
    case "$(uname -s)" in
        Darwin) extension=dylib ;;
        Linux) extension=so ;;
        *) echo "Binding generation supports macOS and Linux." >&2; exit 1 ;;
    esac
    cargo run --locked -p analyzer-ffi --features bindgen --bin uniffi-bindgen -- \
        generate --library "${CARGO_TARGET_DIR:-target}/debug/libchat_analyzer.$extension" \
        --language kotlin --no-format --out-dir "$destination"
    exit
fi

set -- build --locked -p analyzer-ffi --lib
case "$mode" in
    debug) ;;
    release) set -- "$@" --release ;;
    *) echo "Unknown build mode: $mode" >&2; exit 1 ;;
esac
cargo ndk --target arm64-v8a --platform 29 --output-dir "$destination" "$@"
