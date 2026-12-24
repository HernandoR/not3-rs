#!/usr/bin/env bash
# Build on the target Linux architecture. The optional source archive is for offline tests.
set -euo pipefail
src=$(cd "$(dirname "$0")" && pwd)
input=$(realpath "$1")
out="$input.sfx"
work=$(mktemp -d)
trap 'rm -f -r "$work"' EXIT
version=1.5.7
archive=zstd-$version.tar.gz
if [[ -n ${2:-} ]]; then
  cp "$2" "$work/$archive"
else
  curl -fsSL --retry 3 "https://github.com/facebook/zstd/releases/download/v$version/$archive" -o "$work/$archive"
fi
cd "$work"
echo "eb33e51f49a15e023950cd7825ca74a4a2b43db8354825ac24fc1b7ee09e6fa3  $archive" | sha256sum -c -
tar xzf "$archive"
zstd_src="$work/zstd-$version"
single="$zstd_src/build/single_file_libs"
(cd "$single" && sh create_single_file_decoder.sh)
cp "$zstd_src/LICENSE" LICENSE
zstd -q -19 --single-thread --check "$input" -o payload.zst
# Embedding a read-only section avoids parsing ELF headers or reopening the running file.
"${CC:-musl-gcc}" -static -Os -s -ffunction-sections -fdata-sections \
  -Wl,--gc-sections,-z,noexecstack -I"$zstd_src/lib" \
  -DPAYLOAD_SIZE="$(wc -c < payload.zst)" -DOUTPUT_SIZE="$(wc -c < "$input")" \
  "$src/extract.c" "$single/zstddeclib.c" -o self-extractor
readelf -l -d self-extractor > elf.txt
if grep -Eq 'INTERP|NEEDED' elf.txt; then
  echo "Ferrum self-extractor must be statically linked" >&2
  exit 1
fi
./self-extractor --license | cmp - LICENSE
./self-extractor --stdout | cmp - "$input"
mv self-extractor "$out"
