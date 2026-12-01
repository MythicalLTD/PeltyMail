#!/bin/sh
# deb: postinst configure [old-version]   rpm: %post 1 = install, 2 = upgrade
set -e

action=install
case "${1:-}" in
  configure) [ -n "${2:-}" ] && action=upgrade ;;
  1) action=install ;;
  2) action=upgrade ;;
  abort-*|triggered) exit 0 ;;
esac

if ! getent group peltymail >/dev/null 2>&1; then
  groupadd --system peltymail
fi
if ! getent passwd peltymail >/dev/null 2>&1; then
  nologin=/usr/sbin/nologin
  [ -x "$nologin" ] || nologin=/sbin/nologin
  useradd --system --gid peltymail --home-dir /var/lib/peltymail --no-create-home \
    --shell "$nologin" --comment "PeltyMail" peltymail
fi

install -d -m 0750 -o peltymail -g peltymail /var/lib/peltymail
chown -R peltymail:peltymail /var/lib/peltymail
# The env file holds secrets (OAuth client secrets, master key): root + service only.
chown root:peltymail /etc/peltymail/peltymail.env
chmod 0640 /etc/peltymail/peltymail.env

if [ -d /run/systemd/system ]; then
  systemctl daemon-reload >/dev/null 2>&1 || true
  if [ "$action" = upgrade ]; then
    systemctl try-restart peltymail.service >/dev/null 2>&1 || true
  else
    systemctl enable peltymail.service >/dev/null 2>&1 || true
    systemctl restart peltymail.service >/dev/null 2>&1 || true
  fi
fi

if [ "$action" = install ]; then
  cat <<'EOF'

  PeltyMail is installed and running on http://localhost:8080

  1. Set your public URL (HTTPS is needed for passkeys and push):
       sudo nano /etc/peltymail/peltymail.env      # PELTYMAIL_PUBLIC_URL=...
       sudo systemctl restart peltymail
  2. Open it in a browser and create the admin account.

  Logs:     journalctl -u peltymail -f
  Data:     /var/lib/peltymail  (back up secret.key!)
  Upgrade:  sudo apt install --only-upgrade peltymail   |   sudo dnf upgrade peltymail

EOF
fi
exit 0
