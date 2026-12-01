#!/bin/sh
# deb: postrm remove|purge|upgrade|...   rpm: %postun 0 = erase, 1 = upgrade
set -e

if [ -d /run/systemd/system ]; then
  systemctl daemon-reload >/dev/null 2>&1 || true
fi

case "${1:-}" in
  remove|0)
    if [ -d /var/lib/peltymail ] && ! command -v peltymail >/dev/null 2>&1; then
      echo "PeltyMail removed. Your data is kept in /var/lib/peltymail and /etc/peltymail."
    fi
    ;;
  purge)
    # Debian purge: remove config; data stays unless you delete it yourself.
    rm -rf /etc/peltymail
    echo "PeltyMail purged. Data in /var/lib/peltymail was kept; delete it manually if you no longer need it."
    ;;
esac
exit 0
