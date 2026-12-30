// The notices at the top of the pages (src/components/app-notices.html): background work of the server whose latest
// attempt failed (backend/src/notices.rs). Their words, and where an account is changed. Pure, exported to templates
// through src/sinter.helpers.ts.
import { m } from '@tiaforge-ui/sinter/messages';
import { dateFormat } from './date-format.ts';
import { localDateIso } from './format.ts';

/** GET /api/notices, a row. */
export interface Notice {
  kind: 'mail' | 'calendars' | 'contacts' | 'shared_files' | 'outgoing_mail';
  /** the account's or the storage's id; an unsent mail's */
  subject: string;
  name: string;
  reason: 'sign_in' | 'sign_in_expired' | 'signed_out' | 'unreachable' | 'not_allowed' | 'failed';
  item: string | null;
  detail: string;
  since: number;
  last_at: number;
}

/** What does not work, as a sentence. */
export function noticeWhat(n: Notice): string {
  const name = n.name || m.notice_unnamed();
  const item = n.item ?? '';
  switch (n.kind) {
    case 'mail': return item ? m.notice_mailFolder({ item, name }) : m.notice_mail({ name });
    case 'calendars': return item ? m.notice_calendar({ item, name }) : m.notice_calendars({ name });
    case 'contacts': return item ? m.notice_addressbook({ item, name }) : m.notice_contacts({ name });
    case 'shared_files': return m.notice_sharedFile({ item, name });
    case 'outgoing_mail': return item ? m.notice_unsentDraft({ name: n.name || m.mail_noSubject() }) : m.notice_unsent({ name: n.name || m.mail_noSubject() });
  }
}

/** Why, as a sentence; '' when only the error's own words say it. */
export function noticeWhy(n: Notice): string {
  switch (n.reason) {
    case 'sign_in': return m.notice_signIn();
    case 'sign_in_expired': return m.notice_signInExpired();
    case 'signed_out': return m.notice_signedOut();
    case 'unreachable': return m.notice_unreachable();
    case 'not_allowed': return m.notice_notAllowed();
    case 'failed': return '';
  }
}

/** When it was last tried: the time, with the day when that is not today (`now`). */
export function noticeTried(n: Notice, locale: string, now: Date): string {
  const at = new Date(n.last_at);
  const today = localDateIso(at) === localDateIso(now);
  const time = dateFormat(locale, { ...(today ? {} : { day: 'numeric', month: 'short' }), hour: '2-digit', minute: '2-digit' }).format(at);
  return m.notice_tried({ time });
}

/** Closing it deletes the only copy of a mail that was not sent. */
export function noticeHoldsMail(n: Notice): boolean {
  return n.kind === 'outgoing_mail' && !n.item;
}

/** Whether it can be tried again: not a mail that is in the drafts folder now. */
export function noticeRetries(n: Notice): boolean {
  return n.kind !== 'outgoing_mail' || !n.item;
}

/** The page that opens the dialog of the account or storage (`?edit=`), '' when changing it would not help. */
export function noticeFix(n: Notice): string {
  if (n.kind === 'outgoing_mail') return '';
  if (n.reason === 'signed_out' || (n.reason === 'failed' && n.kind !== 'shared_files')) return '';
  return n.kind === 'mail' ? '/mail/' : '/settings/';
}
