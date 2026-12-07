#!/usr/bin/env bash
# Backup PeltyMail data (SQLite DB, secret.key, media).
#
# Usage:
#   ./scripts/backup.sh [output.tar.gz]
#
# Env:
#   PELTYMAIL_DATA_DIR   data directory (default: ./data)
#   PELTYMAIL_DATABASE_URL
#     If set to postgres://…, also writes a .sql dump next to the archive
#     (requires pg_dump on PATH). The archive still contains the data dir
#     (media, secret.key, settings files).
#
# Always stop or quiesce writes before a cold backup when possible.
# Without secret.key, sealed mailbox credentials cannot be decrypted.
set -euo pipefail

DATA_DIR=${PELTYMAIL_DATA_DIR:-./data}
STAMP=$(date +%Y%m%d-%H%M%S)
OUT=${1:-"./peltymail-backup-${STAMP}.tar.gz"}
OUT=$(cd "$(dirname "$OUT")" && pwd)/$(basename "$OUT")

if [[ ! -d "$DATA_DIR" ]]; then
  echo "error: data dir not found: $DATA_DIR" >&2
  echo "set PELTYMAIL_DATA_DIR or run from the install root" >&2
  exit 1
fi

if [[ ! -f "$DATA_DIR/secret.key" ]]; then
  echo "warning: $DATA_DIR/secret.key missing — restore will not decrypt sealed secrets" >&2
fi

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

# Copy data tree (exclude lock files / ephemeral)
mkdir -p "$TMP/data"
# Prefer a consistent SQLite snapshot when using the default DB path.
if [[ -f "$DATA_DIR/peltymail.db" ]] && command -v sqlite3 >/dev/null 2>&1; then
  sqlite3 "$DATA_DIR/peltymail.db" ".backup '$TMP/data/peltymail.db'"
  # copy everything else except the live db (already snapshotted)
  tar -C "$DATA_DIR" --exclude='peltymail.db' --exclude='peltymail.db-wal' --exclude='peltymail.db-shm' \
    -cf - . | tar -C "$TMP/data" -xf -
elif [[ -f "$DATA_DIR/peltymail.db" ]]; then
  echo "warning: sqlite3 not found; copying live DB file (stop the service for a cold copy)" >&2
  tar -C "$DATA_DIR" --exclude='peltymail.db-wal' --exclude='peltymail.db-shm' -cf - . | tar -C "$TMP/data" -xf -
else
  tar -C "$DATA_DIR" -cf - . | tar -C "$TMP/data" -xf -
fi

mkdir -p "$(dirname "$OUT")"
tar -C "$TMP" -czf "$OUT" data
echo "wrote $OUT"

# Optional Postgres dump
URL=${PELTYMAIL_DATABASE_URL:-}
if [[ "$URL" == postgres://* || "$URL" == postgresql://* ]]; then
  if ! command -v pg_dump >/dev/null 2>&1; then
    echo "warning: PELTYMAIL_DATABASE_URL is Postgres but pg_dump is not on PATH" >&2
    exit 0
  fi
  SQL="${OUT%.tar.gz}.sql"
  pg_dump --no-owner --format=plain --file="$SQL" "$URL"
  echo "wrote $SQL"
fi
