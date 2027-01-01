# Demo Mode

Demo mode shows the full app without connecting to any external server (no CalDAV, no IMAP, no SMTP), with a realistic dataset. How to start it with Docker is in the [README](../README.md#try-it).

## What's Included

| Area | Data |
|---|---|
| Calendars | Work, Personal, Family — colour-coded — and a read-only Birthdays calendar |
| Events | ~18 seeds (recurring standups, appointments, vacation block, school events) expanding to 30+ occurrences |
| Task lists | Work (events and tasks), Home, and Caley (tasks only) |
| Tasks | 18 tasks dated relative to the first start: due today with a reminder, overdue, repeating (one in another time zone), with progress and subtasks, completed, and two made from mails |
| Wiki | 12 pages in a small tree (recipes, travel, work notes, applications with a status) with links, a table and checklists, and a shared wiki "Family" |
| Contacts | 31 people with emails, phone numbers, and organisations, and a company |
| Email — Work account | 16 inbox messages (invoices, PRs, alerts, meeting notes, an invitation to answer, and a phishing example to try the warnings on), Sent, Drafts, Archive, Trash, Junk |
| Email — Personal account | 8 inbox messages (bank statement, friend threads, newsletters), Sent, Drafts, Trash, Newsletters |
| File storage | "Cloud" with a few text files to attach; files sent as links are not kept, their links give a short text |

Messages have styled HTML bodies. Unread/read state, flags, delete, and move all work locally. Compose returns success without sending. Event, task, and contact changes are kept in the local database only.

## Run Locally

```bash
cd backend
DEMO_MODE=true APP_BASE_URL=http://localhost:3000 ENCRYPTION_KEY=demo-key cargo run
```

Open `http://localhost:3000`. Or start the Vite dev server alongside it for hot-reload:

```bash
cd frontend && npm install && npm run dev   # http://localhost:5173
```

## A Demo for Everyone

For a demo on the internet, set `DEMO_PUBLIC=true` as well. Everyone who enters it then gets a copy of the data of their own, so nobody sees what another visitor typed, and it is deleted after 48 hours or with "Delete account".

```yaml
services:
  caley-demo:
    image: ghcr.io/tiavision/caley:main
    restart: unless-stopped
    ports:
      - "127.0.0.1:3000:3000"
    environment:
      DEMO_MODE: "true"
      DEMO_PUBLIC: "true"
      APP_BASE_URL: https://demo.example.com
      ENCRYPTION_KEY: a-long-random-text
```

Put it behind a reverse proxy with HTTPS on a host of its own (`demo.example.com { reverse_proxy 127.0.0.1:3000 }` in Caddy), never on the address of a Caley you use, and without a sign-in in front. It needs no volume: a new container starts empty.

Visitors are strangers, so in a public demo no remote images are loaded, no notifications are sent, no wiki page can be made public, a visitor can send 50 MB in all, and there are at most 200 copies at once (the oldest one makes room once it is an hour old).

The Android app can use it: enter the demo's address and tap "Sign in", which needs no account.

## Notes

- Demo data lives in `./data/demo.db`, separate from the regular `caley.db`. Delete it to reset to the original seed data.
- Credential rows are re-encrypted on every startup, so you can freely change `ENCRYPTION_KEY` between runs.
- OIDC login is not available in demo mode. Passkeys and the OpenPGP vault work when you open the app at `APP_BASE_URL` (or an origin in `WEBAUTHN_EXTRA_ORIGINS`).
