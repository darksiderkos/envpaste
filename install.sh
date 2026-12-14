#!/bin/sh
# Installs the envpaste CLI from a GitHub release: curl -fsSL <raw url of this file> | sh
# ENVPASTE_VERSION=v0.1.0 picks a release (default: latest).
# ENVPASTE_INSTALL_DIR picks the folder (default: ~/.local/bin).
set -eu

repo=darksiderkos/envpaste
dir=${ENVPASTE_INSTALL_DIR:-$HOME/.local/bin}
version=${ENVPASTE_VERSION:-latest}

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64 | Linux-amd64) target=x86_64-unknown-linux-musl ;;
  Linux-aarch64 | Linux-arm64) target=aarch64-unknown-linux-musl ;;
  Darwin-x86_64) target=x86_64-apple-darwin ;;
  Darwin-arm64) target=aarch64-apple-darwin ;;
  *)
    echo "envpaste: no prebuilt binary for $(uname -s) $(uname -m)." >&2
    echo "Build it instead: cargo install --locked --git https://github.com/$repo envpaste" >&2
    exit 1
    ;;
esac

if [ "$version" = latest ]; then
  base=https://github.com/$repo/releases/latest/download
else
  base=https://github.com/$repo/releases/download/$version
fi
base=${ENVPASTE_DOWNLOAD_BASE:-$base}
file=envpaste-$target

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -fsSL -o "$tmp/$file" "$base/$file"
curl -fsSL -o "$tmp/SHA256SUMS" "$base/SHA256SUMS"

grep " $file\$" "$tmp/SHA256SUMS" > "$tmp/expected" || {
  echo "envpaste: $file is not listed in SHA256SUMS" >&2
  exit 1
}
if command -v sha256sum > /dev/null; then check="sha256sum -c"; else check="shasum -a 256 -c"; fi
(cd "$tmp" && $check expected > /dev/null) || {
  echo "envpaste: checksum mismatch for $file" >&2
  exit 1
}

mkdir -p "$dir"
install -m 0755 "$tmp/$file" "$dir/envpaste"
echo "Installed $("$dir/envpaste" --version) to $dir/envpaste"
case ":$PATH:" in
  *":$dir:"*) ;;
  *) echo "Add $dir to your PATH." ;;
esac
