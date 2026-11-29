#!/usr/bin/env bash
# Build .deb and .rpm packages from the release archives.
#
#   PACKAGE_CHANNEL=prod|dev  RELEASE_VERSION=1.2.3  ./scripts/build-packages.sh <archives-dir>
#
# <archives-dir> holds peltymail-<version>-<target>.tar.gz for the Linux targets
# (what the Release workflow builds). Packages land in dist/packages/ and are listed
# in dist/packages/.manifest.
#   prod -> peltymail      version RELEASE_VERSION (e.g. 1.2.3)
#   dev  -> peltymail-dev  version <Cargo version>~dev+<UTC timestamp>.<short sha>
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

ARCHIVES="${1:?usage: build-packages.sh <archives-dir>}"
CHANNEL="${PACKAGE_CHANNEL:-prod}"
OUT="${OUT_DIR:-dist/packages}"
FORMATS="${FORMATS:-deb rpm}"
ARCHIVE_VERSION="${ARCHIVE_VERSION:-}" # version in the archive names (e.g. "nightly")

# rust target -> nfpm arch (nfpm maps these to amd64/arm64/armhf/i386 for deb
# and x86_64/aarch64/armv7hl/i386 for rpm)
declare -A ARCH=(
  [x86_64-unknown-linux-gnu]=amd64
  [aarch64-unknown-linux-gnu]=arm64
  [armv7-unknown-linux-gnueabihf]=arm7
  [i686-unknown-linux-gnu]=386
)

cargo_version="$(grep -m1 '^version' server/Cargo.toml | cut -d'"' -f2)"
case "$CHANNEL" in
  dev)
    name=peltymail-dev
    conflict=peltymail
    sha="$(git rev-parse --short=7 HEAD 2>/dev/null || echo local)"
    version="${PKG_VERSION:-${cargo_version}~dev+$(date -u +%Y%m%d%H%M%S).${sha}}"
    ;;
  prod)
    name=peltymail
    conflict=peltymail-dev
    version="${PKG_VERSION:-${RELEASE_VERSION:-$cargo_version}}"
    version="${version#v}"
    ;;
  *) echo "PACKAGE_CHANNEL must be prod or dev" >&2; exit 1 ;;
esac
# Debian/RPM versions cannot contain '-' (it separates the package release).
version="${version//-/\~}"

if ! command -v nfpm >/dev/null 2>&1; then
  echo "nfpm not found; installing from the GoReleaser apt repo..."
  echo 'deb [trusted=yes] https://repo.goreleaser.com/apt/ /' | sudo tee /etc/apt/sources.list.d/goreleaser.list >/dev/null
  sudo apt-get update -qq
  sudo apt-get install -y -qq nfpm
fi

mkdir -p "$OUT"
: > "$OUT/.manifest"
echo "Building $name $version ($FORMATS)"

for target in "${!ARCH[@]}"; do
  archive=$(ls "$ARCHIVES"/peltymail-"${ARCHIVE_VERSION:-*}"-"$target".tar.gz 2>/dev/null | head -n1 || true)
  if [[ -z "$archive" ]]; then
    echo "  skip $target (no archive)"
    continue
  fi
  arch=${ARCH[$target]}
  echo "==> $target ($arch)"

  rm -rf build/pkg build/extract
  mkdir -p build/pkg build/extract
  tar xzf "$archive" -C build/extract
  src=$(dirname "$(find build/extract -name peltymail -type f -perm -u+x | head -n1)")
  cp "$src/peltymail" build/pkg/peltymail
  cp -R "$src/web" build/pkg/web

  # Packaged config: system paths + the documented options from .env.example.
  {
    echo "# PeltyMail configuration. After editing: sudo systemctl restart peltymail"
    echo "# All options: /usr/share/doc/peltymail and https://github.com/mythicalltd/peltymail"
    echo
    echo "PELTYMAIL_DATA_DIR=/var/lib/peltymail"
    echo "PELTYMAIL_WEB_DIR=/usr/share/peltymail/web"
    echo "PELTYMAIL_BIND=0.0.0.0:8080"
    echo "RUST_LOG=peltymail=info"
    echo
    sed -e 's|^PELTYMAIL_PUBLIC_URL=.*|PELTYMAIL_PUBLIC_URL=http://localhost:8080|' \
        -e '/^# PELTYMAIL_BIND=/d' -e '/^# RUST_LOG=/d' \
        -e '/^# PELTYMAIL_UPDATE/d' -e '/^# PELTYMAIL_AUTO_UPDATE/d' -e '/^# PELTYMAIL_SELF_UPDATE/d' \
        "$src/.env.example"
  } > build/pkg/peltymail.env

  for fmt in $FORMATS; do
    NFPM_NAME="$name" NFPM_CONFLICT="$conflict" NFPM_ARCH="$arch" NFPM_VERSION="$version" \
      nfpm pkg --packager "$fmt" --config packaging/nfpm.yaml --target "$OUT/" | tail -n1
  done
done

rm -rf build/pkg build/extract
find "$OUT" -maxdepth 1 \( -name '*.deb' -o -name '*.rpm' \) | sort > "$OUT/.manifest"
echo "$version" > "$OUT/.version"
echo "$name" > "$OUT/.package"
echo
echo "Built $(wc -l < "$OUT/.manifest") package(s):"
ls -lh "$OUT"/*.deb "$OUT"/*.rpm 2>/dev/null || true
