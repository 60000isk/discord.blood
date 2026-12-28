#!/usr/bin/env sh
set -eu
cd "$(dirname "$0")/.."
manifest=voice/native/Cargo.toml
target=voice/native/target
cargo test --locked --release --manifest-path "$manifest" --target-dir "$target"
cargo build --locked --release --manifest-path "$manifest" --target-dir "$target"
mkdir -p voice/lib
case "$(uname -s)" in
  Linux)
    cp "$target/release/libdiscord_blood_dave.so" voice/lib/
    export LD_LIBRARY_PATH="$PWD/voice/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    ;;
  Darwin)
    cp "$target/release/libdiscord_blood_dave.dylib" voice/lib/
    export DYLD_LIBRARY_PATH="$PWD/voice/lib${DYLD_LIBRARY_PATH:+:$DYLD_LIBRARY_PATH}"
    ;;
  *) echo "Use voice/build.ps1 for Windows x64 MSVC" >&2; exit 1 ;;
esac
blood build voice.main -o voice_bot
./voice_bot check
