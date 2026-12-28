// A contact's page (src/components/contact-page.html): what Caley has of a person besides their card. Their notes are
// the wiki pages that link to them (src/lib/wiki-links.ts), their follow-ups the tasks whose URL does. Pure helpers.
import { m } from '@tiaforge-ui/sinter/messages';
import type { AddressbookJson, CalendarJson, ContactJson, EventJson } from '../types/calendar.ts';
import { contactAddressbookKey, entryDraft, newDraft, type ContactDraft } from './contacts.ts';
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

// ── Companies ─────────────────────────────────────────────────────────────────────────────────────────────────────────
// A company is a contact marked as one (`company`). Nothing else ties its people to it but their organization, which
// is its name: so they sync as they are, and other apps show the same.

const orgKey = (name: string) => lower(name).replace(/\s+/g, ' ');

const orgNames = (company: Pick<ContactJson, 'fn_name' | 'org'>) => [company.fn_name, company.org].map(orgKey).filter(Boolean);

/** The company's people, by name; none for a person. */
export function peopleOf(contacts: readonly ContactJson[], c: ContactJson | null | undefined): ContactJson[] {
  if (!c?.company) return [];
  const names = orgNames(c);
  return contacts.filter((p) => !p.company && names.includes(orgKey(p.org))).sort((a, b) => a.fn_name.localeCompare(b.fn_name));
}

/** The company a person belongs to, when it is a contact: rather one of the same address book. */
export function companyOf(contacts: readonly ContactJson[], c: ContactJson | null | undefined): ContactJson | null {
  if (!c || c.company || !orgKey(c.org)) return null;
  const found = contacts.filter((o) => o.company && orgNames(o).includes(orgKey(c.org)));
  return found.find((o) => contactAddressbookKey(o) === contactAddressbookKey(c)) ?? found[0] ?? null;
}

/** The names the organization field suggests: the companies and what the others have there, each once. */
export function orgSuggestions(contacts: readonly ContactJson[]): string[] {
  const names = new Map<string, string>();
  for (const c of [...contacts].sort((a, b) => Number(b.company) - Number(a.company))) {
    const name = (c.company ? c.fn_name : c.org).trim();
    if (name && !names.has(orgKey(name))) names.set(orgKey(name), name);
  }
  return [...names.values()].sort((a, b) => a.localeCompare(b));
}

/** The form for someone new at the company, in its address book. */
export function personDraft(company: ContactJson): ContactDraft {
  return { ...newDraft([]), org: company.fn_name, addressbook: contactAddressbookKey(company) };
}

/** The form for the company a person names. */
export function companyDraft(person: ContactJson): ContactDraft {
  return { ...newDraft([]), fn_name: person.org, company: true, addressbook: contactAddressbookKey(person) };
}

/** What the form says of a company given another name: its people do not follow. '' for nothing to say. */
export function renameNote(contacts: readonly ContactJson[], d: ContactDraft): string {
  if (!d.company || !d.base?.company || orgNames(d.base).includes(orgKey(d.fn_name))) return '';
  const names = orgNames(d.base), count = contacts.filter((p) => !p.company && names.includes(orgKey(p.org))).length;
  if (!count) return '';
  return count === 1 ? m.contacts_renameOne({ name: d.base.fn_name }) : m.contacts_renameMany({ count, name: d.base.fn_name });
}

/** The email addresses of a contact, or of several (a company and its people), each once. */
export function contactEmails(c: Pick<ContactJson, 'emails'> | readonly Pick<ContactJson, 'emails'>[] | null | undefined): string[] {
  const all = c ? [c].flat() as Pick<ContactJson, 'emails'>[] : [];
  return [...new Set(all.flatMap((one) => one.emails).map((e) => lower(e.value)).filter((e) => e.includes('@')))].slice(0, 100);
}

/** The contact with this address. */
export function contactOfEmail(contacts: readonly ContactJson[], email: string): ContactJson | undefined {
  return contacts.find((c) => c.emails.some((e) => lower(e.value) === lower(email)));
}

/** The form for someone who is no contact yet. */
export function wantedDraft(who: WantedContact, addressbooks: readonly AddressbookJson[]): ContactDraft {
  const name = lower(who.name) === lower(who.email) ? '' : who.name;
  return { ...newDraft(addressbooks), fn_name: name, emails: [entryDraft({ value: who.email, type_label: 'other' })] };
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

/** The tasks about one of the contacts. */
export function tasksOfContact<T extends { url?: string | null }>(tasks: readonly T[] | null | undefined, about: readonly { uid: string }[]): T[] {
  const uids = about.map((c) => c.uid);
  return (tasks ?? []).filter((t) => uids.includes(taskContact(t)));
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

/** Whether the mail came from one of the contacts (else it went to them). */
export function isFrom(msg: Pick<Message, 'from'>, c: Parameters<typeof contactEmails>[0]): boolean {
  const from = lower(msg.from ?? '');
  return contactEmails(c).some((e) => from === e || from.endsWith(`<${e}>`));
}

/** Whether Escape leaves the contact's page: not from a field, nor while a dialog or menu is open, which it closes. */
export function leavesContact(e: KeyboardEvent): boolean {
  if (e.key !== 'Escape' || e.defaultPrevented) return false;
  const at = e.target as HTMLElement | null;
  return !!at && !at.closest('input, textarea, select') && !at.ownerDocument.querySelector('dialog[open], :popover-open');
}
