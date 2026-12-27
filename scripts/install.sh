#!/bin/sh
# Install the parrot binary from a GitHub release.
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/ghassan-gaidi/parrot/main/scripts/install.sh | sh
#
# Environment:
#   PARROT_VERSION      Release version to install (default: latest).
#   PARROT_INSTALL_DIR  Directory for the binary (default: $HOME/.local/bin).
set -eu

repo="ghassan-gaidi/parrot"
version="${PARROT_VERSION:-latest}"
bin_dir="${PARROT_INSTALL_DIR:-$HOME/.local/bin}"

os="$(uname -s)"
arch="$(uname -m)"
case "$os" in
  Linux) os_part="unknown-linux-gnu" ;;
  Darwin) os_part="apple-darwin" ;;
  *)
    echo "parrot: unsupported operating system: $os" >&2
    exit 1
    ;;
esac
case "$arch" in
  x86_64 | amd64) arch_part="x86_64" ;;
  arm64 | aarch64) arch_part="aarch64" ;;
  *)
    echo "parrot: unsupported CPU: $arch" >&2
    exit 1
    ;;
esac
if [ "$os_part" = "unknown-linux-gnu" ] && [ "$arch_part" != "x86_64" ]; then
  echo "parrot: prebuilt Linux archives support x86_64 only." >&2
  echo "Use: cargo install --locked parrot-audit" >&2
  exit 1
fi

target="${arch_part}-${os_part}"
if [ "$version" = "latest" ]; then
  base="https://github.com/${repo}/releases/latest/download"
else
  base="https://github.com/${repo}/releases/download/v${version#v}"
fi
archive="parrot-${target}.tar.gz"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT INT TERM

echo "Downloading ${archive} ..."
curl -fsSL "$base/$archive" -o "$tmp/$archive"
curl -fsSL "$base/$archive.sha256" -o "$tmp/$archive.sha256"

if command -v sha256sum >/dev/null 2>&1; then
  (cd "$tmp" && sha256sum -c "$archive.sha256" >/dev/null)
elif command -v shasum >/dev/null 2>&1; then
  (cd "$tmp" && shasum -a 256 -c "$archive.sha256" >/dev/null)
else
  echo "parrot: no sha256sum or shasum found; skipping the checksum check" >&2
fi

tar -xzf "$tmp/$archive" -C "$tmp"
mkdir -p "$bin_dir"
if command -v install >/dev/null 2>&1; then
  install -m 755 "$tmp/parrot" "$bin_dir/parrot"
else
  cp "$tmp/parrot" "$bin_dir/parrot"
  chmod 755 "$bin_dir/parrot"
fi

echo "Installed parrot to $bin_dir/parrot"
case ":$PATH:" in
  *":$bin_dir:"*) ;;
  *) echo "Add $bin_dir to PATH: export PATH=\"$bin_dir:\$PATH\"" ;;
esac
"$bin_dir/parrot" --version
