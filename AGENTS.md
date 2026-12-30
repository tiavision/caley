# AGENTS.md

A short orientation. `CLAUDE.md` is the full guide (modules, API, conventions, demo data): read it before changing code.

## Structure

Three independent packages, no root-level tooling:

- **`backend/`** — Rust 2024 Axum binary. Handles auth, CalDAV/CardDAV/IMAP/SMTP/JMAP clients, SQLite persistence, encryption, background sync, SSE, Web Push, WebAuthn/OpenPGP endpoints, and static frontend serving.
- **`frontend/`** — Vite static multi-page app of sinter-compiled HTML pages (`@tiaforge-ui/sinter`). temper CSS (`@tiaforge-ui/temper`, `data-tm-*` attributes) + Sass for app-specific rules, TypeScript strict mode, sinter's messages (`messages/{locale}.json`, an inlang project) for i18n.
- **`native/`** — Tauri 2 desktop app shell (Windows, Linux): a server picker that opens a Caley server's own pages in the app's webview.
- **`android/`** — the native Android app (Kotlin, Jetpack Compose): its own screens over the same API. See Native Android App.

There is no root `package.json`, Cargo workspace, or shared command runner. Work inside the package directory.

## App Capabilities

Caley is a personal groupware app, not just a calendar viewer:

- Calendar: CalDAV accounts, calendar listing/filtering, read-only calendars, event create/edit/delete, multi-day events, recurring event overrides, drag to another day, ICS import/preview, reminders, calendar search.
- Tasks: CalDAV tasks (VTODO) on `/tasks/`: smart lists (Today, Scheduled, Important, From mail, Completed) and task lists, list view in manual order and board view by status, due/start dates, priority, progress, tags, repeat rules, subtasks, moves between lists. Tasks also show in the calendar on their due day.
- Contacts: CardDAV addressbooks, contact list/search/filtering, create/edit/delete contacts, contact photos, address map links.
- Email: IMAP/SMTP accounts with autodiscovery and JMAP accounts (password, API token, OAuth at the mail server, or the user's OIDC sign-in), multiple identities, mailboxes, unread counts, threads, flags/read state, move/delete, spam/not spam, drafts, attachments, export, virtual folders, full-text mail search, remote image privacy controls, phishing hints, new-mail notifications, tasks made from mail.
- Search over everything on `/find/` (Ctrl+K): contacts, wiki pages, tasks, events, mails.
- Notifications: Web Push to the Android app's UnifiedPush registrations (new mail, calendar reminders).
- Encryption: WebAuthn/passkey enrollment, OpenPGP public key storage, synced encrypted private-key vault, device approval flow, key import, own-key identity management, trusted sender keys, PGP-aware mail display and compose paths.

## Backend

- Run: `cargo run` from `backend/` -> `localhost:3000`.
- Check/test: `cargo check`, `cargo test`, `cargo fmt --check` from `backend/`.
- Configuration is via CLI/env vars; `backend/.env` is loaded automatically by `dotenvy`.
- Required: `APP_BASE_URL`, `ENCRYPTION_KEY`, and the OIDC variables `OIDC_ISSUER`, `OIDC_CLIENT_ID`, `OIDC_CLIENT_SECRET` (OIDC is the only sign-in; without them the backend refuses to start unless `DEMO_MODE=true`).
- Optional: `CALDAV_PORT` (default `3000`), `OIDC_LOGOUT` (default `true`), `OIDC_USER_ID_CLAIM` (default `sub`), `OIDC_SCOPES`, `APP_CLIENT_ID` with `APP_RESOURCE` and `APP_SCOPES` (the phone app's sign-in at the identity provider; without them Caley signs it in itself), `DATABASE_PATH` (default `./data/caley.db`), `STATIC_DIR` (default `../frontend/dist`), `SYNC_INTERVAL_MINS` (default `5`), `SEARCH_MODE` (`default`, `trigram`, or Snowball algorithm name such as `German`), `MAP_URL` (URL template with `{q}` placeholder), `WEBAUTHN_EXTRA_ORIGINS`, `TRUSTED_PROXIES`, `NOTIFICATIONS_ALLOW_PRIVATE`, `ALLOW_PRIVATE_SERVERS` (the users' mail and calendar servers are reached only on public addresses; this lists the exceptions: IPs, CIDRs, exact host names).
- SQLite via `sqlx` with bundled SQLite; migrations live in `backend/migrations/`.
- The JSON API is described by OpenAPI (utoipa); the spec is `frontend/openapi.json`. After changing a route run `UPDATE_OPENAPI=1 cargo test openapi`, then `npx sinter check --strict` in `frontend/`.
- Sessions are stored in SQLite: a signed-in one is kept 7 days from its last change, one nobody signed in with an hour. Requests with an unsafe method from another site are refused (`cross_site.rs`, 403 `cross_site`).
- Stored passwords and tokens are encrypted at rest with AES-256-GCM. The key is derived from `ENCRYPTION_KEY` via HKDF-SHA256.
- PGP private keys are managed through the frontend vault flow and stored only as encrypted vault/key records.

## Authentication

OIDC is the only sign-in. There is no sign-in with CalDAV credentials (it would let anyone create an account with a CalDAV server of their own); CalDAV, email, and encryption settings are configured in the app after signing in.

- Login page: `/` (`/en/`, `/de/`).
- `POST /auth/login`: the demo's sign-in, registered only with `DEMO_MODE=true` (no credentials, the fixed demo user).
- `/auth/oidc`: OIDC login trigger/callback. Register `{origin}/auth/oidc` at the provider for every origin the app is opened at.
- `POST /auth/app`: the phone app's access token exchanged for a session (`app_auth.rs`); `GET /api/auth/app` (public) says where the app signs in: the identity provider, or Caley itself (`app_auth/own.rs`).
- `GET /logout`: unified logout.
- `GET /api/auth/config`: public endpoint reporting what the login page offers (`oidc_enabled`, `demo_mode`).
- Protected handlers use `CurrentUser` from `oidc.rs`, which reads OIDC claims first and then the server-side session. Do not use `OidcClaims` directly in route handlers.
- `RequireAuthLayer` allows public routes/static assets and otherwise requires OIDC claims or a session user.

## Important Backend Modules

- `main.rs`: config, state, routes, auth layers, WebAuthn setup, security headers.
- `api.rs`: the `/api` router built from the handlers' OpenAPI annotations.
- `oidc.rs`, `local_auth.rs`, `landing.rs`, `public_origin.rs`: auth, session, current user, where a sign-in lands.
- `settings.rs`, `caldav.rs`, `calendar.rs`, `sync.rs`: CalDAV settings, calendar/event APIs, background calendar sync.
- `tasks.rs`, `caldav/tasks.rs`, `db/task_db.rs`: tasks (VTODO) API, parsing and in-place edits, cache.
- `carddav.rs`, `contacts.rs`: CardDAV addressbook/contact support.
- `email.rs`, `email_db.rs`, `email_sync.rs`, `imap_client.rs`, `email_autodiscover.rs`, `jmap/`: email accounts, sync/cache, SMTP, JMAP, identities, mail APIs.
- `notifications.rs`, `reminders.rs`: Web Push (new mail, calendar reminders).
- `pgp.rs`: WebAuthn and OpenPGP vault/public-key endpoints.
- `crypto.rs`: encrypted-at-rest helpers.
- `search.rs`: calendar/mail FTS normalization and query generation.
- `sse.rs`: live calendar/task/contact/email update events.
- `embed.rs`, `static_files.rs`: the pages with their API data embedded, static file caching.
- `demo/`: demo mode seed data.

## Frontend

- Install: `npm install` from `frontend/`.
- Dev server: `npm run dev` -> usually `localhost:5173`, proxying `/api`, `/auth`, and `/logout` to the backend.
- Build: `npm run build` -> `frontend/dist/` (one copy of each page per language: `dist/en/…`, `dist/de/…`). Restart the backend after a build: it reads the pages at startup.
- Preview: `npm run preview`.
- Tests: `npm test` (Vitest with jsdom, sinter's testing helpers).
- Rendered-page audit: `npm run inspect` (needs a `DEMO_MODE` backend on `:3000`).
- Pages: `/`, `/calendar/`, `/tasks/`, `/contacts/`, `/mail/`, `/mail/view/`, `/search/`, `/settings/`.
- Each page is an HTML file compiled by sinter (`<page>/index.html`, entry script `src/main/<page>.ts`); shared markup is sinter components in `src/components/`, the app pages share `src/layouts/app-layout.html`, imperative code is in `src/actions/`, page-wide listeners in `src/islands/`, shared TS in `src/lib/`. See CLAUDE.md "Frontend Notes" for the conventions.
- Verify changes against the build served by a `DEMO_MODE` backend, not the Vite dev server.

## App Shell

- From `native/`: `npm run dev` (desktop), `npm run build:windows`.
- It bundles only the server picker (`native/ui/`); the servers' pages are served by the backend.

## Account Deletion

`DELETE /api/account` deletes all user data from the database and clears the session.

## Native Android App

`android/` is the native app (Kotlin, Jetpack Compose, Material 3; Android 8 and later): its own screens over the server's API, not its pages. It installs as `dev.tiaforge.caley` (its `applicationId`, never to be changed; the code's package stays `app.caley`). A Gradle build of its own (`./gradlew`, versions in `gradle/libs.versions.toml`): `core` is plain Kotlin that knows no Android (its tests are ordinary JVM tests), `app` the screens and what touches the phone.

- Sign-in (`core`'s `SignIn.kt`, `Caley.kt`): `GET /api/auth/app` says where; the phone's browser with PKCE, back at `app.caley://signed-in`; the access token goes with every request as `X-Auth-Token` (what authward in front of Caley takes) and is exchanged at `POST /auth/app` for a session cookie, anew when the session or the token is over. A demo server signs in with `POST /auth/login`. Tokens and the cookie are encrypted with a key of the Android Keystore (`Keys.kt`), nothing of the app is in the phone's backups.
- Offline (`core`'s `Offline.kt`, `Repository.kt`): every answer is kept in SQLite under its `Query`'s key and shown at once; the server is asked meanwhile. Every change is a `Change` in a line that is kept, sent in order and again once there is a connection; a move or deletion waits 5 s for its Undo, and hides its item (`hidden`) from then on. A change the server refuses is dropped, said, and the lists are read again. Screens read through `load(query, topics)` (`ui/Data.kt`); a `Topic` is what the event stream (while the app is open) says has changed. Queries are made anew at each composition: compare keys, never the objects.
- Mail is parsed on the phone from its source, cut as the web page reads it (`MailContent.kt`). HTML bodies are shown by sinter-mail, the web reader's display, in a web view (`HtmlView.kt`): a page built from `frontend/app-mail` into the app's assets (`npm run build:app-mail`, its output committed so that the app builds without Node; CI fails while it is stale). Only that page's script runs, never the mail's (its policy; the reader makes elements, no markup); it has no network and no interface into the app: page, mail (`/message`) and images (`/image`: the mail's own, or through the server's image proxy from allowed origins) are requests to `https://mail.invalid` that the app answers itself, a tapped link is a navigation to `https://link.invalid/` it catches, with what the link claims when it is to be asked about first (`linkPrompts`' rule), and `/drawn` says the mail stands there (not within 10 s, an old web view: the mail's text is shown). Unlike on the web, a mail that only claims to work on a dark page, without rules for one, gets the light sheet (`unclaimed`). The only other web view shows a D2 diagram the server drew, as an `<img>` (`Diagram.kt`). Encrypted mail opens in the browser for now.
- Links between things are the web's addresses (`Target` in `Wiki.kt` reads and writes them: `/mail/?mid=`, `/calendar/?uid=`, `/tasks/?uid=`, `/contacts/?uid=`, `entry:<id>`), so what one makes the other opens.
- Opened by other apps (`MainActivity.take`, an `Opening`; any app can send these, so each only shows a screen): the app is one of the phone's mail apps (`mailto:` links, with the address, subject and text many apps give beside them, `OutgoingMail.with`; `APP_EMAIL`; anything shared becomes a new mail's text and attachments, `Caley.arriving`, taken by its screen as picked files are). Calendar files and contacts (`FileKind`, by type, name or beginning; up to 5 MB) open a sheet (`ui/FileSheets.kt`), from other apps and as a mail's attachments: `Over.AddEvents` through the server's import (its preview says what is replaced; `mail` ties the events to a mail, not to a decrypted one), `Over.AddPeople` with `core`'s `VCard` (2.1 too; no photos), who is in the contacts by address not chosen. Shared rather than opened, the sheet also offers to attach the file to a mail. `content:` addresses only, never the app's own.
- Folder kinds, colours by name and dates follow the web page's rules (`src/lib/` of the frontend); change both.
- Notifications while the app is closed: UnifiedPush, `Push.kt`. `SyncWorker` refreshes every hour and sends what waits.
- Strings: `res/values/strings.xml` and `values-de`; both need every name. Icons: `ui/Icons.kt`, lucide's paths, as temper's.
- Left to the web for now: encrypted mail, others' cursors in the wiki's editor (a save is merged or asks), the task board, wiki import/export, editing an event that exists, guests, setting up accounts, AI agents, Mermaid diagrams and formulas (shown as their text).
- Tests: `./gradlew :core:test :app:testDebugUnitTest`. With `CALEY_TEST_URL=http://localhost:3000` (a `DEMO_MODE` server) core's live tests run too, and `LiveScreensTest` goes through every screen on Robolectric and leaves pictures in `app/build/screens`: look at them after changing a screen. Robolectric's web view shows nothing: `HtmlViewTest` (`:app:connectedDebugAndroidTest`, on a phone or emulator; the App workflow runs it) checks a mail's HTML and leaves pictures.
- `./gradlew :app:assembleRelease` signs with `android/keystore.properties` (`storeFile`, `password`, `keyAlias`), else unsigned; `.github/workflows/app.yml` makes the APK on every push that changes `android/`. The release workflow does not build it yet.

## Demo Mode

Set `DEMO_MODE=true` to start the backend without any external infrastructure. Use this to test the full UI end-to-end.

```bash
cd backend
DEMO_MODE=true APP_BASE_URL=http://localhost:3000 ENCRYPTION_KEY=demo-key cargo run
```

- Uses an isolated `./data/demo.db` (never touches the configured `DATABASE_PATH`).
- The login page's "Enter the demo" button signs in without credentials as the fixed demo user `demo@demo.example` (`POST /auth/login`, only registered in demo mode). The OIDC variables are not needed.
- Seed data is inserted with `INSERT OR IGNORE` on startup, so the DB survives restarts and edits persist. Account rows (IMAP/CalDAV credentials) are re-encrypted with the current `ENCRYPTION_KEY`.
- Pre-seeded: 3 calendars and a read-only Birthdays calendar, ~18 events (including recurring), task lists Work, Home, and Caley with 18 tasks (dated relative to the first start), 1 addressbook with 31 contacts, 2 email accounts (Work + Personal) with 23 inbox messages, including a phishing example.
- `DEMO_PUBLIC=true` as well: a demo for the internet, every visitor with a copy of their own for 48 hours (`demo/sandboxes.rs`, docs/demo.md).
- No outbound network calls, except Web Push to devices that registered: CalDAV/CardDAV writes, IMAP, SMTP, and autodiscovery stay local.
- SMTP compose returns 200 OK without sending. Flag changes, deletes, and moves update only the local DB.
- OIDC is not available in demo mode. WebAuthn/PGP work when the page origin is `APP_BASE_URL` or listed in `WEBAUTHN_EXTRA_ORIGINS`.

## Notes

- CI (`.github/workflows/ci.yml`) runs `cargo fmt --check`, `cargo test --locked`, `npm test`, and `npm run build` on every push and pull request.
- Keep the independent package structure unless explicitly asked to change it.
- Preserve existing encrypted-at-rest patterns when adding stored credentials or secrets.
- OpenPGP private-key material should remain client-side decrypted only.
- The app does not terminate TLS; production deployments should use a reverse proxy and set `APP_BASE_URL` to the public HTTPS origin.
