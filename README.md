# Caley

Caley is a self-hosted groupware web app: calendars, tasks, contacts, encrypted email and wikis in one place. It works with the CalDAV, CardDAV, IMAP/SMTP and JMAP servers you already have.

<p>
  <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/caley-calendar-dark.png"><img src="docs/screenshots/caley-calendar.png" alt="Caley calendar month view with events and tasks" width="49%"></picture>
  <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/caley-mail-dark.png"><img src="docs/screenshots/caley-mail.png" alt="Caley mail inbox with an invoice open and the task made from it" width="49%"></picture>
</p>
<p>
  <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/caley-tasks-dark.png"><img src="docs/screenshots/caley-tasks.png" alt="Caley task list with priorities, due dates, progress and subtasks" width="49%"></picture>
  <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/caley-wiki-dark.png"><img src="docs/screenshots/caley-wiki.png" alt="Caley wiki page with a table beside the page tree" width="49%"></picture>
</p>

[More screenshots](docs/screenshots/README.md)

## Features

- **Calendar:** CalDAV calendars with recurring and multi-day events, reminders, drag and drop, ICS import and search.
- **Tasks:** CalDAV task lists as a list or a board, with subtasks, repeats and priorities. They also show up in the calendar.
- **Invitations:** accept, decline or say maybe right in the mail; changes and cancellations update your calendar with one tap. Invite guests to your own events; Caley asks before it mails them.
- **Email:** several IMAP or JMAP accounts side by side, with mails grouped into conversations, search, virtual folders, formatted mails, templates, signatures and drafts, and undo for what you moved, deleted or just sent.
- **Encryption:** OpenPGP mail with keys kept in a synced vault that your passkey unlocks. [Post-quantum safe encryption](docs/security.md#post-quantum-safe-encryption) (ML-KEM-768 with X25519) for mail, the vault and encrypted wikis, once everyone's keys have it.
- **Mail safety:** warnings about phishing links, forged senders and risky attachments; remote images load only when you allow them.
- **Wiki:** your own and shared wikis, edited together live, with tables, diagrams, formulas, templates and full history. Pages can be made public, and wikis can be [encrypted](docs/security.md#encrypted-wikis) so that the server cannot read their pages.
- **Contacts:** CardDAV address books. A person's or company's page gathers your notes, tasks, events and mails with them.
- **Search:** one search over mails, events, tasks, contacts and wiki pages (Ctrl+K).
- **All connected:** make a task or a wiki page from a mail, write meeting notes from an event, and link pages to any of them.
- **File storages:** attach files from Seafile, Nextcloud or any WebDAV storage, and [send large files as links](docs/file-storage.md).
- **AI agents:** assistants such as Claude can [connect over MCP](docs/ai-agents.md) and read or add only what you allow. They never change, send or delete anything.
- **Android app:** new, and native: mail, calendar, tasks, wikis and contacts, also without a connection. [Get the app](docs/phone-app.md), or [help test it](docs/android-test.md) for Google Play
- **Notifications** for new mail, events and tasks while a page is open.
- **English and German**, light and dark.

## Try It

The demo needs no account and no other servers:

```bash
docker run --rm -p 3000:3000 \
  -e DEMO_MODE=true \
  -e APP_BASE_URL=http://localhost:3000 \
  -e ENCRYPTION_KEY=demo-key \
  ghcr.io/tiavision/caley:main
```

Open `http://localhost:3000` and choose "Enter the demo". [What the demo contains](docs/demo.md)

## Install

You need an OIDC provider for the sign-in (Pocket ID, Keycloak, Authelia, Authentik, …), a CalDAV/CardDAV server (RustiCal, Radicale, Nextcloud, Stalwart, …) and, for email, an IMAP/SMTP or JMAP account.

```bash
docker run -p 3000:3000 \
  -v caley-data:/data \
  -e APP_BASE_URL=https://calendar.example.com \
  -e ENCRYPTION_KEY=your-passphrase \
  -e OIDC_ISSUER=https://auth.example.com \
  -e OIDC_CLIENT_ID=caley \
  -e OIDC_CLIENT_SECRET=secret \
  ghcr.io/tiavision/caley:main
```

- Register `https://calendar.example.com/auth/oidc` as the redirect URI at the provider.
- Put Caley behind a reverse proxy with HTTPS. Encryption needs it, and a passkey that supports PRF.
- Servers on your own network must be listed in `ALLOW_PRIVATE_SERVERS`, for example `192.168.1.0/24,radicale`.

There is also a desktop app: it opens your server in a window of its own. Each [release](https://github.com/tiavision/caley/releases) has it for Windows.

## Documentation

- [Configuration](docs/configuration.md): all environment variables, and the sign-in
- [Deployment](docs/deployment.md): Docker Compose, backups, upgrading, reverse proxies
- [Security and data](docs/security.md): what is encrypted, and what the server can see
- [AI agents](docs/ai-agents.md): connecting one, and what it can reach
- [File storages](docs/file-storage.md): WebDAV, and files sent as links
- [Android app](docs/phone-app.md): installing it, and its sign-in
- [Development](docs/development.md): architecture, building and running from source

## License

[PolyForm Strict 1.0.0](LICENSE.md): free for noncommercial use.

The Docker image also holds `caley-d2`, built from [D2](https://github.com/d2lang/d2) (MPL 2.0) and [elk-go](https://github.com/d2lang/elk-go) (EPL 2.0), unchanged. Their licenses, and where their source code is, are in the image under `/licenses`.
