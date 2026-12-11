#!/usr/bin/env bash
# Prepares an Ubuntu machine (developer box or CI runner) to build and check this repo:
#   1. the Tauri system libraries (apt),
#   2. the Rust toolchain pinned in rust-toolchain.toml (rustup),
#   3. Node.js pinned in package.json "engines.node",
#   4. pnpm pinned in package.json "packageManager",
#   5. the JS dependencies (pnpm install --frozen-lockfile).
# Each step skips what is already installed, so the script is safe to re-run.
# Node.js and pnpm go under ~/.local; nothing edits your shell profile.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"
original_path="$PATH"

bin_dir="${XDG_BIN_HOME:-$HOME/.local/bin}"
node_root="${XDG_DATA_HOME:-$HOME/.local/share}/not3-node"
cargo_bin="${CARGO_HOME:-$HOME/.cargo}/bin"

apt_packages=(
  build-essential curl ca-certificates xz-utils pkg-config patchelf
  libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev libdbus-1-dev libxdo-dev
)

log() { printf '==> %s\n' "$*"; }

as_root() {
  if [[ $EUID -eq 0 ]]; then "$@"; else sudo "$@"; fi
}

# Reads a top-level string field from package.json without needing Node.js.
package_json_field() {
  sed -n "s/^  \"$1\": \"\\(.*\\)\",\\{0,1\\}$/\\1/p" package.json | head -n1
}

install_system_packages() {
  local missing=()
  for pkg in "${apt_packages[@]}"; do
    dpkg-query -W -f='${Status}' "$pkg" 2>/dev/null | grep -q 'install ok installed' || missing+=("$pkg")
  done
  if [[ ${#missing[@]} -eq 0 ]]; then
    log "System packages: already installed"
    return
  fi
  log "System packages: installing ${missing[*]}"
  as_root apt-get update
  as_root env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends "${missing[@]}"
}

# True when the directory exists and is writable, or can be created by this user.
writable_dir() {
  local dir="$1"
  while [[ ! -e $dir ]]; do dir="$(dirname "$dir")"; done
  [[ -w $dir ]]
}

# True when the command exists and starts. A rustup found on PATH can be a stale wrapper whose
# target was removed (seen on the self-hosted runner: /usr/local/bin/rustup -> /usr/local/cargo).
runs() {
  [[ -n $1 && -x $1 ]] && "$1" --help >/dev/null 2>&1
}

# A shared Rust install this user cannot write (for example a root-owned /usr/local/rustup on a
# CI image) is left alone; the user gets a private one under ~/.rustup and ~/.cargo instead.
rust_home_overridden=0

install_rust() {
  if ! writable_dir "${RUSTUP_HOME:-$HOME/.rustup}" || ! writable_dir "${CARGO_HOME:-$HOME/.cargo}"; then
    log "Rust: ${RUSTUP_HOME:-$HOME/.rustup} is not writable, using a per-user install"
    export RUSTUP_HOME="$HOME/.rustup" CARGO_HOME="$HOME/.cargo"
    cargo_bin="$CARGO_HOME/bin"
    rust_home_overridden=1
  fi
  local rustup
  if runs "$cargo_bin/rustup"; then
    rustup="$cargo_bin/rustup"
  elif [[ $rust_home_overridden -eq 0 ]] && runs "$(command -v rustup)"; then
    rustup="$(command -v rustup)"
  else
    log "Rust: installing rustup"
    curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs |
      sh -s -- -y --profile minimal --default-toolchain none --no-modify-path
    rustup="$cargo_bin/rustup"
  fi
  log "Rust: installing the toolchain from rust-toolchain.toml"
  "$rustup" toolchain install
}

node_arch() {
  case "$(uname -m)" in
    x86_64) echo x64 ;;
    aarch64 | arm64) echo arm64 ;;
    *) echo "Unsupported CPU architecture: $(uname -m)" >&2; exit 1 ;;
  esac
}

install_node() {
  local version arch dir tarball tmp
  version="$(sed -n 's/^    "node": "\(.*\)"$/\1/p' package.json | head -n1)"
  [[ -n $version ]] || { echo "package.json has no engines.node" >&2; exit 1; }
  arch="$(node_arch)"
  dir="$node_root/v$version"
  if [[ -x "$dir/bin/node" ]]; then
    log "Node.js: v$version already installed"
  else
    log "Node.js: installing v$version ($arch)"
    tarball="node-v$version-linux-$arch.tar.xz"
    tmp="$(mktemp -d)"
    trap 'rm -rf "$tmp"' RETURN
    curl -fsSL -o "$tmp/$tarball" "https://nodejs.org/dist/v$version/$tarball"
    curl -fsSL -o "$tmp/SHASUMS256.txt" "https://nodejs.org/dist/v$version/SHASUMS256.txt"
    (cd "$tmp" && grep " $tarball\$" SHASUMS256.txt | sha256sum -c -)
    mkdir -p "$dir"
    tar -xJf "$tmp/$tarball" -C "$dir" --strip-components=1
  fi
  mkdir -p "$bin_dir"
  ln -sf "$dir/bin/node" "$dir/bin/npm" "$dir/bin/npx" "$bin_dir/"
}

install_pnpm() {
  local spec version node_bin
  spec="$(package_json_field packageManager)"
  version="${spec#pnpm@}"
  version="${version%%+*}"
  node_bin="$(dirname "$(readlink -f "$bin_dir/node")")"
  if [[ -x "$node_bin/pnpm" ]] && [[ "$(PATH="$node_bin:$PATH" "$node_bin/pnpm" --version)" == "$version" ]]; then
    log "pnpm: $version already installed"
  else
    log "pnpm: installing $version"
    PATH="$node_bin:$PATH" "$node_bin/npm" install --global --no-fund --no-audit "pnpm@$version"
  fi
  ln -sf "$node_bin/pnpm" "$node_bin/pnpx" "$bin_dir/"
}

export_path() {
  export PATH="$bin_dir:$cargo_bin:$PATH"
  # On GitHub Actions, later steps get the same PATH.
  if [[ -n ${GITHUB_PATH:-} ]]; then
    printf '%s\n' "$cargo_bin" "$bin_dir" >>"$GITHUB_PATH"
    if [[ $rust_home_overridden -eq 1 ]]; then
      printf 'RUSTUP_HOME=%s\nCARGO_HOME=%s\n' "$RUSTUP_HOME" "$CARGO_HOME" >>"$GITHUB_ENV"
    fi
  fi
}

install_system_packages
install_rust
install_node
install_pnpm
export_path

log "JS dependencies: pnpm install --frozen-lockfile"
pnpm install --frozen-lockfile

case ":$original_path:" in
  *":$bin_dir:"*) ;;
  *) log "Add $bin_dir and $cargo_bin to your PATH to use node, pnpm and cargo in new shells." ;;
esac
if [[ $rust_home_overridden -eq 1 && -z ${GITHUB_ENV:-} ]]; then
  log "Rust is installed per user. Set RUSTUP_HOME=$RUSTUP_HOME and CARGO_HOME=$CARGO_HOME in your shell."
fi
log "Setup complete."
