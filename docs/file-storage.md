# File Storages and Files Sent as Links

A user connects a storage by WebDAV in the settings. Files can be attached to mails from it, and large files sent as links instead.

## Links

A file sent as a link is on the storage its sender connected by WebDAV, in the folder chosen there. Its link, `/f/<id>` on `APP_BASE_URL`, needs no sign-in: whoever has it can download the file until it expires (30 days, or the date chosen), is withdrawn in the settings, or the storage is disconnected; with a password, only who knows that too. The file is then deleted from the storage. The page names the file, its size and the date, nothing about the sender or the storage, and files are only ever downloaded, never shown.

Behind a proxy with a sign-in of its own, let `/f/*` through, and nothing else for this; a proxy that limits or buffers uploads needs a change too. Both are in [Deployment](deployment.md#reverse-proxy).

## What the Storage Needs

WebDAV with a username and a password. For Seafile, its WebDAV extension must be switched on; with single sign-on or two-factor authentication it has a WebDAV password of its own in the profile, and encrypted libraries are not reachable by WebDAV. That password opens everything the user has there, so a user of its own for Caley is the safer choice.
