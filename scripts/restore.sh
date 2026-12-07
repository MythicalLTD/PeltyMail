#!/usr/bin/env bash
# Restore PeltyMail data from a backup archive produced by backup.sh.
#
# Usage:
#   ./scripts/restore.sh <backup.tar.gz> [target-data-dir]
#
# Env:
#   PELTYMAIL_DATA_DIR   default target when second arg omitted (./data)
#   PELTYMAIL_DATABASE_URL
#     If postgres://… and a sibling .sql dump exists (<backup>.sql),
#     restore it with psql after extracting the archive (requires psql).
#
# Stop PeltyMail before restoring. After restore, start the service and
# hit /api/ready. Keep a copy of the archive until you confirm login works.
set -euo pipefail

ARCHIVE=${1:-}
TARGET=${2:-${PELTYMAIL_DATA_DIR:-./data}}

if [[ -z "$ARCHIVE" || ! -f "$ARCHIVE" ]]; then
  echo "usage: $0 <backup.tar.gz> [target-data-dir]" >&2
  exit 1
fi

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

tar -C "$TMP" -xzf "$ARCHIVE"
if [[ ! -d "$TMP/data" ]]; then
  echo "error: archive does not contain a data/ directory" >&2
  exit 1
fi
if [[ ! -f "$TMP/data/secret.key" ]]; then
  echo "warning: restored tree has no secret.key — sealed secrets will not decrypt" >&2
fi

mkdir -p "$(dirname "$TARGET")"
if [[ -e "$TARGET" ]]; then
  BAK="${TARGET}.pre-restore.$(date +%Y%m%d-%H%M%S)"
  echo "moving existing $TARGET -> $BAK"
  mv "$TARGET" "$BAK"
fi
mv "$TMP/data" "$TARGET"
echo "restored data to $TARGET"

URL=${PELTYMAIL_DATABASE_URL:-}
SQL="${ARCHIVE%.tar.gz}.sql"
if [[ "$URL" == postgres://* || "$URL" == postgresql://* ]]; then
  if [[ -f "$SQL" ]]; then
    if ! command -v psql >/dev/null 2>&1; then
      echo "warning: found $SQL but psql is not on PATH" >&2
    else
      echo "restoring Postgres dump $SQL"
      psql "$URL" -v ON_ERROR_STOP=1 -f "$SQL"
    fi
  else
    echo "note: no sibling $SQL — only filesystem data was restored" >&2
  fi
fi

echo "done. start PeltyMail and check GET /api/ready"
