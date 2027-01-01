// What the toasts of the mail pages say and offer (<email-undo>): messages just moved, deleted or reported, which can be
// moved back, and a mail just sent, which the server holds for some seconds (backend/src/email/undo.rs, outgoing.rs).
// Pure, exported to templates through src/sinter.helpers.ts.
import { m } from '@tiaforge-ui/sinter/messages';
import { folderName, type ComposeDraft } from './mail.ts';
import { draftAgain, type DroppedDraft } from './mail-drafts.ts';

/** How long a sent mail can be taken back, in seconds: what mail.send asks the server to hold it for. */
export const HOLD_SECS = 10;

/** What was done with the messages; 'move' to `folder`. */
export type MoveKind = 'archive' | 'delete' | 'spam' | 'notSpam' | 'move';

/** `mail-moved`: a change of messages that can be undone. */
export interface MovedMail {
  undo: string;
  text: string;
}

/** POST /email/send-raw with `hold`: the mail is sent at `send_at`. */
export interface Held {
  id: string;
  send_at: number;
  message_id: string | null;
}

export interface OutgoingSentEvent { id: string }
export interface OutgoingFailedEvent { id: string; error: string }

/** `mail-held`: a mail being sent, with the draft it was and the files uploaded for its links, to open it again. */
export interface HeldMail extends Held {
  draft: ComposeDraft;
  uploaded: string[];
}

/** `mail-back`: a mail to be written on: taken back, or not sent (`error`: why); `send_at` 0: a draft that was never sent (draftAgain). */
export interface MailBack extends HeldMail {
  error: string;
}

export interface MailToast {
  id: string;
  /** undo: it can be undone; sending: too late for that, but not sent yet; done, failed: how it ended */
  state: 'undo' | 'sending' | 'done' | 'failed';
  text: string;
  held: HeldMail | null;
  /** the discarded draft its undo opens again */
  draft?: MailBack | null;
}

/** What a move, deletion or report did, for `mail-moved`; null when there is nothing to undo. */
export function movedMail(result: { undo: string | null; moved: number }, kind: MoveKind, folder = ''): MovedMail | null {
  const { undo, moved: n } = result;
  if (!undo) return null;
  const one = n === 1;
  const text = () => {
    switch (kind) {
      case 'archive': return one ? m.mail_movedArchive() : m.mail_movedArchiveMany({ n });
      case 'delete': return one ? m.mail_movedTrash() : m.mail_movedTrashMany({ n });
      case 'spam': return one ? m.mail_movedSpam() : m.mail_movedSpamMany({ n });
      case 'notSpam': return one ? m.mail_movedNotSpam() : m.mail_movedNotSpamMany({ n });
      case 'move': return one ? m.mail_movedTo({ folder: folderName(folder) }) : m.mail_movedToMany({ n, folder: folderName(folder) });
    }
  };
  return { undo, text: text() };
}

export function noToasts(): MailToast[] {
  return [];
}

/** Only the last move can be undone here. */
export function withMoved(toasts: MailToast[], moved: MovedMail): MailToast[] {
  return [...toasts.filter((t) => t.held || t.draft), { id: moved.undo, state: 'undo', text: moved.text, held: null }];
}

export function withHeld(toasts: MailToast[], held: HeldMail): MailToast[] {
  return [...toasts, { id: held.id, state: 'undo', text: m.mail_beingSent(), held }];
}

/** A draft was kept as its dialog closed. */
export function withKept(toasts: MailToast[], { message_id }: ComposeDraft): MailToast[] {
  const id = `kept ${message_id}`;
  return [...withoutToast(toasts, id), { id, state: 'done', text: m.mail_draftSaved(), held: null }];
}

/** A draft was discarded, or could not be (`draft` null). */
export function withDropped(toasts: MailToast[], { draft, undo, text }: DroppedDraft): MailToast[] {
  const again = draft && undo ? draftAgain(draft) : null;
  return [...toasts, { id: `dropped ${crypto.randomUUID()}`, state: again ? 'undo' : draft ? 'done' : 'failed', text, held: null, draft: again }];
}

export function withoutToast(toasts: MailToast[], id: string): MailToast[] {
  return toasts.filter((t) => t.id !== id);
}

/** The toast `id` says how it ended. */
export function toastEnds(toasts: MailToast[], id: string, state: 'done' | 'failed', text: string): MailToast[] {
  return toasts.map((t) => (t.id === id ? { ...t, state, text } : t));
}

/** A move was undone, all of it or but for the messages that could not be found again. */
export function toastUndone(toasts: MailToast[], id: string, result: { failed: unknown[] }): MailToast[] {
  const n = result.failed.length;
  return n ? toastEnds(toasts, id, 'failed', n === 1 ? m.mail_undoneNotOne() : m.mail_undoneNot({ n })) : toastEnds(toasts, id, 'done', m.mail_undone());
}

export function toastMs(t: MailToast): number {
  return { undo: HOLD_SECS * 1000, sending: 30_000, done: 4000, failed: 10_000 }[t.state];
}

/** The time of the toast `id` is over: it goes, but a held mail's still says that it is being sent. */
export function toastElapsed(toasts: MailToast[], id: string): MailToast[] {
  return toasts.flatMap((t): MailToast[] => {
    if (t.id !== id) return [t];
    return t.held && t.state === 'undo' ? [{ ...t, state: 'sending' }] : [];
  });
}

/** Which toast the key `z` undoes: the latest that can be. */
export function undoneByKey(toasts: MailToast[]): string {
  return toasts.findLast((t) => t.state === 'undo')?.id ?? '';
}

/** The held mail `id` the server could not send, to be written on. */
export function unsentMail(toasts: MailToast[], id: string, error: string): MailBack | null {
  const held = toasts.find((t) => t.id === id)?.held;
  return held ? { ...held, error: m.mail_unsent({ error }) } : null;
}

/**
 * The draft of a mail that is back in the compose dialog. One that was not sent is in the drafts folder by now, or will
 * be in a moment, under its Message-ID: with that the draft replaces it, and sending deletes it.
 */
export function draftBack(back: MailBack): ComposeDraft {
  return { ...back.draft, message_id: back.draft.message_id ?? (back.error ? back.message_id : null) };
}
