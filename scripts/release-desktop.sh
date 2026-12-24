#!/usr/bin/env bash
# tauri-action runs this from the repository root with "build" and the matrix args.
set -euo pipefail

if [[ ${1:-} != build ]]; then
  exec pnpm exec tauri "$@"
fi

target=${NOT3_RELEASE_TARGET:?}
if [[ $target == *-linux-* ]]; then
  # The CLI supports deb compression, but the locked Rust tauri-utils rejects that
  # config field during compilation. Apply it only when bundling the built binary.
  # Both the AppImage SquashFS and the deb archives are compressed before signing.
  shift
  pnpm exec tauri build --no-bundle "$@"
  # linuxdeploy-plugin-appimage ships a zstd-only mksquashfs.
  LDAI_COMP=zstd pnpm exec tauri bundle "$@" \
    --config '{"bundle":{"linux":{"deb":{"compression":{"type":"xz","level":6}}}}}'
  exit 0
fi

# Windows uses the signed NSIS installer with native LZMA compression.
pnpm exec tauri "$@"
if [[ $target != *-apple-darwin || -z ${UPDATER_ARGS:-} ]]; then
  exit 0
fi

# Recompress only the gzip stream. Preserve Tauri's exact tar bytes (including
# the signed .app) and the archive name that existing macOS updaters expect.
bundle="${CARGO_TARGET_DIR:-src-tauri/target}/$target/release/bundle/macos"
name=$(node -p 'require("./src-tauri/tauri.conf.json").productName')
version=$(node -p 'require("./src-tauri/tauri.conf.json").version')
archive="$bundle/$name.app.tar.gz"
work=$(mktemp -d "$bundle/recompress.XXXXXXXX")
trap 'rm -f "$work/$name.app.tar.gz" "$work/$name.app.tar.gz.sig"; rmdir "$work"' EXIT
candidate="$work/$name.app.tar.gz"
gzip -dc "$archive" | gzip -9nc > "$candidate"
before=$(wc -c < "$archive")
after=$(wc -c < "$candidate")
echo "macOS updater $target (bytes): Tauri $before, gzip -9 $after"
if (( after < before )); then
  # Never let tauri-action publish a new archive with the old updater signature.
  pnpm exec tauri signer sign --app-version "$version" "$candidate"
  test -s "$candidate.sig"
  mv -f "$candidate.sig" "$archive.sig"
  mv -f "$candidate" "$archive"
fi
