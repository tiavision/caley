# Caley

Caley is a self-hosted personal groupware web app for calendars, tasks, contacts, email with OpenPGP encryption, and personal and shared wikis. AI agents can be connected to it over MCP, with access only to what you choose.

It connects to existing CalDAV, CardDAV, IMAP/SMTP, and JMAP servers, stores local cache data in SQLite, and serves a static web UI (plain HTML pages compiled by sinter) from a Rust backend. A desktop app shell (Tauri) opens a Caley server's pages in an app window.

## Features

- Calendar: CalDAV calendar sync, active-calendar filtering, event creation/editing/deletion, events spanning several days, recurring event overrides, events dragged to another day, ICS import/preview (also a file dropped on the calendar), read-only calendars (the server's, or switched read-only in Settings), reminders, full-text calendar search, live updates through SSE.
- Tasks: CalDAV tasks (VTODO), interoperable with other clients (Thunderbird, jtx Board, Apple Reminders, …). Smart lists (Today, Scheduled, Important, From mail, Completed) and your task lists, as a list in manual order or as a board by status. Due and start dates with optional times, priority, progress, tags, repeating tasks, subtasks, moving between lists, quick add. Tasks also appear in the calendar on their due day (overdue ones on today), where they can be ticked off or dragged to another day. New task lists can be created from the app.
- Wiki: your own tree of pages, and wikis shared with other users of the instance. It is kept on the Caley server; your own wiki is visible only to you.
  - Writing: as formatted text or as Markdown with a preview, with images, PDFs, checklists that can be ticked while reading, and tables edited in place. Code blocks are coloured, [Mermaid](https://mermaid.js.org/) and [D2](https://d2lang.com/) blocks are drawn as diagrams, and formulas are written in [Typst](https://typst.app/)'s notation.
  - Links: to other pages (they follow a page that is moved or renamed), and to mails, events, contacts and tasks. Each of these shows the pages that link to it, and "Remind me" makes a task that leads back to a page. A page can be made from a mail, or as meeting notes from an event.
  - Status: a page can have one (open, talking, waiting, done, rejected), for applications, requests and the like. The board shows those pages in a column for each; drag one to change it.
  - Templates: new pages and meeting notes can start from a page you saved as a template.
  - Together: people can read, edit or own a shared wiki, and edit a page at the same time, seeing each other's cursors. A single page can be made public by link.
  - Safety net: every earlier version can be looked at and restored. Deleted pages stay in the wiki's trash for 30 days. Images and files that no page uses any more, not even in an earlier version, are deleted after about a day.
  - Encrypted wikis: a wiki whose titles, texts, images and PDFs only you and the people you add can read, once your passkey has unlocked the vault that also opens your encrypted mail. The server stores what it cannot read; it still sees the wiki's name, how many pages and files there are, their size, who is in the wiki, who saved when, and who is editing which page. Before someone is added, you confirm that their key is theirs; when someone is removed, the wiki gets a new key. People can edit a page at the same time there, too, and see each other's cursors. Without public pages, export or AI agents. Keep a recovery key: without it or a passkey the pages cannot be opened again.
  - Search, and export and import of a whole wiki as Markdown files in a zip (also a zipped folder of notes, such as an Obsidian vault).
- Contacts: CardDAV addressbook sync, contact search/filtering, create/edit/delete contacts, contact photos, email/phone/address/org fields, map links for addresses. A contact's page also shows your wiki pages about them, tasks to get back to them, and the mails and events you have with them; a mail's sender can be added to the contacts. A contact can be a company: its page lists its people and gathers their notes, tasks, events and mails. The list can be sorted by when you were last in touch, by mail or event, or by who has gone quiet.
- Email: IMAP/SMTP accounts with autodiscovery, and JMAP accounts (Stalwart, Fastmail, …) signed in with a password, an API token, OAuth at the mail server, or your OIDC sign-in. Multiple accounts and identities, mailbox browsing, unread counts, message threads, flags/read state, move/delete (also by dragging), report spam / not spam, drafts, attachments, export, virtual folders, full-text search, new-mail notifications. Mails are written formatted, a reply or forward keeps the original as it is, and texts you use often are templates kept in the wiki. "Make a task" turns a mail into a task that links back to it, "Add to the wiki" puts its text and attachments on a new wiki page or on one you have.
- AI agents: assistants that speak MCP, such as Claude, can read the wikis, calendars, task lists, mail and contacts you choose, and add pages, events, tasks and drafts where you allow it. They never change, send or delete anything; an activity log shows what each one did. See [AI Agents (MCP)](#ai-agents-mcp).
- Notifications: new mail, calendar reminders and due tasks, in the browser while a page is open.
- Privacy: remote email image allow/block controls and same-origin image proxying.
- File storages by WebDAV (Seafile, Nextcloud, a NAS, …), connected in the settings: attach files from them to a mail, and send large files as links. The file goes to your storage, and Caley serves the link: until a date you choose, with a password if you like, and withdrawn whenever you want.
- Phishing hints: links whose text is not where they go ask before they open; warnings about the sender (a failed DMARC check by your own mail server, a contact's name on another address, lookalike domains, replies to another domain); risky attachments confirmed before the download.
- OpenPGP: public key storage, trusted sender keys, private key import, encrypted synced private-key vault, WebAuthn/passkey unlock, device approval flow, a printable recovery key for when all passkeys are lost, encrypted/signed message display, signature verification, Autocrypt key discovery, and protected headers when composing encrypted mail.
- Authentication: OIDC sign-in with Pocket ID, Keycloak, Authelia, Authentik, Stalwart, or another OIDC provider.
- Languages: English and German.
- Storage: SQLite database plus cached mail files under the configured data directory. Stored passwords and tokens (CalDAV, IMAP, JMAP, OIDC) are encrypted at rest.

## Architecture

- **`backend/`** — Rust 2024 Axum server. Handles auth, CalDAV/CardDAV/IMAP/SMTP/JMAP clients, SQLite persistence, encryption, sync tasks, Web Push, WebAuthn/OpenPGP endpoints, SSE, and static frontend serving. The JSON API is described by OpenAPI (`frontend/openapi.json`, generated).
- **`frontend/`** — Vite static multi-page app: HTML pages compiled by sinter (`@tiaforge-ui/sinter`), temper CSS (`@tiaforge-ui/temper`), Sass, TypeScript, and sinter's messages (an inlang project) for i18n.
- **`native/`** — Tauri 2 desktop app shell (Linux, Windows): a server picker that opens a Caley server's own pages in the app's webview.
- **`android/`** — the native Android app (Kotlin, Jetpack Compose).

There is no root-level package manager or workspace. Run backend, frontend, and app commands from their own directories.

## Requirements

- Rust toolchain with edition 2024 support.
- Node.js and npm for frontend development/builds.
- An OIDC provider for sign-in (not needed for the demo).
- A CalDAV server for calendars and tasks, and a CardDAV server for contacts (for example RustiCal, Radicale, Nextcloud, Stalwart).
- Optional: an IMAP/SMTP or JMAP account for email.
- Optional but recommended for PGP vault use: a PRF-capable passkey/WebAuthn authenticator and HTTPS origin.

## Configuration

All backend configuration is via environment variables. `backend/.env` is loaded automatically if present.

| Variable | Description | Required |
|---|---|---|
| `APP_BASE_URL` | Public URL of this app, for example `https://calendar.example.com` or `http://localhost:3000` locally. Also used for OIDC and WebAuthn origin setup. | Yes |
| `ENCRYPTION_KEY` | Passphrase used to derive the AES-256-GCM key for encrypted stored credentials. | Yes |
| `OIDC_ISSUER` | OIDC provider issuer URL. | Yes, except in demo mode |
| `OIDC_CLIENT_ID` | OIDC client ID. | Yes, except in demo mode |
| `OIDC_CLIENT_SECRET` | OIDC client secret. | Yes, except in demo mode |
| `CALDAV_PORT` | Backend listen port. Default: `3000`. | No |
| `OIDC_LOGOUT` | Set to `false` to skip OIDC RP-initiated logout. Default: `true`. | No |
| `OIDC_USER_ID_CLAIM` | OIDC claim used as user ID: `sub`, `preferred-username`, `email`, or `name`. Default: `sub`. A sign-in whose ID token lacks the claim is refused; `email` counts only with `email_verified`. `name` and `preferred-username` can often be changed by users, so they get a warning at startup. | No |
| `OIDC_SCOPES` | Scopes asked for at sign-in besides `openid profile email`, space-separated. For JMAP accounts that use your OIDC sign-in: `offline_access` (a refresh token) and what the mail server wants (with Stalwart as the provider: `urn:ietf:params:oauth:scope:mail`). Default: none. | No |
| `APP_CLIENT_ID` | The OIDC client your provider has for the phone app: a public client (PKCE). See [Phone App Sign-In](#phone-app-sign-in). | Only behind a proxy with its own sign-in |
| `APP_RESOURCE` | The resource (audience) the app's access tokens are made for, e.g. `https://calendar.example.com/api`. | With `APP_CLIENT_ID` |
| `APP_SCOPES` | Scopes the app asks for besides `openid profile email offline_access`, space-separated: with Pocket ID a permission of the API above. | No |
| `DATABASE_PATH` | SQLite database path. Default: `./data/caley.db`. | No |
| `STATIC_DIR` | Frontend dist directory. Default: `../frontend/dist`. | No |
| `SYNC_INTERVAL_MINS` | Background calendar/email sync interval. Default: `5`. | No |
| `SEARCH_MODE` | Full-text strategy: `default`, `trigram`, or a Snowball algorithm name such as `English` or `German`. Changing it rebuilds FTS indexes on startup. Default: `default`. | No |
| `D2_PATH` | The program that draws the wiki's D2 diagrams. Default: `caley-d2` beside the `caley` program, where the Docker image has it. | No |
| `MAP_URL` | Fallback map URL template. Use `{q}` for the URL-encoded query. Default: `https://www.openstreetmap.org/search?query={q}`. | No |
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

## Try It — Demo Mode

Demo mode lets you explore the full Caley UI without connecting to any external server (no CalDAV, no IMAP, no SMTP). It pre-seeds a realistic dataset so every part of the app has something to show.

### What's included

| Area | Data |
|---|---|
| Calendars | Work, Personal, Family — colour-coded — and a read-only Birthdays calendar |
| Events | ~18 seeds (recurring standups, appointments, vacation block, school events) expanding to 30+ occurrences |
| Task lists | Work (events and tasks), Home, and Caley (tasks only) |
| Tasks | 18 tasks dated relative to the first start: due today with a reminder, overdue, repeating (one in another time zone), with progress and subtasks, completed, and two made from mails |
| Wiki | 12 pages in a small tree (recipes, travel, work notes, applications with a status) with links, a table and checklists, and a shared wiki "Family" |
| Contacts | 31 people with emails, phone numbers, and organisations, and a company |
| Email — Work account | 15 inbox messages (invoices, PRs, alerts, meeting notes, and a phishing example to try the warnings on), Sent, Drafts, Archive, Trash, Junk |
| Email — Personal account | 8 inbox messages (bank statement, friend threads, newsletters), Sent, Drafts, Trash, Newsletters |
| File storage | "Cloud" with a few text files to attach; files sent as links are not kept, their links give a short text |

Messages have styled HTML bodies. Unread/read state, flags, delete, and move all work locally. Compose returns success without sending. Event, task, and contact changes are kept in the local database only.

### Showcase

#### Light theme

<p>
  <a href="https://github.com/tiavision/caley/raw/main/docs/screenshots/caley-calendar.png"><img src="docs/screenshots/caley-calendar.png" alt="Caley demo calendar month view with events and tasks in light theme" width="49%"></a>
  <a href="https://github.com/tiavision/caley/raw/main/docs/screenshots/caley-tasks.png"><img src="docs/screenshots/caley-tasks.png" alt="Caley demo task list with priorities, due dates, progress and subtasks in light theme" width="49%"></a>
</p>
<p>
  <a href="https://github.com/tiavision/caley/raw/main/docs/screenshots/caley-tasks-board.png"><img src="docs/screenshots/caley-tasks-board.png" alt="Caley demo task board with To do, Doing, Done and Cancelled columns in light theme" width="49%"></a>
  <a href="https://github.com/tiavision/caley/raw/main/docs/screenshots/caley-mail.png"><img src="docs/screenshots/caley-mail.png" alt="Caley demo mail inbox with an invoice open and the task made from it in light theme" width="49%"></a>
</p>
<p>
  <a href="https://github.com/tiavision/caley/raw/main/docs/screenshots/caley-compose.png"><img src="docs/screenshots/caley-compose.png" alt="Caley demo email compose dialog in light theme" width="49%"></a>
  <a href="https://github.com/tiavision/caley/raw/main/docs/screenshots/caley-contacts.png"><img src="docs/screenshots/caley-contacts.png" alt="Caley demo contacts list in light theme" width="49%"></a>
</p>
<p>
  <a href="https://github.com/tiavision/caley/raw/main/docs/screenshots/caley-search.png"><img src="docs/screenshots/caley-search.png" alt="Caley demo calendar search results in light theme" width="49%"></a>
  <a href="https://github.com/tiavision/caley/raw/main/docs/screenshots/caley-wiki.png"><img src="docs/screenshots/caley-wiki.png" alt="Caley demo wiki page with a table beside the page tree in light theme" width="49%"></a>
</p>
<p>
  <a href="https://github.com/tiavision/caley/raw/main/docs/screenshots/caley-wiki-diagrams.png"><img src="docs/screenshots/caley-wiki-diagrams.png" alt="Caley wiki page with a diagram, a formula and code in light theme" width="49%"></a>
  <a href="https://github.com/tiavision/caley/raw/main/docs/screenshots/caley-agents.png"><img src="docs/screenshots/caley-agents.png" alt="Caley settings for the access of an AI agent in light theme" width="49%"></a>
</p>

#### Dark theme

<p>
  <a href="https://github.com/tiavision/caley/raw/main/docs/screenshots/caley-calendar-dark.png"><img src="docs/screenshots/caley-calendar-dark.png" alt="Caley demo calendar month view with events and tasks in dark theme" width="49%"></a>
  <a href="https://github.com/tiavision/caley/raw/main/docs/screenshots/caley-tasks-dark.png"><img src="docs/screenshots/caley-tasks-dark.png" alt="Caley demo task list with priorities, due dates, progress and subtasks in dark theme" width="49%"></a>
</p>
<p>
  <a href="https://github.com/tiavision/caley/raw/main/docs/screenshots/caley-tasks-board-dark.png"><img src="docs/screenshots/caley-tasks-board-dark.png" alt="Caley demo task board with To do, Doing, Done and Cancelled columns in dark theme" width="49%"></a>
  <a href="https://github.com/tiavision/caley/raw/main/docs/screenshots/caley-mail-dark.png"><img src="docs/screenshots/caley-mail-dark.png" alt="Caley demo mail inbox with an invoice open and the task made from it in dark theme" width="49%"></a>
</p>
<p>
  <a href="https://github.com/tiavision/caley/raw/main/docs/screenshots/caley-compose-dark.png"><img src="docs/screenshots/caley-compose-dark.png" alt="Caley demo email compose dialog in dark theme" width="49%"></a>
  <a href="https://github.com/tiavision/caley/raw/main/docs/screenshots/caley-contacts-dark.png"><img src="docs/screenshots/caley-contacts-dark.png" alt="Caley demo contacts list in dark theme" width="49%"></a>
</p>
<p>
  <a href="https://github.com/tiavision/caley/raw/main/docs/screenshots/caley-search-dark.png"><img src="docs/screenshots/caley-search-dark.png" alt="Caley demo calendar search results in dark theme" width="49%"></a>
  <a href="https://github.com/tiavision/caley/raw/main/docs/screenshots/caley-wiki-dark.png"><img src="docs/screenshots/caley-wiki-dark.png" alt="Caley demo wiki page with a table beside the page tree in dark theme" width="49%"></a>
</p>
<p>
  <a href="https://github.com/tiavision/caley/raw/main/docs/screenshots/caley-wiki-diagrams-dark.png"><img src="docs/screenshots/caley-wiki-diagrams-dark.png" alt="Caley wiki page with a diagram, a formula and code in dark theme" width="49%"></a>
  <a href="https://github.com/tiavision/caley/raw/main/docs/screenshots/caley-agents-dark.png"><img src="docs/screenshots/caley-agents-dark.png" alt="Caley settings for the access of an AI agent in dark theme" width="49%"></a>
</p>

### Run with Docker

```bash
docker run --rm -p 3000:3000 \
  -e DEMO_MODE=true \
  -e APP_BASE_URL=http://localhost:3000 \
  -e ENCRYPTION_KEY=demo-key \
  ghcr.io/tiavision/caley:main
```

Open `http://localhost:3000` and choose "Enter the demo": no credentials are needed.

### Run locally

```bash
cd backend
DEMO_MODE=true APP_BASE_URL=http://localhost:3000 ENCRYPTION_KEY=demo-key cargo run
```

Open `http://localhost:3000`. Or start the Vite dev server alongside it for hot-reload:

```bash
cd frontend && npm install && npm run dev   # http://localhost:5173
```

### Notes

- Demo data lives in `./data/demo.db`, separate from the regular `caley.db`. Delete it to reset to the original seed data.
- Credential rows are re-encrypted on every startup, so you can freely change `ENCRYPTION_KEY` between runs.
- OIDC login is not available in demo mode. Passkeys and the OpenPGP vault work when you open the app at `APP_BASE_URL` (or an origin in `WEBAUTHN_EXTRA_ORIGINS`).

## Local Development

Start the backend, with your OIDC provider (or `DEMO_MODE=true` instead of the three OIDC variables, see Try It — Demo Mode):

```bash
cd backend
APP_BASE_URL=http://localhost:3000 ENCRYPTION_KEY=dev-secret \
  OIDC_ISSUER=https://auth.example.com OIDC_CLIENT_ID=caley OIDC_CLIENT_SECRET=secret cargo run
```

Start the frontend dev server in another terminal:

```bash
cd frontend
npm install
npm run dev
```

Open `http://localhost:5173`. The Vite dev server proxies `/api`, `/auth`, and `/logout` to `http://localhost:3000`.

Useful commands:

```bash
cd backend
cargo check
cargo test
cargo build --release
```

```bash
cd frontend
npm run build
npm run preview
npm test
```

## Running The Built App

Build the frontend:

```bash
cd frontend
npm install
npm run build
```

Run the backend and serve the built frontend:

```bash
cd backend
APP_BASE_URL=http://localhost:3000 ENCRYPTION_KEY=change-me \
  OIDC_ISSUER=https://auth.example.com OIDC_CLIENT_ID=caley OIDC_CLIENT_SECRET=secret cargo run
```

The backend serves `frontend/dist` by default. Use `STATIC_DIR` if the built frontend lives somewhere else.

## Docker

Images are published on GitHub's container registry: `ghcr.io/tiavision/caley:main` follows the main branch; releases are tagged `:v<version>` and `:latest`.

To build the image yourself instead:

```bash
docker build -t caley .
```

Run (OIDC is required):

```bash
docker run -p 3000:3000 \
  -v caley-data:/data \
  -e OIDC_ISSUER=https://auth.example.com \
  -e OIDC_CLIENT_ID=caley \
  -e OIDC_CLIENT_SECRET=secret \
  -e APP_BASE_URL=https://calendar.example.com \
  -e ENCRYPTION_KEY=your-passphrase \
  ghcr.io/tiavision/caley:main
```

Docker Compose example:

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

Persist `/data` or your configured `DATABASE_PATH` directory so SQLite data, cached mail files, the wiki and its files, sessions, credentials, and OpenPGP vault metadata survive restarts.

When upgrading from a version before shared wikis, or to one with hazel-cms 0.5 (the first after v2.1.0): the wiki's database is converted at the first start, and the older version cannot open it afterwards. Copy `wiki.db`, `wiki.key` and `wiki-media/` (beside `caley.db`) with the server stopped first, if you may want to go back.

Podman works with the same build/run flags.

## The Desktop App

`native/` is a Tauri 2 shell around your Caley server: add a server's URL once, and the app opens its pages (sign-in, session, and data stay on the server). Each [release](https://github.com/tiavision/caley/releases) carries a Windows `.exe` and installer.

To build it yourself, see the requirements and commands in `native/` (`npm run dev`).

## The Android App

`android/` is a native app for Android 8 and later: mail, calendar, tasks, the wiki and people, with swipes, an offline copy and light and dark. On the server, set up [the phone app's sign-in](#phone-app-sign-in).

**Install it with updates:** in [Obtainium](https://github.com/ImranR98/Obtainium), add the app `https://github.com/tiavision/caley` and filter its APKs (a regular expression) by `caley-app`. It installs the newest [release](https://github.com/tiavision/caley/releases) and offers the later ones. By hand: `caley-app-<version>.apk` of the release. (The other APK there, `…-android-arm64.apk`, is the older app that shows the web pages.)

**Test builds:** every push that changes `android/` builds an APK (Actions → App, the artifact `caley-app`). To build it yourself: a JDK (17 or later) and the Android SDK, then `./gradlew :app:assembleDebug` in `android/`.

### The Signing Key

Android installs an update only when it is signed with the same key as the app on the phone, so the repository needs a key that never changes. Without one, releases carry no `caley-app` APK, and test builds are signed with a stand-in key that changes now and then.

1. **Make the key** on your own computer (`keytool` comes with Java). It asks for a password; one without backslashes:

   ```bash
   keytool -genkeypair -keystore caley.jks -alias caley -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=Caley"
   ```

2. **Back it up**: `caley.jks` and its password, somewhere safe and outside the repository. Once it is lost, the app on the phones can never be updated again, only uninstalled and installed anew.
3. **Give it to GitHub** as secrets of the repository (Settings → Secrets and variables → Actions): `ANDROID_KEYSTORE` (what `base64 -w0 caley.jks` prints), `ANDROID_KEYSTORE_PASSWORD` and `ANDROID_KEY_ALIAS` (`caley`).

An app installed before, signed with the stand-in key or under the earlier ID `app.caley.android`, has to be uninstalled first: two of them would both answer the sign-in. What was only on the phone goes with it (mails not sent, changes not synced, the phone's access to the vault); the rest is on the server.

## Authentication Modes

OIDC is the only sign-in: the login page offers the OIDC provider, and the backend does not start without the three OIDC variables. Users configure CalDAV, email, and encryption settings after signing in.

There is no sign-in with CalDAV credentials: it would let anyone create an account by pointing it at a CalDAV server of their own. The demo (`DEMO_MODE=true`) is the exception: its login page has an "Enter the demo" button that signs in as the fixed demo user, without credentials.

## Phone App Sign-In

The Android app (`android/`) signs in once, in the phone's browser. Where Caley is reachable by itself there is nothing to set up: install the app ([The Android App](#the-android-app)), enter Caley's address and sign in as on the web. Caley then asks whether to let the app in.

The provider needs no other client for this. Caley gives the phone a sign-in of its own, which ends when you sign out in the app or under Settings → Phones signed in, or when the phone was not used for 90 days. Removing or disabling someone at the provider does not end it by itself. The app needs an `https://` address: behind a TLS proxy, set `APP_BASE_URL` to it (or `TRUSTED_PROXIES`).

### Behind a Proxy With a Sign-In of Its Own

A proxy that asks for a sign-in before anything reaches Caley (forward auth) stops the app. With [authward](https://github.com/tiaforge/authward) the app can sign in at the identity provider instead, and that one sign-in opens the proxy and Caley. Only this setup needs the steps below.

The app needs a client of its own at the provider. Keep the client the web pages sign in with (`OIDC_CLIENT_ID`) as it is. The steps below use Pocket ID's words; another provider needs the same things.

1. **Make an API for Caley** at the provider, e.g. `https://calendar.example.com/api`, with a permission, e.g. `caley`. The address is only a name and need not open anything, but it must be written exactly the same in every step.
2. **Make a second client** for the app, e.g. `Caley app`:
   - callback URL `app.caley://signed-in`
   - public client (no secret), with PKCE
   - open to the people who use the app, if clients are limited to groups
3. **Connect the two:** in the API, under its Clients, allow `Caley app` the permission `caley` on behalf of people.
4. **Tell Caley** and restart it:

   ```bash
   APP_CLIENT_ID=<the client ID of "Caley app", not OIDC_CLIENT_ID>
   APP_RESOURCE=https://calendar.example.com/api
   APP_SCOPES=caley   # the API's permission; leave it out if there is none
   ```

5. **Tell authward**, if it is in front of Caley, on Caley's host, and restart it:

   ```toml
   [host."calendar.example.com"]
   resource = "https://calendar.example.com/api"
   bypass_paths = ["/api/auth/app"]
   ```

   The open path is where the app learns how to sign in. It says only the provider's address, the client ID, the resource and the scopes, none of which is secret.
6. **Check it:** `https://calendar.example.com/api/auth/app`, opened in a private browser window, shows `"enabled":true` and your client ID. A sign-in page instead means that step 5 is missing; `"enabled":false` that step 4 is.
7. **Install the app** ([The Android App](#the-android-app)), enter Caley's address and sign in.

If Caley's host in authward has a `required_group`, the app's token must name the person's groups too. Pocket ID (3.0 or later) leaves them out of access tokens unless told otherwise:

1. Turn on the feature Claim mappings, duplicate the built-in policy, and in the copy edit the claim `groups`: under "Included in", also tick the access token.
2. Choose that policy in the settings of `Caley app` (Claim mapping policy). Other clients keep theirs.
3. Have the app ask for the groups: `APP_SCOPES="caley groups"`.

Then sign in to the app again: a token from before does not have them.

For other setups: the app sends its token in the header `X-Auth-Token` (authward's default), and a proxy with a sign-in of its own must accept such tokens or let the app's requests through. The provider must sign the token as a JWT whose audience is the resource and which names the client (`client_id` or `azp`). Whose data the app reaches follows `OIDC_USER_ID_CLAIM`, as in the browser.

## AI Agents (MCP)

AI assistants that speak MCP (the Model Context Protocol) can read and add to what you allow them. Settings → AI agents shows the address to give to one, `https://<your Caley>/mcp`; for Claude Code:

```bash
claude mcp add --transport http caley https://calendar.example.com/mcp
```

The agent opens a page of Caley where you, signed in as always, choose what it may reach: all or some of your wikis, calendars, task lists and mail accounts, your contacts, and where it may add pages, events, tasks or drafts. It never changes, sends or deletes anything. You can change or end this in the settings, and for one wiki, also one made later, in the menu under its name ("AI agents…"), without connecting the agent again; a connection that is not used for 90 days ends by itself.

- An agent adds events and tasks only to calendars and lists that nobody else has, and events without guests, so what it has read stays with you. An agent that reads more than wikis (mail, calendars, task lists or contacts) adds pages only to your own wiki, unless you allow it for a shared wiki on purpose: everyone in that wiki sees what it adds, and an agent tricked by a mail could put something private there. Caley learns from the CalDAV server which calendars are shared (their owner, their invitations); a server that says nothing of it leaves that to you when you allow adding.
- Of your mail an agent reads the accounts you choose, as far back as you say (30 days unless you change it) and, if you like, only what comes from your contacts. Spam, rejected mail, trash and encrypted mail it never gets, whatever you choose; Caley tells these folders by what the mail server says they are for and by their names. After an update an account's mail can be read once it has been synced. An agent saves drafts, you send them; look at who a draft is to first, since a mail can ask for answers to go to somebody else than its sender.
- Anybody can send you a mail written to trick an agent. Caley gives it the text you would see and leaves out what is hidden in a mail as far as it recognises it, but it cannot control what the agent does with what it reads, or with its other tools. Allow only what it needs.
- One connection may add at most 200 things in 24 hours.
- Settings → AI agents → Activity shows what each agent opened, searched and added in the last 30 days, without the words it searched for.
- Give the agent the address you open Caley at yourself. The addresses it is sent to are built from the request, as for OIDC (`TRUSTED_PROXIES`).
- Agents are not registered: each names a web address where it describes itself, for Claude `claude.ai`, which Caley fetches when you connect it. The server needs access to it.
- An agent on your computer reaches Caley as your browser does. One that runs elsewhere, such as Claude on the web, needs Caley to be reachable from the internet. If your proxy asks for a sign-in of its own, except the paths the agent calls itself, which Caley protects with the agent's tokens; the page where you approve it (`/connect/`) stays behind the proxy's sign-in. With Caddy:

  ```
  @people not path /mcp /mcp/token /.well-known/oauth-protected-resource /.well-known/oauth-protected-resource/mcp /.well-known/oauth-authorization-server
  forward_auth @people auth:9000 { ... }
  ```

## Data And Security Notes

- CalDAV, IMAP, JMAP, and file storage passwords and tokens, and the users' OIDC tokens, are encrypted at rest using AES-256-GCM with a key derived from `ENCRYPTION_KEY` via HKDF-SHA256.
- A CalDAV/CardDAV account's credentials are sent only to its own server; remote mail images and push endpoints are fetched only from public addresses.
- OpenPGP private keys are stored through the encrypted vault flow and should only be decrypted client-side, after WebAuthn unlock or with the recovery key the user printed. The server never sees that key; without it and without a passkey, nobody can open the vault.
- Sessions are stored in SQLite and expire after 7 days of inactivity.
- The app does not terminate TLS. Put it behind Caddy, nginx, Traefik, or another reverse proxy for HTTPS.
- People are added to a shared wiki by the email address of their sign-in, so the identity provider must send `email` with `email_verified: true`; without it nobody finds them (signing in is not affected). They must have signed in once since the upgrade.
- Editing a wiki page together needs WebSockets through the reverse proxy, and the original `Host`. Caddy and Traefik pass both; nginx needs `proxy_http_version 1.1; proxy_set_header Upgrade $http_upgrade; proxy_set_header Connection "upgrade"; proxy_set_header Host $host;` for `/wiki-api/` and, for encrypted wikis, `/api/wiki/encrypted/live`. Without them pages are edited alone and merged when saved.
- Ordinary wikis are not encrypted in the database; encrypted wikis are, with keys the server never has. An administrator who changes the app that is served could still read along once a wiki is unlocked, as with encrypted mail.
- A wiki page made public can be read by anyone with its link (`/s/<id>`), without signing in.
  If your proxy asks for a sign-in of its own, except the paths such a page needs; Caley answers there only for pages someone made public and the files those use, and still asks everything else for its own sign-in. With Caddy (the paths for AI agents, above, go in the same list):

  ```
  @people not path /s/* /en/s/* /de/s/* /assets/* /icons/* /favicon.ico /apple-touch-icon.png /site.webmanifest /wiki-api/api/v1/pages/* /wiki-api/media/* /wiki-api/img /api/public/diagram
  forward_auth @people auth:9000 { ... }
  ```
- Use the public HTTPS URL as `APP_BASE_URL` in production, especially for OIDC and WebAuthn.

### Files Sent As Links

A file sent as a link is on the storage its sender connected by WebDAV, in the folder chosen there. Its link, `/f/<id>` on `APP_BASE_URL`, needs no sign-in: whoever has it can download the file until it expires (30 days, or the date chosen), is withdrawn in the settings, or the storage is disconnected; with a password, only who knows that too. The file is then deleted from the storage. The page names the file, its size and the date, nothing about the sender or the storage, and files are only ever downloaded, never shown.

Behind a proxy with a sign-in of its own, let `/f/*` through, and nothing else for this. If the proxy limits the size of a request (nginx: `client_max_body_size`, 1 MB by default) or buffers it, raise the limit and switch the buffering off for `/api/storage/link`; mails with attachments are up to 36 MB.

What the storage needs: WebDAV with a username and a password. For Seafile, its WebDAV extension must be switched on; with single sign-on or two-factor authentication it has a WebDAV password of its own in the profile, and encrypted libraries are not reachable by WebDAV. That password opens everything the user has there, so a user of its own for Caley is the safer choice.

## Account Management

Users can delete their account from the settings page. This removes stored credentials, database-backed cached data, email metadata, contacts, calendar and task data, OpenPGP vault metadata, and flushes the current session.
