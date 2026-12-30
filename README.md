# PeltyMail

Self-hosted, open-source email client built for everyone. That works on any device!!

## Install

Prebuilt builds for every platform are published on [Releases](https://github.com/mythicalltd/peltymail/releases): a stable release for every `v*` tag, plus a rolling **nightly** built from `main`.

| OS | 64-bit | 32-bit | ARM |
|---|---|---|---|
| Linux (glibc 2.28+) | x86_64 | i686 | aarch64, armv7 (Raspberry Pi) |
| macOS | Intel | – | Apple Silicon |
| Windows | x64 | x86 | ARM64 |

**Debian / Ubuntu / Raspberry Pi OS (apt)**: `peltymail` (stable) or `peltymail-dev` (nightly)

```sh
sudo install -d -m 0755 /etc/apt/keyrings
curl -fsSL https://apt.mythicalsystems.org/repository/keys/public.gpg | sudo gpg --dearmor -o /etc/apt/keyrings/mythicalsystems.gpg
echo "deb [arch=$(dpkg --print-architecture) signed-by=/etc/apt/keyrings/mythicalsystems.gpg] https://apt.mythicalsystems.org/repository/MythicalSystems/ stable main" \
  | sudo tee /etc/apt/sources.list.d/mythicalsystems.list
sudo apt update && sudo apt install peltymail        # or peltymail-dev
```

**Fedora / RHEL / Rocky / Alma / openSUSE**: `.rpm` from the release page, or:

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

For production / enterprise-style deploys (HTTPS, Postgres, backup, SSO, readiness), see **[docs/enterprise.md](docs/enterprise.md)**.

## Desktop app (no server)

PeltyMail also comes as an app for macOS, Windows and Linux. It talks to your mail providers directly: no server, no PeltyMail account, everything stays on that computer. New mail shows up as a normal system notification, also while the window is closed.

| OS | Files on [Releases](https://github.com/mythicalltd/peltymail/releases) |
|---|---|
| Debian 12+, Ubuntu 22.04+ (x86_64, ARM64) | `sudo apt install peltymail-desktop` (nightly: `peltymail-desktop-dev`) from the [apt repository](#install), or the `.deb` (`sudo apt install ./PeltyMail_*.deb`) |
| Fedora, openSUSE | `.rpm` |
| Any other Linux | `.AppImage` (`chmod +x` and open it) |
| macOS 11+ | `.dmg` |
| Windows 10/11 | `-setup.exe` or `.msi` |

- **Gmail and Outlook buttons** need app ids. Create a *Desktop app* client at Google and a *Mobile and desktop* client at Microsoft (redirect URI `http://localhost/api/oauth/microsoft/callback`), then set the secrets `DESKTOP_GOOGLE_CLIENT_ID`, `DESKTOP_GOOGLE_CLIENT_SECRET` and `DESKTOP_MICROSOFT_CLIENT_ID` for the build. To try it locally, start the app with `PELTYMAIL_GOOGLE_CLIENT_ID` etc. set. Without them you can still use Gmail with an app password.
- **Build it yourself:** `cd web && pnpm install && pnpm build`, then `cd ../desktop && npx @tauri-apps/cli@2 build`. For the Linux packages from any computer: `./scripts/build-desktop-linux.sh` (needs Docker).
- **Work on it:** `make dev-app` runs the app with live reload. It keeps its own data, apart from an installed PeltyMail. `make dev-app COPY=1` replaces that with a copy of the installed app's mailboxes and PIN (quit that app first); mails waiting to be sent are left out.
- **Updates:** the app downloads new versions in the background and asks before it restarts (**Settings → This computer → Updates**). `.deb` and `.rpm` packages are updated by your system instead. Nightly builds follow nightlies, stable builds follow stable releases, and a copy you built yourself does not update. Every update is signed: the public key is `desktop/updater.pub`, the private one the secret `DESKTOP_UPDATE_KEY`.
- **Notifications** have Reply, Archive and Mark as read buttons. Many new mails at once become one summary. **Settings → This computer** has quiet hours and important people, who always get through.
- **Email links and a shortcut:** the same page makes PeltyMail your default mail app and sets keys that open a new message from any program (on Linux only in an X11 session).
- **Encryption:** the local database is encrypted. Without a PIN its key lies next to it (in the system's password store on Windows and Linux). Set a PIN in **Settings → This computer** and the key only comes out with it. A forgotten PIN cannot be recovered.
- **Data** is in `~/Library/Application Support/org.mythicalsystems.peltymail` (macOS), `%APPDATA%\org.mythicalsystems.peltymail` (Windows) or `~/.local/share/org.mythicalsystems.peltymail` (Linux).

### Use it with your PeltyMail server

Choose **I use a PeltyMail server** on the welcome screen, or **Settings → This computer → Connect to a server**, and enter the address. You sign in through your normal browser, so passkeys, SSO and two-factor codes work. Notifications, PIN, tray and printing stay native. Mailboxes you added on the computer keep working next to it: the sidebar switches between the two, and notifications come from both. The server must be at least as new as this feature, and needs `https://` unless it is on your local network. To sign a lost computer out, remove it in **Settings → Security** in the browser.

## Signed and encrypted mail (S/MIME)

Import your `.p12` or `.pfx` certificate under **Settings → Encryption**, then use the pen and lock buttons when you write. Whole messages are protected, attachments included. PeltyMail keeps the certificate of everyone whose trusted signature you open, and can then encrypt mail to them; you can also import a `.cer` or `.pem` file.

- Signing and decrypting happen on the server (in the desktop app: on your computer). The private key is stored encrypted there, like your mail passwords. PGP keys stay in the browser instead.
- The subject and the recipients are not encrypted. Drafts of encrypted messages are encrypted for you alone.
- Encryption needs RSA certificates; P-256 and P-384 certificates can only sign. Whether a certificate was revoked is not checked.

## Smart inbox

The inbox has a tab for mail from **people**, and one each for **newsletters**, **receipts** and **notifications**. **All mail** shows everything together. PeltyMail sorts by the sender, the subject and the mail's headers, without AI and without asking another service. When it is not sure, the mail goes to **People**.

- **Move sender…** in a mail's menu puts a sender in another tab, for the mail you have and for new mail. **Settings → Preferences** lists these choices and can switch the tabs off.
- **Newsletters** in the sidebar shows who writes to you, how often, and how much of it you read. You can leave several at once. Depending on the sender, PeltyMail sends one request from the server, sends a mail from your address, or gives you the page to finish on.
- **Clean up** archives a sender's old mail or moves it to Trash. It only touches the inbox and leaves starred mail alone.

Exchange and JMAP mailboxes are sorted while you look at them: the newsletter list covers the newest 1000 mails in the inbox, and the numbers on the tabs count the newest 100 unread ones.

## Tracking protection

Remote images stay blocked until you press **Show images**. Hidden images that only report that a mail was opened stay blocked even then, and **See who** names who sent them. Links lose labels such as `utm_source` and `fbclid`, and links through Google, Facebook, LinkedIn, Amazon SES and a few others lead straight to the page. This also goes for replies, forwards and printed mail.

Some newsletters use links that only their own counter can resolve. Those still work, and **See who** says how many there are. Everything happens on your device. Both parts can be switched off in **Settings → Tracking**.

## Sender checks

Every received mail shows whether **DKIM**, **SPF** and **DMARC** passed, failed or are missing, and whether it was encrypted on its way (**TLS**). Click the badges for an explanation. A warning appears when the check failed, or when the sender's name shows a different address.

The checks are done by the server that receives your mail, and PeltyMail reads what it wrote into the `Authentication-Results` header. Results that name another server are ignored. Badges are green only for large providers that are known to remove forged results. If you run your own mail server, let it add this header (for example with OpenDMARC or Rspamd) and remove those that come from outside.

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

## Connecting email providers

The mailbox picker includes Gmail, Outlook, Exchange, iCloud, Yahoo, Proton Mail via Bridge, Fastmail, AOL, GMX international and GMX Germany. Other providers can use automatic discovery or manual IMAP/SMTP settings. Known public domains are detected without network probes; custom domains still use autoconfig, ISPDB, DNS and MX discovery. Fastmail also offers the existing JMAP connection flow.

Yahoo and AOL require app passwords for this password-based connection. Fastmail requires an app password and a plan that includes IMAP/SMTP. Enable IMAP access in GMX settings and use an application-specific password when required. Provider setup links are shown in the connection form.

Proton requires an eligible paid plan and a running [Proton Mail Bridge](https://proton.me/support/imap-smtp-and-pop3-setup). Run Bridge in the same host/network namespace as the PeltyMail backend; localhost in the form refers to the backend, not the browser. A normal Docker container cannot reach a host's loopback Bridge at `127.0.0.1`. Copy the credentials and connection settings generated by Bridge; the defaults are IMAP 1143 and SMTP 1025 with STARTTLS. Bridge's self-signed certificate can require explicitly enabling the form's certificate exception for this trusted local connection. Ordinary Proton account passwords do not work as Bridge credentials.

### Microsoft Exchange

Pick **Exchange** in the mailbox picker to connect mail directly over EWS, without IMAP or SMTP. Enter what you sign in to webmail with, either your email address or `DOMAIN\user`, plus your password and the webmail address you use in a browser (e.g. `webmail.example.org`; optional for email logins). For a `DOMAIN\user` login, PeltyMail finds EWS on the webmail host, then asks Exchange for your address (ResolveNames) and accepts it only if the answer is unambiguous. PeltyMail finds the EWS and OAB URLs with Outlook Autodiscover, trying the webmail host first, then `/EWS/Exchange.asmx` on that host and on common names for your domain. If that fails, open **Advanced** to enter your mailbox address, the EWS URL (Evolution's **Host URL**) and OAB URL yourself. The optional **Webmail URL** is only a shortcut for opening the browser sign-in page; PeltyMail never sends credentials to it. The optional HTTPS **OAB URL** (same host as EWS, e.g. `https://mail.example.com/OAB/<guid>/`) enables **Settings → Accounts → Refresh offline address book**, which downloads the organisation's v4 Full address list and stores it encrypted on that device for To/Cc suggestions, also offline. Differential OAB updates are not used; each refresh downloads the full list. Native EWS mail supports folders, reading, attachments, sending and basic message actions; filtered search, conversation expansion, server drafts and snooze are not yet supported.

Alternatively, select **Use IMAP/SMTP for mail instead** for the existing hybrid setup. This requires IMAP and SMTP to be enabled on Exchange. Calendar, contacts, tasks and notes sync both ways through **Exchange Web Services (EWS)**: events from 30 days back to 180 days ahead (recurring series expanded), with attendees, plus the mailbox's Contacts, Tasks and Notes folders. Events deleted in Outlook are removed on the next sync. Edits made in PeltyMail never send meeting invitations or cancellations from Exchange.

The EWS endpoint is found with Outlook Autodiscover (`<domain>`, `autodiscover.<domain>`, the `_autodiscover._tcp` SRV record and the HTTP redirect), then common `/EWS/Exchange.asmx` locations. If none of them work, enter the URL, e.g. `https://mail.example.com/EWS/Exchange.asmx`. Sign-in uses Basic or NTLMv2, whichever the server offers. Enter the username as `you@example.com` or `DOMAIN\user`. Self-signed certificates are accepted only when the mailbox's "Accept self-signed / invalid certificates" option is on.

Existing mailboxes and logins without a mailbox can be added under **Calendar → Add calendar** and **Contacts → Add sync source** with the source **Exchange Server (EWS)**. Microsoft 365 and Outlook.com mailboxes should use **Outlook** (Microsoft sign-in), because Microsoft has turned off password sign-in for EWS in the cloud.

## Tasks and memos

**Tasks** (to-do lists with due dates, priorities and notes) and **Memos** (free-form notes) are in the sidebar. Each page can hold several lists, and each list lives in one place:

| Source | Tasks | Memos |
| --- | --- | --- |
| On this server | ✓ | ✓ |
| CalDAV (Nextcloud, Fastmail, iCloud, Radicale…) | VTODO | VJOURNAL |
| Google Tasks (via a linked Google mailbox) | ✓ | – |
| Microsoft To Do (via a linked Microsoft mailbox) | ✓ | – |
| Exchange Server (EWS) | Tasks folder | Notes folder |

Changes made in PeltyMail are written to the remote first; **Sync** pulls the remote list and removes items deleted elsewhere. For CalDAV, enter the URL of a calendar collection that supports tasks or journal entries. Google and Microsoft mailboxes linked before this release need **Reconnect** under Settings → Accounts to grant task access. Google Tasks has no priorities, and both providers keep due dates as whole days. Adding an Exchange mailbox with calendar sync on also creates its task and memo lists.

## PeltyNotes

**Notes** is a Markdown notebook inside PeltyMail: folders, `[[links]]` between notes with a list of what links back, `#tags`, search, a graph, tasks, callouts, tables, footnotes, pictures and files, [Mermaid](https://mermaid.js.org) diagrams, `$formulas$` and colored code. It works in the browser, on phones and in the desktop app.

- **Writing.** Type `/` for blocks, `[[` to link a note and `#` for a tag. `Ctrl/Cmd + O` opens or creates a note. Eight themes, three kinds of letters and three widths are in the menu.
- **Daily notes and templates.** Notes in a folder named `Templates` can be inserted into others, with `{{date}}`, `{{time}}` and `{{title}}` filled in. One named `Daily` there is the start of every daily note.
- **Boards, tasks and slides.** A board shows headings as columns and tasks as cards. **Tasks** collects the open tasks of all notes, sorted by dates written as `📅 2027-01-31` or `due:2027-01-31`. **Present** shows a note as slides, divided by `---`.
- **Offline.** Notes are kept encrypted on the device, so reading, searching and writing work without a connection. Changes made in two places are merged; if they touch the same lines, both versions are kept. Adding files needs a connection.
- **Storage.** Titles, folders, texts and files are encrypted in the database with the server's key. Older versions are kept while you write.
- **Obsidian.** Import takes Markdown files, a zip or a whole vault, and export gives a zip that Obsidian opens. Boards of its Kanban plugin work too. Other plugins and canvas files are not supported.
- **Public notes.** A note can get a page that anyone with its secret link can read, with its own theme. Other notes stay private, even when they are linked. Properties and `%% comments %%` are left out. Turning it off ends the link. Administrators can turn public notes off under **Admin → Access**. They need a server: notes that are only on your computer cannot be public.

## Assistant

An optional AI assistant that works with your own key or a model on your own computer. Turn it on under **Settings → Assistant & spelling**.

- **Chat.** Ask about your mail, notes, calendar and contacts. Every search and every mail it reads is shown in the chat. Open it from the sidebar, or from a mail to ask about that mail.
- **Summaries.** A short version above a mail and its conversation, for every mail you open, only for long ones, or on request. Each mail is summarized once and the result is kept; the round arrow makes a new one.
- **Writing.** The sparkle in the editor writes a mail or reply, corrects, shortens, changes the tone or translates. You see the result before it replaces anything.
- **You stay in charge.** It cannot send mail, only write drafts. It asks before it moves or deletes mail or adds an event. You choose what it may use.

It works with OpenAI, Anthropic, OpenRouter, Mistral and every server that speaks the OpenAI API, such as [Ollama](https://ollama.com) (`http://localhost:11434/v1`) and LM Studio (`http://localhost:1234/v1`). The address is used by the PeltyMail server, so `localhost` is the computer the server runs on; from Docker, use `http://host.docker.internal:11434/v1` or the address of the computer. On a server, only administrators can use addresses in its private network unless they allow it for everyone. Ollama gives models a small context by default; set `OLLAMA_CONTEXT_LENGTH=16384` or more so that long mails fit. For models that cannot use tools, PeltyMail searches by itself and adds what it finds.

**Search by meaning** finds "car" when you ask for "vehicle". It needs an embedding model, such as `text-embedding-3-small` or `nomic-embed-text`, and covers the newest 20,000 mails. Mailboxes connected through Exchange Web Services are searched by words only.

**What is sent where.** The mails, notes and events the assistant needs for an answer go to the provider you choose. Search by meaning sends the start of every mail there once. With summaries for every mail, each mail you open is sent as well. Encrypted mail is never sent. Keys, chats and summaries are stored encrypted on your PeltyMail server.

## Spelling

Mistakes are underlined while you write a mail; click a word for suggestions or to add it to your dictionary. This needs no AI: the check runs on your device with [Hunspell](https://hunspell.github.io) dictionaries for 29 languages, among them English, German, French, Spanish, Italian, Polish, Romanian, Russian and Turkish. Choose one, several or all under **Settings → Assistant & spelling**.

## Administrative roles and SSO

**Admin > Roles & permissions** assigns predefined roles. Administrators retain full access; People managers manage ordinary members and invitations; Support can view people and server health and revoke ordinary members' sessions/devices; Auditors can read audit logs; Members have no administrative access. Backend authorization checks permissions on every request. Delegated roles cannot modify privileged accounts or administrator invitations, and administrators cannot change their own role. Existing administrators keep their access after migration.

Roles use the same list/detail panes as People. Administrators can create persistent custom roles with a name, description, and selected permissions; required read permissions are included automatically. Built-in roles are fixed. Role administration is reserved for full administrators and cannot be granted to a custom role. Assign both built-in and custom roles from the People list or a person's detail pane. Uploaded profile photos appear in administrative people lists and details, with the existing avatar/initials fallback when no photo is available.

**Admin > Single sign-on** controls enabled login providers, automatic Member provisioning, and an optional exact email-domain allowlist. Restrictions apply at both the start and callback of sign-in; email-domain restrictions require a verified address and also apply to connecting login identities. Mailbox OAuth connections are independent. Local password and passkey login remain available.

Linking a **Google or Microsoft mailbox** also requests calendar and contacts scopes so Calendar / Contacts sync can pull events and people. Existing OAuth mailboxes need a one-time **Reconnect** in Settings → Accounts after upgrading.

Configure `PELTYMAIL_PUBLIC_URL` with the public instance URL. For Google, Microsoft, GitHub, or OIDC, set `PELTYMAIL_<PROVIDER>_CLIENT_ID` and `PELTYMAIL_<PROVIDER>_CLIENT_SECRET` in the server environment and restart. OIDC additionally needs `PELTYMAIL_OIDC_ISSUER`; optional variables are `PELTYMAIL_OIDC_NAME` and `PELTYMAIL_OIDC_SCOPES`. Microsoft supports `PELTYMAIL_MICROSOFT_TENANT`. Register the exact callback URL shown on the SSO page in the identity provider's application settings. Credentials are never returned by the admin settings API.

The saved SSO provisioning policy overrides the `PELTYMAIL_SSO_AUTO_REGISTER` default. Explicitly enabling provisioning permits SSO registration even when ordinary registration is invite only. When provisioning is disabled, open public registration can still create an SSO account; with closed/invite-only registration, users must have an existing account or linked login identity. Provisioned users always start as Members.

## API, ChatGPT & MCP

PeltyMail exposes a personal REST API and an MCP server for agents (ChatGPT, Cursor, Claude, scripts).

### ChatGPT (easiest)

1. Open **Settings → API keys** → **Create ChatGPT key**.
2. In ChatGPT: create a GPT → **Actions** → Import from URL: `https://your-host/api/v1/openapi.json`.
3. Authentication = **API Key**, header name **`X-Api-Key`**, paste the key.

### REST / MCP

1. Create a key with the scopes you need (`read`, `send`, `write`).
2. Call REST under `/api/v1/…` with `Authorization: Bearer pm_…` or `X-Api-Key: pm_…`.
3. Or point an MCP client at **`POST /api/v1/mcp`** (Streamable HTTP).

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
