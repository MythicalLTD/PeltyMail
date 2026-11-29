# PeltyMail system packages

| Package | Channel |
|---|---|
| `peltymail` | stable releases (GitHub `v*` tags) |
| `peltymail-dev` | nightly builds from `main` |

The two conflict with each other; installing one replaces the other and keeps
your configuration and data.

## Files

| Path | What |
|---|---|
| `/usr/bin/peltymail` | server binary (`peltymail --version`) |
| `/usr/share/peltymail/web` | web UI |
| `/etc/peltymail/peltymail.env` | configuration (kept on upgrade) |
| `/var/lib/peltymail` | data: SQLite database, `secret.key`, media |
| `peltymail.service` | systemd unit, runs as user `peltymail` |

After changing the configuration: `sudo systemctl restart peltymail`.
Back up `/var/lib/peltymail/secret.key` — without it encrypted data cannot be read.

## Upgrades

The built-in self-updater is disabled for package installs; use your package manager:

    sudo apt update && sudo apt install --only-upgrade peltymail     # Debian / Ubuntu
    sudo dnf upgrade peltymail                                        # Fedora / RHEL

Switch to nightly with `sudo apt install peltymail-dev` (or back with `peltymail`).
