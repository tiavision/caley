# Configuration

All backend configuration is via environment variables. `backend/.env` is loaded automatically if present.

| Variable | Description | Required |
|---|---|---|
| `APP_BASE_URL` | Public URL of this app, for example `https://calendar.example.com` or `http://localhost:3000` locally. Also used for OIDC and WebAuthn origin setup. | Yes |
| `ENCRYPTION_KEY` | Passphrase used to derive the AES-256-GCM key for encrypted stored credentials. | Yes |
| `OIDC_ISSUER` | OIDC provider issuer URL. | Yes, except in demo mode |
| `OIDC_CLIENT_ID` | OIDC client ID. | Yes, except in demo mode |
| `OIDC_CLIENT_SECRET` | OIDC client secret. | Yes, except in demo mode |
| `DEMO_MODE` | `true` for a [demo](demo.md) with made-up data instead of a real Caley. | No |
| `DEMO_PUBLIC` | With `DEMO_MODE`: every visitor gets a copy of their own, deleted after 48 hours. For a [demo on the internet](demo.md#a-demo-for-everyone). | No |
| `CALDAV_PORT` | Backend listen port. Default: `3000`. | No |
| `OIDC_LOGOUT` | Set to `false` to skip OIDC RP-initiated logout. Default: `true`. | No |
| `OIDC_USER_ID_CLAIM` | OIDC claim used as user ID: `sub`, `preferred-username`, `email`, or `name`. Default: `sub`. A sign-in whose ID token lacks the claim is refused; `email` counts only with `email_verified`. `name` and `preferred-username` can often be changed by users, so they get a warning at startup. | No |
| `OIDC_SCOPES` | Scopes asked for at sign-in besides `openid profile email`, space-separated. For JMAP accounts that use your OIDC sign-in: `offline_access` (a refresh token) and what the mail server wants (with Stalwart as the provider: `urn:ietf:params:oauth:scope:mail`). Default: none. | No |
| `APP_CLIENT_ID` | The OIDC client your provider has for the phone app: a public client (PKCE). See [Phone App Sign-In](phone-app.md). | Only behind a proxy with its own sign-in |
| `APP_RESOURCE` | The resource (audience) the app's access tokens are made for, e.g. `https://calendar.example.com/api`. | With `APP_CLIENT_ID` |
| `APP_SCOPES` | Scopes the app asks for besides `openid profile email offline_access`, space-separated: with Pocket ID a permission of the API above. | No |
| `DATABASE_PATH` | SQLite database path. Default: `./data/caley.db`. | No |
| `STATIC_DIR` | Frontend dist directory. Default: `../frontend/dist`. | No |
| `SYNC_INTERVAL_MINS` | Background calendar/email sync interval. Default: `5`. | No |
| `SEARCH_MODE` | Full-text strategy: `default`, `trigram`, or a Snowball algorithm name such as `English` or `German`. After a change everything is indexed again: the texts of stored mails in the background after the start, and until that is done a search can miss some of them. Default: `default`. | No |
| `D2_PATH` | The program that draws the wiki's D2 diagrams. Default: `caley-d2` beside the `caley` program, where the Docker image has it. | No |
| `MAP_URL` | Fallback map URL template. Use `{q}` for the URL-encoded query. Default: `https://www.openstreetmap.org/search?query={q}`. | No |
| `WIKI_MAX_FILE_MB` | The largest file that can go into a wiki page, in MB. Images and PDFs are shown up to 20 MB, whatever this is. Default: `1024` (1 GB). | No |
| `WEBAUTHN_EXTRA_ORIGINS` | Additional allowed WebAuthn origins. | No |
| `TRUSTED_PROXIES` | Reverse proxies (IPs or CIDRs, comma-separated, e.g. `10.0.0.1,172.16.0.0/12`) whose `Forwarded` / `X-Forwarded-Proto` / `X-Forwarded-Host` headers are trusted. Default: none. | No |
| `NOTIFICATIONS_ALLOW_PRIVATE` | Allow push endpoints on loopback, private, and other non-public addresses (a push service such as ntfy on the server's own network). Default: `false`. | No |
| `ALLOW_PRIVATE_SERVERS` | Mail and calendar servers and file storages on non-public addresses that users' accounts may use (IPs, CIDRs or exact host names, comma-separated, e.g. `192.168.1.0/24,radicale`). Default: none. | No |

Caley connects to the mail and calendar servers of its users' accounts (CalDAV/CardDAV, IMAP/SMTP, JMAP, WebDAV) only on public internet addresses, so that a signed-in user cannot point it at the instance's own network. To use servers on your own network (a LAN mail server, a CalDAV server in the same Docker network), list them in `ALLOW_PRIVATE_SERVERS`, e.g. `-e ALLOW_PRIVATE_SERVERS=192.168.1.0/24,radicale`. When upgrading: accounts on private addresses stop syncing until their servers are listed there.

OIDC is the only way to sign in: the backend refuses to start without all three OIDC variables, unless `DEMO_MODE=true`. The OIDC redirect and post-logout URLs are built from the URL the app was opened at, so one instance can be used both through a reverse proxy and directly. A request from a `TRUSTED_PROXIES` peer takes its scheme and host from the forwarding headers; any other request is `http://` plus its `Host` header (the app does not terminate TLS); `APP_BASE_URL` is the fallback. Register the redirect URI of every URL you use with the provider:

```text
https://calendar.example.com/auth/oidc
http://10.0.0.5:3000/auth/oidc
```

## Signing In

Users set up their calendars, mail and encryption in the app after signing in.

There is no sign-in with CalDAV credentials: it would let anyone create an account by pointing it at a CalDAV server of their own. The [demo](demo.md) is the exception: its login page has an "Enter the demo" button that signs in as the fixed demo user, without credentials.
