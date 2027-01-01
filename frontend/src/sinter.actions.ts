// sinter local actions: imperative work pages run with `data-sn-call="ns.fn(args)"` or
// `<sn-resource call="ns.fn(args)">`. One namespace per concern, each in its own module under src/actions/.
// Functions receive the arguments, then sinter's CallContext; they return data and never touch the DOM
// or sinter state (`data-sn-then` puts the result where it belongs).
export * as notify from './actions/notify.ts';
export * as share from './actions/share.ts';
export * as maps from './actions/maps.ts';
// Settings: ICS import dialog (src/components/import-dialog.html) and the OpenPGP vault (src/components/pgp-settings.html).
export * as ics from './actions/ics.ts';
export * as pgpVault from './actions/pgp-vault.ts';
export * as pgpKeys from './actions/pgp-keys.ts';
// The wiki page: its writes, and what goes in at the editor's cursor.
export * as wiki from './actions/wiki.ts';
// a wiki page made from a mail or an event
export * as wikiNote from './actions/wiki-note.ts';
// "Link to…" in a task's notes and an event's description
export * as notes from './actions/notes.ts';
// texts for mails, kept in the wiki
export * as mailTemplates from './actions/mail-templates.ts';
// the search over everything (find/), in the wikis
export * as find from './actions/find.ts';
// Contacts page: closing a contact, a mail's sender to show or add.
export * as contacts from './actions/contacts.ts';
// Mail pages: reading (MIME, OpenPGP), compose and send, bulk actions.
export * as mail from './actions/mail.ts';
// An invitation in the open mail: read, answered, a cancelled event removed.
export * as invite from './actions/invitations.ts';
// Files on the user's storages (WebDAV) and those sent as links.
export * as files from './actions/files.ts';
