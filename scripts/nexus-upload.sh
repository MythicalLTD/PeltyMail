#!/usr/bin/env bash
# Upload .deb (apt hosted repo) and .rpm (yum hosted repo, optional) packages to Nexus.
# Same conventions as FeatherWings / FeatherQuilld.
#
#   NEXUS_USERNAME=… NEXUS_PASSWORD=… ./scripts/nexus-upload.sh dist/packages/*.deb dist/packages/*.rpm
#
#   NEXUS_HOST             default https://apt.mythicalsystems.org
#   NEXUS_REPOSITORY       apt repo, default MythicalSystems
#   NEXUS_YUM_REPOSITORY   yum repo; .rpm files are skipped when unset
#
# Exit codes per file: 0 uploaded, 2 already present (skipped), 1 error (aborts).
set -euo pipefail

[[ $# -gt 0 ]] || { echo "usage: $0 <package>..." >&2; exit 1; }
if [[ -z "${NEXUS_USERNAME:-}" || -z "${NEXUS_PASSWORD:-}" ]]; then
  echo "NEXUS_USERNAME and NEXUS_PASSWORD must be set." >&2
  exit 1
fi

NEXUS_HOST="${NEXUS_HOST:-https://apt.mythicalsystems.org}"
NEXUS_REPOSITORY="${NEXUS_REPOSITORY:-MythicalSystems}"
NEXUS_YUM_REPOSITORY="${NEXUS_YUM_REPOSITORY:-}"
MAX_RETRIES="${NEXUS_MAX_RETRIES:-5}"
auth=(-u "${NEXUS_USERNAME}:${NEXUS_PASSWORD}")
resp="$(mktemp)"
trap 'rm -f "$resp"' EXIT

upload() {
  local file=$1 name http_code attempt=1 delay=15
  name="$(basename "$file")"

  # Stable package must never carry a dev/nightly version.
  if [[ "$name" == peltymail_* || "$name" == peltymail-[0-9]* || "$name" == peltymail-desktop_* ]] && [[ "$name" == *"~dev"* ]]; then
    echo "Refusing to upload a dev version as the stable package: $name" >&2
    return 1
  fi

  while :; do
    case "$name" in
      *.deb)
        http_code="$(curl -sS -o "$resp" -w '%{http_code}' "${auth[@]}" \
          -X POST "${NEXUS_HOST}/service/rest/v1/components?repository=${NEXUS_REPOSITORY}" \
          -H 'accept: application/json' -F "apt.asset=@${file}")"
        ;;
      *.rpm)
        if [[ -z "$NEXUS_YUM_REPOSITORY" ]]; then
          echo "Skipping $name (NEXUS_YUM_REPOSITORY not set)"
          return 2
        fi
        http_code="$(curl -sS -o "$resp" -w '%{http_code}' "${auth[@]}" \
          --upload-file "$file" "${NEXUS_HOST}/repository/${NEXUS_YUM_REPOSITORY}/${name}")"
        ;;
      *) echo "Unknown package type: $name" >&2; return 1 ;;
    esac

    if [[ "$http_code" -ge 200 && "$http_code" -lt 300 ]]; then
      echo "Uploaded $name (HTTP $http_code)"
      return 0
    fi
    if [[ "$http_code" == 400 || "$http_code" == 409 ]] && grep -qiE "already exists|redeploy" "$resp"; then
      echo "Skipping $name (already in Nexus)"
      return 2
    fi
    if [[ "$http_code" =~ ^(429|502|503|504)$ && "$attempt" -lt "$MAX_RETRIES" ]]; then
      echo "HTTP $http_code, retrying $name in ${delay}s ($attempt/$MAX_RETRIES)..." >&2
      sleep "$delay"
      delay=$((delay * 2))
      attempt=$((attempt + 1))
      continue
    fi
    echo "Failed to upload $name (HTTP $http_code)" >&2
    cat "$resp" >&2
    return 1
  done
}

for f in "$@"; do
  [[ -f "$f" ]] || { echo "File not found: $f" >&2; exit 1; }
  set +e
  upload "$f"
  status=$?
  set -e
  [[ "$status" -eq 1 ]] && exit 1
  sleep 2
done
echo "Upload complete."
