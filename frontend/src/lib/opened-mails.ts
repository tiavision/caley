// Which mails were opened last in this browser, for "Link to…" in a task's notes or an event's description (<note-link>):
// the mail one has just read is mostly the one to link to. Kept for all tabs (mail is often open in one of its own), and only
// where the mails are, no word of them: what they say comes from the server, which gives it to their owner alone.
import { mailMid } from './mail-tasks.ts';
import type { Message, MessageRef } from './MailTypes.ts';

const KEY = 'caley:opened-mails';
const KEPT = 8;

export interface OpenedMail extends MessageRef {
  /** its Message-ID without `<>`: finds it again when it was moved */
  mid: string;
}

/** The mails opened last, the latest first. */
export function openedMails(): OpenedMail[] {
  try {
    const kept: unknown = JSON.parse(localStorage.getItem(KEY) ?? '[]');
    return (Array.isArray(kept) ? kept : []).filter((m): m is OpenedMail =>
      typeof m?.account_id === 'string' && typeof m.mailbox === 'string' && typeof m.uid === 'number' && typeof m.mid === 'string' && !!m.mid);
  } catch { return []; }
}

/** Notes that `msg` was opened; a draft, or a mail without a Message-ID, which no link can lead to, is not. */
export function mailOpened(msg: Pick<Message, 'account_id' | 'mailbox' | 'uid' | 'message_id' | 'draft'>): void {
  const mid = mailMid(msg);
  if (!mid || msg.draft) return;
  const { account_id, mailbox, uid } = msg;
  try {
    localStorage.setItem(KEY, JSON.stringify([{ account_id, mailbox, uid, mid }, ...openedMails().filter((m) => m.mid !== mid)].slice(0, KEPT)));
  } catch { /* (no storage: the list is only a help) */ }
}
