// Contacts page helpers (sinter helpers, so all pure): filtering, grouping, display and the form draft.
import { m } from '@tiaforge-ui/sinter/messages';
import type { AddressbookJson, AddressEntry, ContactJson, TypedEntry } from '../types/calendar.ts';

/** Identity of an address book, as the contacts filter stores it. */
export function addressbookKey(ab: AddressbookJson): string {
  return `${ab.account_id}\n${ab.href}`;
}

/** Identity of a contact's address book (see addressbookKey). */
export function contactAddressbookKey(c: ContactJson): string {
  return `${c.account_id}\n${c.addressbook_href}`;
}

type ContactId = Pick<ContactJson, 'account_id' | 'uid' | 'addressbook_href'>;

/** Whether two values name the same contact. */
export function sameContact(a: ContactId | null | undefined, b: ContactId | null | undefined): boolean {
  return !!a && !!b && a.account_id === b.account_id && a.uid === b.uid && a.addressbook_href === b.addressbook_href;
}

/** The address book menu's button: "Address books", with "(shown/all)" while some are hidden. */
export function addressbooksLabel(shown: number, all: number): string {
  return shown === all ? m.contacts_addressbooks() : `${m.contacts_addressbooks()} (${shown}/${all})`;
}

/** Contacts in the shown address books whose name, org, an email or a phone contain `q`. */
export function filterContacts(contacts: readonly ContactJson[], addressbooks: readonly AddressbookJson[], hidden: readonly string[], q: string): ContactJson[] {
  let list = [...contacts];
  if (addressbooks.length > 1 && hidden.length) list = list.filter((c) => !hidden.includes(contactAddressbookKey(c)));
  const needle = q.trim().toLowerCase();
  if (needle) {
    list = list.filter((c) =>
      c.fn_name.toLowerCase().includes(needle) ||
      c.emails.some((e) => e.value.toLowerCase().includes(needle)) ||
      c.org.toLowerCase().includes(needle) ||
      c.phones.some((p) => p.value.toLowerCase().includes(needle)));
  }
  return list;
}

/** Contacts grouped by the first letter of their name, letters in order. */
export function groupByLetter(contacts: readonly ContactJson[]): { letter: string; items: ContactJson[] }[] {
  const groups = new Map<string, ContactJson[]>();
  for (const c of contacts) {
    const letter = (c.fn_name[0] ?? '#').toUpperCase();
    if (!groups.has(letter)) groups.set(letter, []);
    groups.get(letter)!.push(c);
  }
  return [...groups.entries()].sort(([a], [b]) => a.localeCompare(b)).map(([letter, items]) => ({ letter, items }));
}

/** Row key of a contact in a list. */
/** The contacts page's URL parameter `contact` for an open contact (its detail dialog). */
export function contactParam(c: ContactId): string {
  return `${c.account_id}|${c.addressbook_href}|${c.uid}`;
}

export function contactKey(c: ContactJson): string {
  return `${c.account_id}\n${c.addressbook_href}\n${c.uid}`;
}

/** Name of the contact's address book. */
export function addressbookName(addressbooks: readonly AddressbookJson[], c: ContactJson): string {
  return addressbooks.find((ab) => ab.account_id === c.account_id && ab.href === c.addressbook_href)?.name ?? '';
}

/** The avatar's colour, `data-hue` (0–11, app.scss): from a hash of the name, so a person keeps their colour. */
export function contactSeed(c: ContactJson): string {
  return nameSeed(c.fn_name);
}

/** An avatar's `data-hue` (0–11, app.scss) for any name (a contact's, a mail's sender): the same name, the same colour. */
export function nameSeed(name: string): string {
  let h = 0;
  for (const ch of name) h = (h * 31 + ch.codePointAt(0)!) >>> 0;
  return String(h % 12);
}

/** An avatar's letter for any name: its first letter or digit, `?` for none. */
export function nameInitial(name: string): string {
  return (name.match(/[\p{L}\p{N}]/u)?.[0] ?? '?').toUpperCase();
}

/** Avatar letter. */
export function contactInitial(c: ContactJson): string {
  return (c.fn_name[0] ?? '?').toUpperCase();
}

/** URL of the contact's photo (when `has_photo`), with its version: the browser keeps it until the photo changes. */
export function contactPhotoUrl(c: ContactJson): string {
  const params = new URLSearchParams({ account_id: c.account_id, uid: c.uid, addressbook_href: c.addressbook_href });
  if (c.photo_rev) params.set('v', c.photo_rev);
  return `/api/contact/photo?${params}`;
}

/**
 * A `mailto:` link to one address. A vCard's EMAIL is anyone's text: the whole value is encoded, so a `?` or `&` in it
 * (`bob@x?bcc=evil@e&body=…`) stays part of the address instead of prefilling the mail client. `@` stays readable.
 */
export function mailtoHref(address: string): string {
  return `mailto:${encodeURIComponent(address.trim()).replace(/%40/g, '@')}`;
}

/** A `tel:` link to one number, encoded as `mailtoHref` (spaces `%20`, `;`/`?`/`#` encoded); a `+` stays a `+`. */
export function telHref(number: string): string {
  return `tel:${encodeURIComponent(number.trim()).replace(/%2B/g, '+')}`;
}

/** One-line query for a map search. */
export function addressQuery(a: AddressEntry): string {
  return [a.street, a.city, a.region, a.postal, a.country].filter(Boolean).join(', ');
}

/** An address as display lines: street, "city, region postal", country (empty lines left out). */
export function addressLines(a: AddressEntry): string[] {
  const place = a.city || a.region || a.postal
    ? `${a.city}${a.region ? (a.city ? ', ' : '') + a.region : ''}${a.postal ? ' ' + a.postal : ''}`
    : '';
  return [a.street, place, a.country].filter(Boolean);
}

/** The contact form's state: a copy of the contact, with an empty email and phone row to type into. */
export interface ContactDraft {
  uid: string | null;
  fn_name: string;
  emails: EntryDraft[];
  phones: EntryDraft[];
  addresses: AddressEntry[];
  org: string;
  company: boolean;
  /** addressbookKey of the target address book */
  addressbook: string;
  /** the contact's values as the form was opened with them; null for a new contact */
  base: ContactValues | null;
}

/** An email or phone row of the form. */
export interface EntryDraft extends TypedEntry {
  name: string;
  /** what the type field shows: a type, or `custom` while it goes by `name` */
  pick: string;
}

type ContactValues = Pick<ContactJson, 'fn_name' | 'emails' | 'phones' | 'addresses' | 'org' | 'company'>;

const emptyEntry = (): TypedEntry => ({ value: '', type_label: 'other' });
/** The form's row for an email or a phone number; without one an empty row. */
export const entryDraft = (p: TypedEntry = emptyEntry()): EntryDraft => ({ ...p, name: p.name ?? '', pick: p.name ? 'custom' : p.type_label });

/** What a row stands for. One with a name of its own keeps its type besides, for what reads only that. */
function entryOf({ value, type_label, name, pick }: EntryDraft): TypedEntry {
  if (pick !== 'custom') return { value, type_label: pick };
  return name.trim() ? { value, type_label, name: name.trim() } : { value, type_label };
}

export const emptyAddress = (): AddressEntry => ({ street: '', city: '', region: '', postal: '', country: '', type_label: 'home' });

/** The identity of no contact (contactParam()). */
export const noContact = (): ContactId => ({ account_id: '', uid: '', addressbook_href: '' });

/** Draft for a new contact in the first address book. */
export function newDraft(addressbooks: readonly AddressbookJson[]): ContactDraft {
  const ab = addressbooks[0];
  return {
    uid: null, fn_name: '', emails: [entryDraft()], phones: [entryDraft()], addresses: [], org: '', company: false,
    addressbook: ab ? addressbookKey(ab) : '\n', base: null,
  };
}

/** Draft for editing a contact. */
export function editDraft(c: ContactJson): ContactDraft {
  return {
    uid: c.uid,
    fn_name: c.fn_name,
    emails: c.emails.length ? c.emails.map((e) => entryDraft(e)) : [entryDraft()],
    phones: c.phones.length ? c.phones.map((p) => entryDraft(p)) : [entryDraft()],
    addresses: c.addresses.map((a) => ({ ...a })),
    org: c.org,
    company: c.company,
    addressbook: contactAddressbookKey(c),
    base: { fn_name: c.fn_name, emails: c.emails, phones: c.phones, addresses: c.addresses, org: c.org, company: c.company },
  };
}

/**
 * POST /api/contact body: the draft without empty rows, trimmed. With `base` the server changes only what the user did,
 * and keeps what changed elsewhere while the form was open.
 */
export function draftBody(d: ContactDraft) {
  const [account_id = '', addressbook_href = ''] = d.addressbook.split('\n');
  // a company's organization is its name (a card of another app's where they differ keeps its own)
  const named = d.company && (!d.base?.company || d.fn_name !== d.base.fn_name || !d.org.trim());
  return {
    uid: d.uid ?? undefined,
    account_id,
    addressbook_href,
    fn_name: d.fn_name.trim(),
    emails: d.emails.filter((e) => e.value.trim()).map(entryOf),
    phones: d.phones.filter((p) => p.value.trim()).map(entryOf),
    addresses: d.addresses.filter((a) => addressLines(a).join('').trim()),
    org: (named ? d.fn_name : d.org).trim(),
    company: d.company,
    base: d.base ?? undefined,
  };
}

/**
 * The key of a page shortcut, or null when the press belongs elsewhere: with a modifier, typed into a field,
 * or (unless `inDialog`) inside a dialog.
 */
export function shortcutKey(e: KeyboardEvent, inDialog = false): string | null {
  if (e.ctrlKey || e.metaKey || e.altKey) return null;
  const t = e.target as HTMLElement | null;
  if (!t || t instanceof HTMLInputElement || t instanceof HTMLTextAreaElement || t instanceof HTMLSelectElement || t.isContentEditable) return null;
  if (!inDialog && t.closest('dialog')) return null;
  return e.key;
}
