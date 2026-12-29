#!/usr/bin/env bash
# Install the desktop .deb inside a clean distro container and check the app can be loaded.
#   desktop-package-test.sh <package-file>
set -euo pipefail
pkg=$1
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq --no-install-recommends "./$pkg" > /dev/null
dpkg -s "$(dpkg-deb -f "$pkg" Package)" | grep -E '^(Package|Version|Architecture|Status):'
test -f /usr/lib/PeltyMail/web/index.html
test -f /usr/share/applications/PeltyMail.desktop
libs=$(ldd /usr/bin/peltymail-desktop)
if grep 'not found' <<< "$libs"; then
  echo "::error::a library of the desktop app is missing"
  exit 1
fi
echo "desktop package test passed: $pkg"
