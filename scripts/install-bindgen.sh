#!/usr/bin/env bash
set -euo pipefail
dest="${1:?provide the destination directory}"
version=0.2.131
if [[ $(uname -sm) != 'Linux x86_64' ]]; then
	echo "Install wasm-bindgen-cli $version using cargo install wasm-bindgen-cli --version =$version --locked" >&2
	exit 1
fi
archive=$(mktemp)
trap 'rm -f "$archive"' EXIT
curl -fsSL --retry 3 "https://github.com/wasm-bindgen/wasm-bindgen/releases/download/$version/wasm-bindgen-$version-x86_64-unknown-linux-musl.tar.gz" -o "$archive"
echo "98086fb6ceb07d67906c476c7d1ea86fa1a0c6b8ccf5d1023acdaf7088fec862  $archive" | sha256sum -c
mkdir -p "$dest"
tar -xzf "$archive" -C "$dest" --strip-components=1 --wildcards '*/wasm-bindgen'
