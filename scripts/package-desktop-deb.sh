#!/usr/bin/env bash
# Turn the .deb that Tauri builds for the desktop app into the one for the apt repository.
# Tauri always names it "pelty-mail" with the plain version, so apt would never see an update.
#
#   PACKAGE_CHANNEL=prod|dev  RELEASE_VERSION=1.2.3  ./scripts/package-desktop-deb.sh PeltyMail_*.deb
#
# Same names and versions as the server packages (build-packages.sh), in dist/packages/:
#   prod -> peltymail-desktop      version RELEASE_VERSION (e.g. 1.2.3)
#   dev  -> peltymail-desktop-dev  version <app version>~dev+<UTC timestamp>.<short sha>
set -euo pipefail

[[ $# -gt 0 ]] || { echo "usage: $0 <deb>..." >&2; exit 1; }
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${OUT_DIR:-$ROOT/dist/packages}"
app_version="$(grep -m1 '^version' "$ROOT/desktop/Cargo.toml" | cut -d'"' -f2)"

case "${PACKAGE_CHANNEL:-prod}" in
  dev)
    name=peltymail-desktop-dev
    other=peltymail-desktop
    sha="$(git -C "$ROOT" rev-parse --short=7 HEAD 2>/dev/null || echo local)"
    version="${app_version}~dev+$(date -u +%Y%m%d%H%M%S).${sha}"
    ;;
  prod)
    name=peltymail-desktop
    other=peltymail-desktop-dev
    version="${RELEASE_VERSION:-$app_version}"
    version="${version#v}"
    ;;
  *) echo "PACKAGE_CHANNEL must be prod or dev" >&2; exit 1 ;;
esac
# '-' separates the package release.
version="${version//-/\~}-1"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$OUT"

for deb in "$@"; do
  [[ -f "$deb" ]] || { echo "File not found: $deb" >&2; exit 1; }
  rm -rf "$work/pkg"
  dpkg-deb -R "$deb" "$work/pkg"
  control="$work/pkg/DEBIAN/control"
  # "pelty-mail" is the file from the release page, which installs to the same paths.
  sed -i \
    -e "s/^Package: .*/Package: $name/" \
    -e "s/^Version: .*/Version: $version/" \
    -e "s/^Maintainer: .*/Maintainer: MythicalSystems <support@mythicalsystems.org>/" \
    -e "/^Conflicts: /d; /^Replaces: /d" \
    -e "/^Architecture: /a Conflicts: $other, pelty-mail\nReplaces: $other, pelty-mail" \
    "$control"
  file="$OUT/${name}_${version}_$(dpkg-deb -f "$deb" Architecture).deb"
  dpkg-deb --root-owner-group -Zgzip -b "$work/pkg" "$file"
done
