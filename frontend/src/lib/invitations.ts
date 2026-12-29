// Invitations in mail (src/components/email-invitation.html; the server's side: backend/src/calendar/invitations.rs).
// Pure: which file of a mail is read, what the card says and what it offers.
import { m } from '@tiaforge-ui/sinter/messages';
import type { CalendarJson, EventJson, PartStat } from '../types/calendar.ts';
import type { Identity, Message, MessageRef } from './mail.ts';
import { bodyOf, messageKey, shownAttachments } from './mail.ts';
import { isIcsAttachment } from './mailUtils.ts';
import { attendeeLabel, newEventDraft } from './events.ts';

type RequestError = { body?: { error?: string } | null };

export type InvitationAnswer = 'ACCEPTED' | 'TENTATIVE' | 'DECLINED';

/** POST /api/invitation. */
export interface Invitation {
  kind: 'request' | 'cancel';
  event: EventJson;
  one_occurrence: boolean;
  organizer: { name: string; email: string };
  invited: { name: string; email: string } | null;
  answer: PartStat | null;
  standing: 'new' | 'newer' | 'same' | 'older' | 'foreign';
  account_id: string | null;
  calendar_href: string | null;
  clashes: EventJson[];
}

/** An invitation as it was read from a message (`key`: messageKey()). */
export interface MailInvitation extends Invitation {
  key: string;
}

/** The calendar file of a message, and the message. */
export interface InvitationFile extends MessageRef {
  filename: string;
}

interface FileBody { key: string; encrypted: boolean; files: { filename: string; content_type: string }[] }

/** The message's calendar file, if it has one: an attachment, or, once decrypted, one from inside an encrypted mail. */
export function invitationFile(msg: Message | null, body: FileBody | null): InvitationFile | null {
  if (!msg) return null;
  const read = bodyOf(body, msg);
  const encrypted = msg.is_encrypted || !!read?.encrypted;
  const files = [...shownAttachments(msg, encrypted), ...(encrypted && read ? read.files : [])];
  const file = files.find((f) => isIcsAttachment({ size: 0, content_id: null, ...f }));
  return file ? { account_id: msg.account_id, mailbox: msg.mailbox, uid: msg.uid, filename: file.filename } : null;
}

/** The invitation the reader shows on `msg`: its own, and not one the user sent themselves. */
export function invitationOf(inv: MailInvitation | null, msg: Message, identities: readonly Pick<Identity, 'email'>[]): MailInvitation | null {
  if (!inv || inv.key !== messageKey(msg)) return null;
  const organizer = inv.organizer.email.toLowerCase();
  return identities.some((i) => i.email.toLowerCase() === organizer) ? null : inv;
}

const organizerName = (inv: Invitation) => inv.organizer.name || inv.organizer.email;

/** "Ann invites you", "Ann changed this event", "Ann cancelled this event". */
export function invitationTitle(inv: Invitation): string {
  const who = organizerName(inv);
  if (inv.kind === 'cancel') return inv.one_occurrence ? m.invite_cancelledOne({ who }) : m.invite_cancelled({ who });
  return inv.standing === 'newer' ? m.invite_changed({ who }) : m.invite_invites({ who });
}

/** Whether the card offers the three answers. */
export function canAnswer(inv: Invitation): boolean {
  return inv.kind === 'request' && !!inv.invited && inv.standing !== 'older' && inv.standing !== 'foreign';
}

/** Whether a cancelled event is still in the calendar, to be removed. */
export function canRemove(inv: Invitation): boolean {
  return inv.kind === 'cancel' && (inv.standing === 'newer' || inv.standing === 'same');
}

/** Whether the event the user accepted has been taken out of the calendar since: it can be put there again. */
function wasRemoved(inv: Invitation): boolean {
  return inv.standing === 'new' && (inv.answer === 'ACCEPTED' || inv.answer === 'TENTATIVE');
}

/** Whether this is the answer given, which there is no need to give again. */
export function isAnswer(inv: Invitation, answer: InvitationAnswer): boolean {
  return inv.answer === answer && !wasRemoved(inv);
}

/** What stands instead of (or, once answered, above) the buttons; '' for nothing. */
export function invitationState(inv: Invitation): string {
  if (inv.standing === 'foreign') return m.invite_foreign();
  if (inv.standing === 'older') return m.invite_older();
  if (inv.kind === 'cancel') return inv.standing === 'new' ? m.invite_notInCalendar() : '';
  if (!inv.invited) return m.invite_notInvited();
  if (wasRemoved(inv)) return m.invite_gone({ who: organizerName(inv) });
  switch (inv.answer) {
    case 'ACCEPTED': return m.invite_accepted({ who: organizerName(inv) });
    case 'TENTATIVE': return m.invite_tentative({ who: organizerName(inv) });
    case 'DECLINED': return m.invite_declined({ who: organizerName(inv) });
    default: return '';
  }
}

/** Before an answer goes out: where it goes, when that is not the mail's sender (anyone can write an invitation), and
 *  that it is not encrypted although the mail was. */
export function invitationWarnings(inv: Invitation, msg: Pick<Message, 'from_address'>, encrypted: boolean): string[] {
  if (!canAnswer(inv)) return [];
  const warnings: string[] = [];
  if (inv.organizer.email.toLowerCase() !== (msg.from_address ?? '').toLowerCase()) {
    warnings.push(m.invite_otherOrganizer({ address: inv.organizer.email }));
  }
  if (encrypted) warnings.push(m.invite_unencrypted());
  return warnings;
}

/** The other guests, a few by name: "Ben Carter, Carla +3". */
export function invitationGuests(inv: Invitation): string {
  const not = [inv.organizer.email, inv.invited?.email ?? ''].map((a) => a.toLowerCase());
  const others = inv.event.attendees.filter((a) => !not.includes(a.email.toLowerCase())).map((a) => a.cn || attendeeLabel(a));
  return others.slice(0, 4).join(', ') + (others.length > 4 ? ` +${others.length - 4}` : '');
}

/** "Team Lunch (12:00–13:00)": what else is in the calendar then. */
export function invitationClashes(inv: Invitation): string {
  return inv.clashes.map((e) => `${e.summary || m.cal_importUntitledEvent()} (${e.time_range.replace('-', '–')})`).join(', ');
}

/** The calendar an accepted event goes to at first (a calendarKey): the remembered one, as for a new event, else one
 *  nobody else reads. */
export function invitationCalendar(calendars: readonly CalendarJson[], defaultCal: string): string {
  const own = [...calendars.filter((c) => !c.shared), ...calendars.filter((c) => c.shared)];
  return newEventDraft(own, '', defaultCal).cal;
}

/** Whether to ask which calendar: only for an event that none has yet. */
export function asksCalendar(inv: Invitation): boolean {
  return canAnswer(inv) && inv.standing === 'new';
}

/** The three answers, in the order of the buttons. */
export function invitationAnswers(): { answer: InvitationAnswer; label: string }[] {
  return [
    { answer: 'ACCEPTED', label: m.invite_accept() },
    { answer: 'TENTATIVE', label: m.invite_maybe() },
    { answer: 'DECLINED', label: m.invite_decline() },
  ];
}

export function invitationError(error: RequestError, inv: Invitation): string {
  switch (error.body?.error) {
    case 'not_told': return m.invite_notTold({ who: organizerName(inv) });
    case 'no_calendar': return m.invite_noCalendar();
    case 'read_only': return m.invite_readOnly();
    case 'outdated': return m.invite_older();
    case 'foreign': return m.invite_foreign();
    case 'not_invited': return m.invite_notInvited();
    default: return m.invite_failed();
  }
}
