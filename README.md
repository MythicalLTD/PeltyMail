# PeltyMail

Self-hosted, open-source email client built for everyone. That works on any device!!

## Install

Prebuilt builds for every platform are published on [Releases](https://github.com/mythicalltd/peltymail/releases): a stable release for every `v*` tag, plus a rolling **nightly** built from `main`.

| OS | 64-bit | 32-bit | ARM |
|---|---|---|---|
| Linux (glibc 2.28+) | x86_64 | i686 | aarch64, armv7 (Raspberry Pi) |
| macOS | Intel | – | Apple Silicon |
| Windows | x64 | x86 | ARM64 |

**Debian / Ubuntu / Raspberry Pi OS (apt)** — `peltymail` (stable) or `peltymail-dev` (nightly)

```sh
sudo install -d -m 0755 /etc/apt/keyrings
curl -fsSL https://apt.mythicalsystems.org/repository/keys/public.gpg | sudo gpg --dearmor -o /etc/apt/keyrings/mythicalsystems.gpg
echo "deb [arch=$(dpkg --print-architecture) signed-by=/etc/apt/keyrings/mythicalsystems.gpg] https://apt.mythicalsystems.org/repository/MythicalSystems/ stable main" \
  | sudo tee /etc/apt/sources.list.d/mythicalsystems.list
sudo apt update && sudo apt install peltymail        # or peltymail-dev
```

**Fedora / RHEL / Rocky / Alma / openSUSE** — `.rpm` from the release page, or:

```sh
curl -fsSL https://raw.githubusercontent.com/mythicalltd/peltymail/main/scripts/install.sh | sudo sh -s -- --package
```

Packages run PeltyMail as a hardened systemd service (`peltymail`), with config in `/etc/peltymail/peltymail.env` and data in `/var/lib/peltymail`. They are upgraded by apt/dnf, not the built-in updater.

**Linux / macOS (portable archive)**

```sh
curl -fsSL https://raw.githubusercontent.com/mythicalltd/peltymail/main/scripts/install.sh | sh
# nightly + systemd service (as root):
curl -fsSL https://raw.githubusercontent.com/mythicalltd/peltymail/main/scripts/install.sh | sudo sh -s -- --nightly --service
```

**Windows (PowerShell)**

```powershell
irm https://raw.githubusercontent.com/mythicalltd/peltymail/main/scripts/install.ps1 | iex
```

**Docker** (linux/amd64, arm64, arm/v7, 386)

```sh
docker run -d -p 8080:8080 -v ./data:/data --env-file .env ghcr.io/mythicalltd/peltymail:latest   # or :nightly
```

## Updates

Release installs update themselves: **Admin → Server** shows the running version, lets you pick the **stable** or **nightly** channel, check now, install & restart, roll back to the previous version, and turn on automatic installs (with a check interval and an optional install hour).

From the command line:

```sh
peltymail --version
peltymail update --check                 # is there something newer?
peltymail update --channel nightly       # download, verify (SHA-256) and install
peltymail update --rollback              # back to the version before the last update
```

Updates download the archive for your platform, verify it against `SHA256SUMS.txt`, test-run the new binary, swap the binary and `web/` folder (the old ones are kept as `*.bak`) and restart in place. Docker containers don't self-update: `docker compose pull && docker compose up -d`. Options are listed in `.env.example`.

## Branding

Admins can white-label the instance under **Admin → Branding**: app name, short name, SEO description, accent color, light/dark logos, favicon, and app icon. Assets are stored under the server data directory (`media/brand/`). `PELTYMAIL_APP_NAME` remains the env fallback when no admin override is set.

## API & MCP

PeltyMail exposes a personal REST API and an MCP server for agents (Cursor, Claude, scripts).

1. Open **Settings → API keys** and create a key with the scopes you need (`read`, `send`, `write`).
2. Call REST under `/api/v1/…` with `Authorization: Bearer pm_…`.
3. Or point an MCP client at **`POST /api/v1/mcp`** (Streamable HTTP).

### Cursor example

```json
{
  "mcpServers": {
    "peltymail": {
      "url": "https://your-peltymail.example/api/v1/mcp",
      "headers": {
        "Authorization": "Bearer pm_YOUR_KEY"
      }
    }
  }
}
```

MCP tools: `list_accounts`, `list_folders`, `list_messages`, `search_mail`, `get_message`, `list_contacts`, `send_mail`, `mail_action`. Each tool checks the key’s scopes.
