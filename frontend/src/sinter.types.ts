// Types that `type="…"` on <sn-resource> and <sn-event> may name (`sinter check` runs in `vite build`).
// Re-export the app's existing types rather than redefining them.
export type { NotificationStatus } from './actions/notify.ts';
export type { ContactJson, AddressbookJson } from './types/calendar.ts';
export type { WantedContact, ContactSort } from './lib/contact-page.ts';
export type { ContactDraft } from './lib/contacts.ts';
export type { ShareItem } from './lib/share.ts';
// Re-export each type by name (sinter reads the exported names; a star re-export of types is not seen).

/** GET /api/auth/config (public): what the login page offers. */
export interface AuthConfig {
  oidc_enabled: boolean;
}

/** contact_updated on /api/events/stream: `contact` is missing when the server could not send it. */
export interface ContactUpdatedEvent {
  account_id: string;
  uid: string;
  addressbook_href: string;
  contact?: import('./types/calendar.ts').ContactJson | null;
}

/** contact_removed on /api/events/stream. */
export interface ContactRemovedEvent {
  account_id: string;
  uid: string;
  addressbook_href: string;
}

/** GET /api/tasks/reminders: when a task's notification is due (`fire_at`, epoch seconds). */
export interface TaskReminder {
  tag: string;
  summary: string;
  fire_at: number;
  due: import('./lib/tasks.ts').TaskTime | null;
  url: string;
}

// "Link to…" in notes (src/components/note-link.html).
export type { NotePage } from './lib/note-links.ts';

// The search over everything (find/index.html).
export type { FoundPages } from './lib/find.ts';

// Event components, search and calendar pages.
export type { MovingChip } from './lib/events.ts';
export type { EventJson, CalendarJson, CalDavAccountJson, SourceEmailJson, MessageEventGroupJson } from './types/calendar.ts';
export type { EventDraft } from './lib/events.ts';
export type { ThreadRef, ThreadResponse } from './lib/thread.ts';

// Settings page, import dialog and encryption tab (CalDavAccountJson is exported with the event types above).
export type { ImportDraft, ImportResult } from './lib/import.ts';
export type { ImportPreviewRow } from './actions/ics.ts';
export type { VaultView } from './lib/pgp/vault-steps.ts';
export type { StoredPublicKey, PublicKeyBody } from './lib/pgp/public-keys.ts';
export type { KeySignature, KeySignatures } from './lib/pgp/key-signatures.ts';
export type { KeyFacts, KeyCandidate, PendingKey } from './lib/pgp-keys.ts';

export type { AccountDraft } from './lib/settings.ts';

// Mail pages (mail/, mail/view/, src/components/mail-*.html).
export type {
  Account, Identity, Mailbox, VirtualFolder, Message, Attachment, MessageRef, MailView, UnreadCounts,
  MailboxEvent, AccountEvent, EmailUpdatedEvent, EmailRemovedEvent, SearchFilter, ComposeDraft, ComposeKeys,
  ContactAddresses, ImageOrigins, AccountForm, Autodiscovery, IdentityForm, FolderDraft, AccountUi,
  Reader, Selection, MailSearch, Drag,
} from './lib/mail.ts';
export type { ReaderBody } from './actions/mail.ts';
export type { ComposePicture } from './lib/mail-pictures.ts';
// What can be undone (src/lib/mail-undo.ts) and the events of a held mail.
export type { DroppedDraft, KeptDraft, Keeping } from './lib/mail-drafts.ts';
export type { MovedMail, HeldMail, MailBack, MailToast, OutgoingSentEvent, OutgoingFailedEvent } from './lib/mail-undo.ts';
// sinter-mail's tree (email.parse) and its options.
export type { Body, Element, ParseOptions, LinkInfo, FileRisk } from '@tiavision/sinter-mail';
// What the reader warns of: the sender (GET /api/email/message's `sender`), a risky attachment (src/lib/mail-checks.ts).
export type { SenderFacts } from './lib/MailTypes.ts';
export type { RiskyFile } from './lib/mail-checks.ts';
export type { ThreadNode as MailThreadNode } from './lib/mail.ts';

export type { Invitation, InvitationFile, GuestReply } from './lib/invitations.ts';

// Calendar page and thread dialog.
export type { DayEventsJson, MonthGridJson } from './types/calendar.ts';
export type { ThreadNode } from './lib/MailTypes.ts';
export type { MonthFit } from './components/month-fit.ts';
// Tasks on the calendar page (src/lib/calendar-tasks.ts).
export type { TaskJson, TaskDayJson, MovingTask, TaskTick } from './lib/calendar-tasks.ts';

/** event_removed on /api/events/stream. */
export interface EventRemovedEvent {
  account_id: string;
  uid: string;
  calendar_href: string;
}

// Tasks page (tasks/index.html, src/components/task-*.html).
export type { Task, TaskDraft, ListDraft } from './lib/tasks.ts';

// Wiki page (wiki/, src/components/wiki-*.html).
export type { WikiNote, WikiNoted, WikiNotePlace, WikiFinds } from './lib/wiki-links.ts';
export type { WikiNode, WikiSaved, WikiImport, WikiMove, WikiMoved, WikiDraft, WikiSpace, WikiRole, WikiOutcome, WikiSharing, WikiTask, WikiTick, WikiTicked, WikiTrashed, WikiCard, WikiDid, WikiStage, WikiLock, WikiShown, WikiChange, WikiPeopleWork, KeyAsk } from './lib/wiki.ts';
export type { LiveCursor, LiveState } from '@tiavision/hazel-cms-live';
import type { Root } from '@tiaforge-ui/sinter-markdown';
export type { Root } from '@tiaforge-ui/sinter-markdown';

/** A page and its current revision: whose history to show. `shown`, `against`: opened at that version, compared with that one. */
export interface WikiVersion {
  id: string;
  rev: number;
  shown?: number;
  against?: number;
}

/** A page made public, as anyone reads it (GET /wiki-api/api/v1/pages/{id}?md=tree; hazel-cms's spec has the signed-in API only): what the
 *  page shows and no more (backend/src/wiki/visitors.rs). */
export interface WikiPublicPage {
  id: string;
  published_at: string;
  data: { title: string };
  md?: { body?: Root | null };
}

/** A file of the user's wiki (POST /wiki-api/admin/api/media). */
export interface WikiFile {
  id: string;
  filename: string;
  mime_type: string;
  alt: string;
  url: string;
}

// AI agents (connect/, settings/, src/components/agent-access.html).
export type { AgentAccess, AgentConnection, AgentDid, AgentReach, AgentWikiLevel } from './lib/agents.ts';

// File storages and links (settings/, src/components/storage-files.html, file-link.html, file-upload.html, email-compose.html).
export type { FileStorage, StorageDraft, StorageEntry, SharedFile, LinkDraft } from './lib/storage.ts';
