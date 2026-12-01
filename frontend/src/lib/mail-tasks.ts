// Tasks made from a mail (src/components/email-reader.html, mail/index.html): the task's URL is a link to the mail,
// `{origin}/mail/?mid=<Message-ID>` (the iCalendar URL property, which other task apps show as a link), and the mail
// page opens `?mid=` by asking the server where that message is (GET /api/email/locate). Pure helpers, exported to
// templates through src/sinter.helpers.ts.
import { m } from '@tiaforge-ui/sinter/messages';
import type { CalendarJson } from '../types/calendar.ts';
import { listByKey, listKey, type TaskDraft } from './tasks.ts';

/** A message's Message-ID without `<>`, as a mail link names it; '' for none. */
export function mailMid(msg: { message_id: string | null } | null | undefined): string {
  const id = (msg?.message_id ?? '').trim();
  return id.replace(/^<|>$/g, '').trim();
}

/** The link to a mail by its Message-ID (`origin`: this page's, `pageOrigin()`). */
export function mailLink(origin: string, mid: string): string {
  return `${origin.replace(/\/+$/, '')}/mail/?mid=${encodeURIComponent(mid)}`;
}

/** This page's origin (`https://caley.example`), for links that leave the app (a task's URL). */
export function pageOrigin(): string {
  return globalThis.location?.origin ?? '';
}

/** Why "Make a task" is off for this message: no Message-ID to link to, or no task list; null when it is on. */
export function makeTaskBlocked(msg: { message_id: string | null }, lists: readonly CalendarJson[]): string | null {
  if (!mailMid(msg)) return m.mail_makeTaskNoMessageId();
  if (!lists.length) return m.mail_makeTaskNoLists();
  return null;
}

/** What the mail says of itself, for the task's draft. */
export interface MailFacts {
  /** the subject shown (an encrypted mail's protected one); '' for none */
  subject: string;
  /** the sender as shown ("Name <address>") */
  from: string;
  /** the date as shown */
  date: string;
  /** the mail was encrypted (its subject and sender were protected): the form says the task is not */
  encrypted?: boolean;
}

/**
 * The draft of a task made from a mail: its subject as the title ("(no subject)" without one), a short header as the
 * notes, the link to the mail as its URL, into `last` (the list the last task from a mail went to) while it is
 * shown, else the first list.
 */
export function mailTaskDraft(msg: { message_id: string | null }, facts: MailFacts, lists: readonly CalendarJson[], last: string,
  origin: string): TaskDraft {
  const cal = listByKey(lists, last) ?? lists[0];
  const subject = facts.subject.trim() || m.mail_noSubject();
  return {
    key: null, uid: '', account_id: cal?.account_id ?? '', href: null, rrule: null, orig: null, readOnly: false, listName: '',
    url: mailLink(origin, mailMid(msg)),
    summary: subject,
    description: m.mail_taskDescription({ from: facts.from, date: facts.date, subject }),
    list: cal ? listKey(cal) : '',
    dueDate: '', dueTime: '', startDate: '', startTime: '', priority: '0', percent: 0, tags: '', repeat: 'none', parent: '',
    ...(facts.encrypted ? { fromEncrypted: true } : {}),
  };
}

/** The tasks made from this mail, among `tasks` (GET /api/tasks?mid=; the reader may still show the previous mail). */
export function tasksOfMail<T extends { mail_mid: string | null }>(tasks: readonly T[] | null | undefined,
  msg: { message_id: string | null } | null): T[] {
  const mid = mailMid(msg);
  return mid ? (tasks ?? []).filter((t) => t.mail_mid === mid) : [];
}

/** Where a located message opens on the mail page (its mailbox, the message open), in place of `?mid=`. */
export function locatedHref(at: { account_id: string; mailbox: string; uid: number }): string {
  const p = new URLSearchParams({ account_id: at.account_id, mailbox: at.mailbox, uid: String(at.uid) });
  return `?${p}`;
}
