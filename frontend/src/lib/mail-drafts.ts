// The draft being written keeps itself (<email-compose>): what is worth keeping and when, why one cannot be kept, and what
// became of a save (mail.keepDraft). Pure, exported to templates through src/sinter.helpers.ts.
import { m } from '@tiaforge-ui/sinter/messages';
import type { ComposeDraft } from './mail.ts';
import type { Identity } from './MailTypes.ts';
import type { MailBack } from './mail-undo.ts';
import { picturesIn } from './mail-pictures.ts';

/** What mail.keepDraft answers: the draft it was given, and why it could not be kept ('' it was). */
export interface KeptDraft {
  draft: ComposeDraft;
  error: string;
  /** the sender's account has no drafts folder: trying again is no use */
  noFolder: boolean;
}

/** `draft-dropped`: a draft that is neither open nor kept any more; `undo`: it can be opened again as it was. */
export interface DroppedDraft {
  /** null: it could not be deleted */
  draft: ComposeDraft | null;
  undo: boolean;
  text: string;
}

const SMALL = 1024 * 1024;

/** How long after the first change it is kept, in ms: later when it is large (the whole mail goes up each time) or the last try failed. */
export function keepAfter(draft: ComposeDraft, failed: boolean): number {
  const size = [...draft.files, ...picturesIn(draft).map((p) => p.file)].reduce((n, f) => n + f.size, 0) + (draft.originalHtml?.length ?? 0);
  return failed || size > SMALL ? 60_000 : 10_000;
}

/** Whether there is anything to keep: a new mail nothing was written in is not, one that was kept before always. */
export function worthKeeping(draft: ComposeDraft): boolean {
  return !!draft.message_id || draft.files.length > 0 || draft.pictures.length > 0 || draft.originalText !== null
    || [draft.to, draft.cc, draft.bcc, draft.subject, draft.body].some((s) => s.trim() !== '');
}

/**
 * Why the draft cannot be kept, said when the user closes it; '' it can. `busy`: a file is on its way into it; `noFolder`: the
 * identity whose account turned out to have no drafts folder. An encrypted draft, and one with decrypted text, never
 * is: the server would keep it in clear.
 */
export function keepRefused(draft: ComposeDraft, identities: Identity[], busy: boolean, noFolder: string): string {
  if (draft.encrypt || draft.decrypted) return m.mail_leaveEncrypted();
  if (busy) return m.mail_leaveBusy();
  if (!identities.some((i) => i.identity_id === draft.identity_id)) return m.mail_leaveDraft();
  return noFolder === draft.identity_id ? m.mail_leaveNoFolder() : '';
}

/** A Message-ID (bare) for a draft from this identity, in its address's domain. */
function newDraftId(draft: ComposeDraft, identities: Identity[]): string {
  const email = identities.find((i) => i.identity_id === draft.identity_id)?.email ?? '';
  let domain = '';
  try { domain = new URL(`http://${email.slice(email.lastIndexOf('@') + 1).trim()}`).hostname; } catch { /* no domain */ }
  return `${crypto.randomUUID()}@${/^[\w.-]+$/.test(domain) ? domain : 'caley.local'}`;
}

/** The draft as it is kept: with a Message-ID, given before the first save, so that later ones replace it. */
export function withDraftId(draft: ComposeDraft | null, identities: Identity[]): ComposeDraft | null {
  return !draft || draft.message_id ? draft : { ...draft, message_id: newDraftId(draft, identities) };
}

/** How the keeping of drafts stands, for the draft in the dialog and those closed while they were being saved. */
export interface Keeping {
  /** the dialog is open */
  opened: boolean;
  /** how many saves are under way */
  saving: number;
  /** the Message-ID the last one was for */
  last: string | null;
  /** the open draft was kept, or the last try failed */
  state: '' | 'saved' | 'failed';
  /** the user asked for the save under way: why it failed is said, also when trying again is no use */
  asked: boolean;
  /** the identity whose account has no drafts folder */
  noFolder: string;
  /** the Message-IDs given here: of these drafts there was no copy before */
  ours: string[];
  /** the dialog is closing since the mail was sent, or the draft discarded */
  sent: boolean;
  dropped: boolean;
  /** the draft discarded last */
  gone: string | null;
  /** what is to be done once the dialog has closed: keep the draft, delete its copy, say that it was not kept */
  next: '' | 'keep' | 'drop' | 'lost';
  /** the files uploaded for its links go: nothing links to them any more */
  withdraw: boolean;
}

export function noKeeping(): Keeping {
  return { opened: false, saving: 0, last: null, state: '', asked: false, noFolder: '', ours: [], sent: false, dropped: false, gone: null, next: '', withdraw: false };
}

/** A save of the draft starts; `before`: the draft as it was, without a Message-ID the first time. */
export function keepStarts(keep: Keeping, before: ComposeDraft | null, draft: ComposeDraft | null): Keeping {
  const last = draft?.message_id ?? null;
  return { ...keep, saving: keep.saving + 1, last, gone: null, ours: last && !before?.message_id ? [...keep.ours, last] : keep.ours };
}

/** A save ended. That of the draft that is open makes its `state`; what became of one closed meanwhile is keptLate()'s. */
export function keepEnds(keep: Keeping, kept: KeptDraft, open: ComposeDraft | null): Keeping {
  const here = isOpen(keep, kept, open);
  return {
    ...keep, saving: keep.saving - 1, asked: false,
    noFolder: kept.noFolder ? kept.draft.identity_id : keep.noFolder === kept.draft.identity_id ? '' : keep.noFolder,
    state: here ? (kept.error ? 'failed' : 'saved') : keep.state,
  };
}

const isOpen = (keep: Keeping, kept: KeptDraft, open: ComposeDraft | null) => keep.opened && !!open && open.message_id === kept.draft.message_id;

/** What the dialog says after a save (`keep` as it was before it ended): `said`, what it says now, but for a failure, or a failure that is over. */
export function keepSays(keep: Keeping, kept: KeptDraft, open: ComposeDraft | null, said: string): string {
  if (!isOpen(keep, kept, open)) return said;
  // (an account without a drafts folder is not worth a warning in every mail: closing the dialog says it)
  if (kept.error) return keep.asked || !kept.noFolder ? kept.error : said;
  return keep.state === 'failed' ? '' : said;
}

/** Whether the save that ended was one of a draft closed meanwhile, neither discarded nor being saved again: it is said then. */
export function keptLate(keep: Keeping, kept: KeptDraft, open: ComposeDraft | null): boolean {
  const id = kept.draft.message_id;
  return !isOpen(keep, kept, open) && id !== keep.gone && !(keep.saving > 0 && keep.last === id);
}

/** Why the dialog stays open: what was written (`edited`, null: nothing unsaved) cannot be kept (keepRefused); '' it may close. */
export function closeRefused(edited: ComposeDraft | null, identities: Identity[], busy: boolean, keep: Keeping): string {
  return edited && worthKeeping(edited) ? keepRefused(edited, identities, busy, keep.noFolder) : '';
}

/** As closeRefused(), for a navigation: one that leaves the page is refused while anything is unsaved, Back closing the dialog is not. */
export function leavingRefused(event: unknown, edited: ComposeDraft | null, identities: Identity[], busy: boolean, keep: Keeping): string {
  if (!keep.opened || !edited || !worthKeeping(edited)) return '';
  return closeRefused(edited, identities, busy, keep) || (leavesPage(event) ? m.mail_leaveDraft() : '');
}

/** The dialog closes, `edited` the draft when something in it is unsaved: what is `next`. */
export function keepCloses(keep: Keeping, edited: ComposeDraft | null, draft: ComposeDraft | null, identities: Identity[], busy: boolean, uploaded: string[]): Keeping {
  const { sent, dropped } = keep;
  const unsaved = !!edited && worthKeeping(edited), why = closeRefused(edited, identities, busy, keep);
  const there = !!draft && (unsaved || !!draft.message_id);
  const next = sent || !there ? '' : dropped ? 'drop' : !unsaved ? '' : why ? 'lost' : 'keep';
  return {
    ...keep, opened: false, state: '', sent: false, dropped: false, next,
    gone: dropped ? draft?.message_id ?? null : keep.gone,
    withdraw: uploaded.length > 0 && !sent && next !== 'keep' && (dropped || !draft?.message_id),
  };
}

/** Whether the draft's copy is one this dialog made, and not a saved draft the user opened: encrypting it deletes that copy. */
export function keptHere(keep: Keeping, draft: ComposeDraft): boolean {
  return !!draft.message_id && keep.ours.includes(draft.message_id);
}

/** A mail that comes back (`mail-back`) while another draft is open waits until that is closed; one that was not sent is in the drafts folder. */
export function waitsToReturn(back: MailBack): boolean {
  return !(back.error && back.send_at);
}

/** A draft to open again, as `mail-back` takes it: not a mail the server holds (`send_at` 0). */
export function draftAgain(draft: ComposeDraft, error = ''): MailBack {
  return { id: `draft ${draft.message_id ?? crypto.randomUUID()}`, send_at: 0, message_id: draft.message_id, draft, uploaded: [], error };
}

/** A navigation that leaves the page, not one within it (Back closing the dialog). */
function leavesPage(event: unknown): boolean {
  const { to } = event as { to?: string | URL };
  return !to || new URL(to, location.href).pathname !== location.pathname;
}

/** A `change` of a field one types in: its `input` events told of every change, and this comes only when the field is left. */
export function isTyped(event: Event): boolean {
  const el = event.target;
  return el instanceof HTMLTextAreaElement || (el instanceof HTMLInputElement && ['text', 'search', 'email'].includes(el.type));
}
