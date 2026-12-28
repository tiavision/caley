// A contact's page (src/components/contact-page.html): what Caley has of a person besides their card. Their notes are
// the wiki pages that link to them (src/lib/wiki-links.ts), their follow-ups the tasks whose URL does. Pure helpers.
import { m } from '@tiaforge-ui/sinter/messages';
import type { AddressbookJson, CalendarJson, ContactJson, EventJson } from '../types/calendar.ts';
import { newDraft, type ContactDraft } from './contacts.ts';
import { eventDateLong, shiftIso } from './events.ts';
import type { Message } from './MailTypes.ts';
import { senderName } from './mailUtils.ts';
import { newTaskDraft, type TaskDraft } from './tasks.ts';
import { wikiContactUrl } from './wiki-links.ts';

/** Someone to show, or to add: a mail's sender. */
export interface WantedContact {
  email: string;
  name: string;
}

const lower = (s: string) => s.trim().toLowerCase();

/** The contact's email addresses, each once. */
export function contactEmails(c: Pick<ContactJson, 'emails'> | null | undefined): string[] {
  return [...new Set((c?.emails ?? []).map((e) => lower(e.value)).filter((e) => e.includes('@')))].slice(0, 20);
}

/** The contact with this address. */
export function contactOfEmail(contacts: readonly ContactJson[], email: string): ContactJson | undefined {
  return contacts.find((c) => c.emails.some((e) => lower(e.value) === lower(email)));
}

/** The form for someone who is no contact yet. */
export function wantedDraft(who: WantedContact, addressbooks: readonly AddressbookJson[]): ContactDraft {
  const name = lower(who.name) === lower(who.email) ? '' : who.name;
  return { ...newDraft(addressbooks), fn_name: name, emails: [{ value: who.email, type_label: 'other' }] };
}

/** What the reader offers for a mail's sender: to show the contact or to add one; null for the user's own mail and for
 *  a From that names no single address. */
export function senderContact(msg: Pick<Message, 'from' | 'from_address' | 'sender'>, sent: boolean): WantedContact & { known: boolean } | null {
  if (sent || !msg.from_address || msg.sender?.known === 'self') return null;
  const name = senderName(msg.from);
  return { email: msg.from_address, name: name.includes('@') ? '' : name, known: msg.sender?.known === 'contact' };
}

/** The UID of the contact a task's URL leads to; '' for any other. */
export function taskContact(t: { url?: string | null }): string {
  const uid = /^https?:\/\/[^/?#]+(?:\/[a-z-]+)?\/contacts\/\?uid=([^&#]+)$/i.exec(t.url ?? '')?.[1];
  try {
    return uid ? decodeURIComponent(uid) : '';
  } catch {
    return '';
  }
}

/** The tasks about the contact. */
export function tasksOfContact<T extends { url?: string | null }>(tasks: readonly T[] | null | undefined, c: { uid: string }): T[] {
  return (tasks ?? []).filter((t) => taskContact(t) === c.uid);
}

/** A task to get back to the contact, due tomorrow, in the task list used last. */
export function contactTaskDraft(c: ContactJson, lists: readonly CalendarJson[], today: string, last: string, origin: string): TaskDraft {
  return {
    ...newTaskDraft(null, lists, today, last),
    summary: m.contacts_followUpTitle({ name: c.fn_name || m.contacts_unnamed() }),
    dueDate: shiftIso(today, 1), url: `${origin}${wikiContactUrl(c)}`,
  };
}

/** When an event is: its day, and its time. */
export function contactEventWhen(ev: EventJson, locale: string): string {
  const day = eventDateLong(ev.start_date, locale);
  return ev.is_all_day ? day : `${day}, ${ev.time_range.replace('-', '–')}`;
}

/** Whether the mail came from the contact (else it went to them, or to both). */
export function isFrom(msg: Pick<Message, 'from'>, c: ContactJson): boolean {
  const from = lower(msg.from ?? '');
  return contactEmails(c).some((e) => from === e || from.endsWith(`<${e}>`));
}

/** Whether Escape leaves the contact's page: not from a field, nor while a dialog or menu is open, which it closes. */
export function leavesContact(e: KeyboardEvent): boolean {
  if (e.key !== 'Escape' || e.defaultPrevented) return false;
  const at = e.target as HTMLElement | null;
  return !!at && !at.closest('input, textarea, select') && !at.ownerDocument.querySelector('dialog[open], :popover-open');
}
