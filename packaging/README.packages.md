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
Back up `/var/lib/peltymail` (especially `secret.key`) — without the key, sealed mailbox credentials cannot be read. Use the repo scripts:

```sh
PELTYMAIL_DATA_DIR=/var/lib/peltymail sudo -E ./scripts/backup.sh /var/backups/peltymail-$(date +%F).tar.gz
# restore (stop the service first):
sudo systemctl stop peltymail
PELTYMAIL_DATA_DIR=/var/lib/peltymail sudo -E ./scripts/restore.sh /var/backups/peltymail-YYYY-MM-DD.tar.gz
sudo systemctl start peltymail
```

For Postgres, set `PELTYMAIL_DATABASE_URL` so `backup.sh` / `restore.sh` also run `pg_dump` / `psql`. See [docs/enterprise.md](../docs/enterprise.md).

## Upgrades

The built-in self-updater is disabled for package installs; use your package manager:

    sudo apt update && sudo apt install --only-upgrade peltymail     # Debian / Ubuntu
    sudo dnf upgrade peltymail                                        # Fedora / RHEL

Switch to nightly with `sudo apt install peltymail-dev` (or back with `peltymail`).
