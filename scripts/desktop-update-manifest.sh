#!/usr/bin/env bash
# Signs the desktop files in a folder and writes desktop-latest.json, which installed apps read
# to update themselves (desktop/src/update.rs).
#
#   TAURI_SIGNING_PRIVATE_KEY=...  ./scripts/desktop-update-manifest.sh <folder> <version> <download url>
#
# <version> must be the one the apps were built with (PELTYMAIL_BUILD_VERSION). It becomes part
# of every signature. .deb and .rpm are left out: the system updates those.
set -euo pipefail

[[ $# -eq 3 ]] || { echo "usage: $0 <folder> <version> <download url>" >&2; exit 1; }
[[ -n "${TAURI_SIGNING_PRIVATE_KEY:-}" ]] || { echo "TAURI_SIGNING_PRIVATE_KEY is not set" >&2; exit 1; }
dir=$1 version=$2 base=${3%/}
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD="${TAURI_SIGNING_PRIVATE_KEY_PASSWORD:-}"

platforms='{}'
add() { # <key> <file name pattern>
  local file sig
  file=$(find "$dir" -maxdepth 1 -name "$2" | head -n1)
  # one platform that failed to build does not hold back the others
  [[ -n "$file" ]] || { echo "no $1 ($2)" >&2; return 0; }
  npx --yes @tauri-apps/cli@2.13.1 signer sign --app-version "$version" "$file" >/dev/null
  sig=$(cat "$file.sig")
  rm "$file.sig"
  platforms=$(jq --arg k "$1" --arg s "$sig" --arg u "$base/$(basename "$file")" \
    '.[$k] = {signature: $s, url: $u}' <<<"$platforms")
}
add darwin-aarch64-app       '*_aarch64.app.tar.gz'
add darwin-x86_64-app        '*_x64.app.tar.gz'
add windows-x86_64-nsis      '*_x64-setup.exe'
add windows-x86_64-msi       '*_x64_*.msi'
add windows-aarch64-nsis     '*_arm64-setup.exe'
add windows-aarch64-msi      '*_arm64_*.msi'
add windows-i686-nsis        '*_x86-setup.exe'
add windows-i686-msi         '*_x86_*.msi'
add linux-x86_64-appimage    '*_amd64.AppImage'
add linux-aarch64-appimage   '*_aarch64.AppImage'

[[ "$platforms" != '{}' ]] || { echo "nothing to publish in $dir" >&2; exit 1; }
jq -n --arg v "$version" --arg d "$(date -u +%Y-%m-%dT%H:%M:%SZ)" --argjson p "$platforms" \
  '{version: $v, pub_date: $d, platforms: $p}' > "$dir/desktop-latest.json"
jq -r '"\(.version): \(.platforms | keys | join(", "))"' "$dir/desktop-latest.json"
