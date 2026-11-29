#!/usr/bin/env bash
# Install a .deb/.rpm inside a clean distro container and check the server starts.
#   package-test.sh <package-file>
set -euo pipefail
pkg=$1

if [[ "$pkg" == *.deb ]]; then
  export DEBIAN_FRONTEND=noninteractive
  apt-get update -qq
  apt-get install -y -qq "./$pkg"
  dpkg -s "$(dpkg-deb -f "$pkg" Package)" | grep -E '^(Package|Version|Architecture):'
else
  if command -v dnf >/dev/null; then dnf install -y -q "./$pkg"; else zypper --non-interactive --no-gpg-checks install --allow-unsigned-rpm "./$pkg"; fi
  rpm -qi "$(rpm -qp --qf '%{NAME}' "$pkg")" | grep -E '^(Name|Version|Architecture)'
fi

peltymail --version
getent passwd peltymail
test -f /usr/share/peltymail/web/index.html
test "$(stat -c %a /etc/peltymail/peltymail.env)" = 640
test -f /usr/lib/systemd/system/peltymail.service

# No systemd in the container: start it the way the unit would.
set -a
# shellcheck disable=SC1091
. /etc/peltymail/peltymail.env
set +a
export PELTYMAIL_BIND=127.0.0.1:18080
cd /var/lib/peltymail
if command -v runuser >/dev/null; then
  runuser -u peltymail -- /usr/bin/peltymail > /tmp/peltymail.log 2>&1 &
else
  /usr/bin/peltymail > /tmp/peltymail.log 2>&1 &
fi

get() {
  if command -v curl >/dev/null; then
    curl -fsS "http://127.0.0.1:18080$1"
  else
    exec 3<>/dev/tcp/127.0.0.1/18080
    printf 'GET %s HTTP/1.0\r\nHost: localhost\r\n\r\n' "$1" >&3
    cat <&3
    exec 3<&-
  fi
}
for _ in $(seq 1 120); do
  if get /api/health 2>/dev/null | grep -q '"ok"'; then
    get / | grep -qi '<html' || { echo "web UI not served"; cat /tmp/peltymail.log; exit 1; }
    echo "package test passed: $pkg"
    exit 0
  fi
  sleep 1
done
echo "::error::server did not start from the package"
cat /tmp/peltymail.log
exit 1
