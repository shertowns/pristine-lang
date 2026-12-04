#!/bin/sh
# Install the pinned runner under tools/.bin. An optional argument supplies
# a previously downloaded release archive, which undergoes the same check.
set -eu
version=0.11.2
case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) asset=macos-aarch64; sha=36f4fddf552d1f18d33dfde431085a57a849f4f76b400dcaeca4d81a95557593 ;;
    Darwin-x86_64) asset=macos-x86_64; sha=6cc504d9910ec77f0c5b06bfe3d0a3bbf0d68220115eb8a84418ec0d0f71988a ;;
    Linux-aarch64) asset=linux-aarch64; sha=54cddb21812ef229769036b63ddd69ab1fecdc66f72ee1559f5c7874bf2ec33a ;;
    Linux-x86_64) asset=linux-x86_64; sha=319d7ffaca3a0c18ce3bea918f05a9c4d92baec66b9dde4b497d528bdead6b7e ;;
    *) echo "Unsupported platform: $(uname -sm)" >&2; exit 1 ;;
esac
dest=$(cd "$(dirname "$0")" && pwd)/.bin
mkdir -p "$dest"
work=$(mktemp -d "$dest/.setup.XXXXXX")
trap 'rm -rf "$work"' EXIT
archive=${1:-"$work/lune.zip"}
if [ "$#" -eq 0 ]; then
    curl -fLsS "https://github.com/lune-org/lune/releases/download/v$version/lune-$version-$asset.zip" -o "$archive"
fi
if command -v sha256sum >/dev/null 2>&1; then
    digest=$(sha256sum < "$archive")
else
    digest=$(shasum -a 256 < "$archive")
fi
[ "${digest%% *}" = "$sha" ] || { echo "Lune archive SHA-256 mismatch" >&2; exit 1; }
unzip -p "$archive" lune > "$work/lune"
chmod +x "$work/lune"
"$work/lune" --version
mv -f "$work/lune" "$dest/lune"
