# Security and Data

- CalDAV, IMAP, JMAP, and file storage passwords and tokens, and the users' OIDC tokens, are encrypted at rest using AES-256-GCM with a key derived from `ENCRYPTION_KEY` via HKDF-SHA256.
- A CalDAV/CardDAV account's credentials are sent only to its own server; remote mail images and push endpoints are fetched only from public addresses.
- Sessions are stored in SQLite and expire after 7 days of inactivity.
- Users can delete their account from the settings page. This removes stored credentials, database-backed cached data, email metadata, contacts, calendar and task data, OpenPGP vault metadata, and flushes the current session.

## Mail Encryption

OpenPGP private keys are stored through the encrypted vault flow and should only be decrypted client-side, after WebAuthn unlock or with the recovery key the user printed. The server never sees that key; without it and without a passkey, nobody can open the vault.

Every encrypted mail also hides its subject. Remote images are loaded only from servers you allow, through Caley.

## Post-Quantum Safe Encryption

What is encrypted today can be recorded and opened later by whoever has a quantum computer then. Against that, Caley can encrypt with ML-KEM-768 and X25519 together (RFC 9980): mail keys, the vault that holds them, its recovery key, and the keys of encrypted wikis.

- **Mail** is post-quantum safe only when every key it goes to is; the lock in the compose dialog says whether it is. Keys made in Caley now have it. An older or imported key gets it with "Make post-quantum safe" in the settings and keeps its fingerprint; first, every device and the recovery key have to be post-quantum safe.
- **The vault:** a device from before is upgraded the next time it unlocks the vault. A recovery key from before has to be made anew.
- **Encrypted wikis:** each member has their own copy of the wiki's key, locked to their mail keys, so a wiki is only as safe as the keys of everyone in it.
- **Not covered:** signatures. They stay Ed25519, since post-quantum ones need a newer kind of key that most OpenPGP programs refuse.
- Older OpenPGP programs can still write to such a key; they use its ordinary half, and that mail is not post-quantum safe. If you also use your private key in another program, that may not open mail encrypted to the new part.

## Wikis

- A wiki page made public can be read by anyone with its link (`/s/<id>`), without signing in.
- Photos put into a wiki lose the place where they were taken. Files other than images and PDFs, videos among them, are stored exactly as they are, and are only ever downloaded.
- Ordinary wikis are not encrypted in the database; encrypted wikis are, with keys the server never has. An administrator who changes the app that is served could still read along once a wiki is unlocked, as with encrypted mail.
- People are added to a shared wiki by the email address of their sign-in, so the identity provider must send `email` with `email_verified: true`; without it nobody finds them (signing in is not affected). They must have signed in once since the upgrade.

### Encrypted Wikis

Their titles, texts, images and files can only be read by you and the people you add, once your passkey has unlocked the vault that also opens your encrypted mail. The server never has the keys. It still sees the wiki's name, how many pages and files there are, their size, who is in the wiki, who saved when, and who is editing which page.

Before someone is added, you confirm that their key is theirs; when someone is removed, the wiki gets a new key. Encrypted wikis have no public pages, export or AI agents. Keep a recovery key: without it or a passkey the pages cannot be opened again.

### Deleted Pages and Files

Every earlier version of a page can be restored. Deleted pages stay in the wiki's trash for 30 days. Images and files that no page uses any more, not even in an earlier version, are deleted after about a day.
