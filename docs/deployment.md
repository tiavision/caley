# Deployment

Images are published on GitHub's container registry: `ghcr.io/tiavision/caley:main` follows the main branch; releases are tagged `:v<version>` and `:latest`. Podman works with the same flags as Docker. All variables are in [Configuration](configuration.md).

## Docker Compose

```yaml
services:
  caley:
    image: ghcr.io/tiavision/caley:main
    ports:
      - "3000:3000"
    volumes:
      - caley-data:/data
    environment:
      APP_BASE_URL: https://calendar.example.com
      ENCRYPTION_KEY: your-passphrase
      # Required: OIDC is the only sign-in.
      OIDC_ISSUER: https://auth.example.com
      OIDC_CLIENT_ID: caley
      OIDC_CLIENT_SECRET: secret

volumes:
  caley-data:
```

## Data and Backups

Persist `/data` or your configured `DATABASE_PATH` directory so SQLite data, cached mail files, the wiki and its files, sessions, credentials, and OpenPGP vault metadata survive restarts.

## Upgrading

- When upgrading from a version before shared wikis, or to one with hazel-cms 0.5 (the first after v2.1.0) or 0.9 (the first after v3.0.2): the wiki's database is converted at the first start, and the older version cannot open it afterwards. Copy `wiki.db`, `wiki.key` and `wiki-media/` (beside `caley.db`) with the server stopped first, if you may want to go back.
- With a language as `SEARCH_MODE`, the first start of a version with better word forms (the first after v3.0.2 is one) makes the search index anew by itself. Caley answers once the wiki's is done, which can take a few minutes with many pages; the mails' follows in the background.
- From a version before `ALLOW_PRIVATE_SERVERS`: accounts on private addresses stop syncing until their servers are [listed there](configuration.md).

## Reverse Proxy

- The app does not terminate TLS. Put it behind Caddy, nginx, Traefik, or another reverse proxy for HTTPS, and set `APP_BASE_URL` to the public HTTPS URL; OIDC and passkeys depend on it.
- Editing a wiki page together needs WebSockets through the reverse proxy, and the original `Host`. Caddy and Traefik pass both; nginx needs `proxy_http_version 1.1; proxy_set_header Upgrade $http_upgrade; proxy_set_header Connection "upgrade"; proxy_set_header Host $host;` for `/wiki-api/` and, for encrypted wikis, `/api/wiki/encrypted/live`. Without them pages are edited alone and merged when saved.
- If the proxy limits the size of a request (nginx: `client_max_body_size`, 1 MB by default) or buffers it, raise the limit and switch the buffering off for `/api/storage/link` (large files sent as links). Mails with attachments are up to 36 MB, files of wiki pages (`/wiki-api/admin/api/media`) up to 21 MB a request: larger ones, up to `WIKI_MAX_FILE_MB` (1 GB), are sent in parts of 4 MB.

### A Proxy With a Sign-In of Its Own

If your proxy asks for a sign-in before anything reaches Caley (forward auth), some paths must be excepted from it. Caley guards them itself and still asks everything else for its own sign-in. Leave out what you do not use:

| For | Paths |
|---|---|
| [AI agents](ai-agents.md) (they bring their own tokens; `/connect/`, where you approve one, stays behind the proxy's sign-in) | `/mcp` `/mcp/token` `/.well-known/oauth-protected-resource` `/.well-known/oauth-protected-resource/mcp` `/.well-known/oauth-authorization-server` |
| Public wiki pages (only pages someone made public, and the files those use) | `/s/*` `/en/s/*` `/de/s/*` `/assets/*` `/icons/*` `/favicon.ico` `/apple-touch-icon.png` `/site.webmanifest` `/wiki-api/api/v1/pages/*` `/wiki-api/media/*` `/wiki-api/img` `/api/public/diagram` |
| [Files sent as links](file-storage.md) | `/f/*` |

With Caddy, for example for AI agents and files sent as links:

```
@people not path /mcp /mcp/token /.well-known/oauth-protected-resource /.well-known/oauth-protected-resource/mcp /.well-known/oauth-authorization-server /f/*
forward_auth @people auth:9000 { ... }
```

The Android app needs a setup of its own there: [Phone App Sign-In](phone-app.md#behind-a-proxy-with-a-sign-in-of-its-own).
