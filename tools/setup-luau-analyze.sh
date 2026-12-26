#!/bin/sh
# Archive digests from https://api.github.com/repos/luau-lang/luau/releases/tags/0.720
set -eu
version=0.720
case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) asset=macos; sha=1c296154ebd57cad2a8e6c384099da7695cb46c810733f3a08a23407d0dbdad9 ;;
    Linux-x86_64) asset=ubuntu; sha=3a829349ad064229f4c56b2ac79eebaafbb3f1c1abeba4b692d07957e8e2cd6c ;;
    *) echo "Unsupported platform: $(uname -sm)" >&2; exit 1 ;;
esac
dest=$(cd "$(dirname "$0")" && pwd)/.bin
mkdir -p "$dest"
work=$(mktemp -d "$dest/.setup.XXXXXX")
trap 'rm -rf "$work"' EXIT
archive=${1:-"$work/luau.zip"}
if [ "$#" -eq 0 ]; then
    curl -fLsS "https://github.com/luau-lang/luau/releases/download/$version/luau-$asset.zip" -o "$archive"
fi
if command -v sha256sum >/dev/null 2>&1; then
    digest=$(sha256sum < "$archive")
else
    digest=$(shasum -a 256 < "$archive")
fi
[ "${digest%% *}" = "$sha" ] || { echo "Luau archive SHA-256 mismatch" >&2; exit 1; }
for tool in luau-analyze luau-compile; do
    unzip -p "$archive" "$tool" > "$work/$tool"
    chmod +x "$work/$tool"
    "$work/$tool" --help >/dev/null
done
mv -f "$work/luau-analyze" "$dest/luau-analyze"
mv -f "$work/luau-compile" "$dest/luau-compile"
