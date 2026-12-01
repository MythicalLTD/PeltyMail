# PeltyMail

Self-hosted, open-source email client built for everyone. That works on any device!!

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
