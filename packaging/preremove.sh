#!/bin/sh
# deb: prerm remove|upgrade|deconfigure   rpm: %preun 0 = erase, 1 = upgrade
set -e

case "${1:-}" in
  remove|deconfigure|0) ;;
  *) exit 0 ;;
esac

# rpm runs the new package's %post before the old package's %preun when switching
# between peltymail and peltymail-dev: don't stop the service the new one just started.
if command -v rpm >/dev/null 2>&1 && [ "${1:-}" = 0 ]; then
  installed=$(rpm -q peltymail peltymail-dev 2>/dev/null | grep -vc 'not installed' || true)
  [ "${installed:-0}" -ge 2 ] && exit 0
fi

if [ -d /run/systemd/system ]; then
  systemctl disable --now peltymail.service >/dev/null 2>&1 || true
fi
exit 0
