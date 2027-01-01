#!/bin/sh
set -eu
version=0.41.0
exe=r-engine
case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) asset=macos-aarch64; sha=4fe3bc6b17852210cb336ff75a7d845db7ffd0a10b352fe1f71e59955c08c12c ;;
    Linux-x86_64) asset=linux-x86_64; sha=beb18a8342aff62614cc40defdd2b769bed544d56893b5a27eea059b075f1aa2 ;;
    MINGW*-x86_64|MSYS*-x86_64|CYGWIN*-x86_64)
        asset=windows-x86_64
        sha=5b335a303f277a0c64ab252aca624e32170b8a8d3fa5e6950d03a8fa3cd32dea
        exe=r-engine.exe ;;
    *) echo "Unsupported platform: $(uname -sm)" >&2; exit 1 ;;
esac
dest=$(cd "$(dirname "$0")" && pwd)/.bin
mkdir -p "$dest"
work=$(mktemp -d "$dest/.setup.XXXXXX")
trap 'rm -rf "$work"' EXIT
archive=${1:-"$work/r-engine.zip"}
if [ "$#" -eq 0 ]; then
    curl -fLsS "https://github.com/Anime-Vanguards/r-engine/releases/download/v$version/r-engine-$version-$asset.zip" -o "$archive"
fi
if command -v sha256sum >/dev/null 2>&1; then
    digest=$(sha256sum < "$archive")
else
    digest=$(shasum -a 256 < "$archive")
fi
[ "${digest%% *}" = "$sha" ] || { echo "r-engine archive SHA-256 mismatch" >&2; exit 1; }
unzip -p "$archive" "$exe" > "$work/$exe"
chmod +x "$work/$exe"
"$work/$exe" --version
mv -f "$work/$exe" "$dest/$exe"
