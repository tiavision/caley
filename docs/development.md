# Development

## Architecture

- **`backend/`** — Rust 2024 Axum server. Handles auth, CalDAV/CardDAV/IMAP/SMTP/JMAP clients, SQLite persistence, encryption, sync tasks, Web Push, WebAuthn/OpenPGP endpoints, SSE, and static frontend serving. The JSON API is described by OpenAPI (`frontend/openapi.json`, generated).
- **`frontend/`** — Vite static multi-page app: HTML pages compiled by sinter (`@tiaforge-ui/sinter`), temper CSS (`@tiaforge-ui/temper`), Sass, TypeScript, and sinter's messages (an inlang project) for i18n.
- **`native/`** — Tauri 2 desktop app shell (Linux, Windows): a server picker that opens a Caley server's own pages in the app's webview.
- **`android/`** — the native Android app (Kotlin, Jetpack Compose).

There is no root-level package manager or workspace. Run backend, frontend, and app commands from their own directories.

## Requirements

- Rust toolchain with edition 2024 support.
- Node.js and npm.
- An OIDC provider for sign-in (not needed for the [demo](demo.md)).

## Local Development

Start the backend, with your OIDC provider (or `DEMO_MODE=true` instead of the three OIDC variables, see [Demo Mode](demo.md)):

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

## Running the Built App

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

## Building the Docker Image

```bash
docker build -t caley .
```

Podman works with the same build and run flags.

## Desktop App

`native/` is a Tauri 2 shell around a Caley server: sign-in, session, and data stay on the server. In `native/`, `npm install` and `npm run dev` start it; `npm run build` builds it. Linux builds also need WebKitGTK 4.1.
