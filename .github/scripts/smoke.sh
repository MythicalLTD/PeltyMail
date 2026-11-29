#!/usr/bin/env bash
# Smoke test for a packaged release folder: the binary starts, answers /api/health
# and serves the bundled web UI.
#   smoke.sh <extracted-release-dir> [command prefix, e.g. "arch -x86_64"]
set -euo pipefail

dir=$1
prefix=${2:-}
cd "$dir"
exe=./peltymail
[[ -f peltymail.exe ]] && exe=./peltymail.exe

$prefix $exe --version

port=18080
mkdir -p smoke-data
PELTYMAIL_DATA_DIR=./smoke-data PELTYMAIL_BIND=127.0.0.1:$port PELTYMAIL_UPDATES=false \
  $prefix $exe > smoke.log 2>&1 &
pid=$!

stop() {
  kill "$pid" 2>/dev/null || true
  command -v taskkill >/dev/null && taskkill //F //IM peltymail.exe >/dev/null 2>&1 || true
}
trap stop EXIT

get() {
  if command -v curl >/dev/null; then
    curl -fsS "http://127.0.0.1:$port$1"
  else
    exec 3<>"/dev/tcp/127.0.0.1/$port"
    printf 'GET %s HTTP/1.0\r\nHost: localhost\r\n\r\n' "$1" >&3
    cat <&3
    exec 3<&-
  fi
}

ok=
for _ in $(seq 1 120); do
  if get /api/health 2>/dev/null | grep -q '"ok"'; then ok=1; break; fi
  if ! kill -0 "$pid" 2>/dev/null; then break; fi
  sleep 1
done
if [[ -z $ok ]]; then
  echo "::error::server did not become healthy"
  cat smoke.log
  exit 1
fi
if ! get / | grep -qi '<html'; then
  echo "::error::web UI is not served"
  cat smoke.log
  exit 1
fi
echo "smoke test passed"
