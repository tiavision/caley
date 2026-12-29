import { expect, test } from 'vitest';
import { m } from '@tiaforge-ui/sinter/messages';
import type { ContactJson } from '../types/calendar.ts';
import {
  companyDraft, companyOf, contactEmails, contactGroups, contactOfEmail, isFrom, orgSuggestions, peopleOf, personDraft, renameNote, senderContact, taskContact, tasksOfContact, touchDays, wantedDraft,
} from './contact-page.ts';
import { draftBody, editDraft } from './contacts.ts';
import { wikiContactUrl } from './wiki-links.ts';

const contact = (uid: string, ...emails: string[]): ContactJson => ({
  account_id: 'a', uid, addressbook_href: '/ab/', fn_name: uid, emails: emails.map((value) => ({ value, type_label: 'work' })), phones: [], addresses: [], org: '', company: false, has_photo: false, photo_rev: null,
});

test("a contact's addresses: each once, whatever its case; found by any of them", () => {
  const ada = contact('1', 'Ada@Example.com', 'ada@example.com ', 'not an address');
  expect(contactEmails(ada)).toEqual(['ada@example.com']);
  expect(contactEmails(null)).toEqual([]);
  expect(contactOfEmail([contact('2'), ada], 'ADA@example.com')).toBe(ada);
  expect(contactOfEmail([ada], 'da@example.com')).toBeUndefined();
});

test('mail is from the contact only when the whole address is theirs', () => {
  const ada = contact('1', 'ada@example.com');
  expect(isFrom({ from: 'Ada <ADA@example.com>' }, ada)).toBe(true);
  expect(isFrom({ from: 'ada@example.com' }, ada)).toBe(true);
  expect(isFrom({ from: 'xada@example.com' }, ada)).toBe(false);
});

test('the reader offers the sender, but not the user or a From without a single address', () => {
  const msg = (from: string, from_address: string | null, known?: string) => ({ from, from_address, sender: known ? { known } : null }) as Parameters<typeof senderContact>[0];
  expect(senderContact(msg('Grace <g@x.example>', 'g@x.example', 'new'), false)).toEqual({ email: 'g@x.example', name: 'Grace', known: false });
  expect(senderContact(msg('g@x.example', 'g@x.example', 'contact'), false)).toEqual({ email: 'g@x.example', name: '', known: true });
  expect(senderContact(msg('Me <me@x.example>', 'me@x.example', 'self'), false)).toBeNull();
  expect(senderContact(msg('a, b', null), false)).toBeNull();
  expect(senderContact(msg('Grace <g@x.example>', 'g@x.example'), true)).toBeNull();
});

test('a new contact from a sender: the address as the name is no name', () => {
  expect(wantedDraft({ email: 'g@x.example', name: 'g@x.example' }, [])).toMatchObject({ fn_name: '', emails: [{ value: 'g@x.example' }] });
});

test('a task belongs to the contact its URL leads to, in any language and of any server', () => {
  const odd = { uid: 'a b/ü&c' };
  expect(taskContact({ url: `https://c.example${wikiContactUrl(odd)}` })).toBe(odd.uid);
  expect(taskContact({ url: 'https://c.example/de/contacts/?uid=1' })).toBe('1');
  expect(taskContact({ url: 'https://c.example/tasks/?uid=1' })).toBe('');
  expect(taskContact({ url: 'https://c.example/contacts/?uid=%E0' })).toBe('');
  expect(taskContact({ url: null })).toBe('');
  const tasks = [{ url: 'https://c.example/contacts/?uid=1' }, { url: 'https://c.example/contacts/?uid=12' }];
  expect(tasksOfContact(tasks, [{ uid: '1' }])).toEqual([tasks[0]]);
});

const company = (uid: string, name: string, extra: Partial<ContactJson> = {}) => ({ ...contact(uid, `hello@${uid}.example`), fn_name: name, org: name, company: true, ...extra });
const person = (uid: string, org: string, extra: Partial<ContactJson> = {}) => ({ ...contact(uid, `${uid}@x.example`), org, ...extra });

test('people belong to the company their organization names, whatever its case and spaces', () => {
  const acme = company('acme', 'Acme  GmbH'), ann = person('ann', ' acme gmbh'), ben = person('ben', 'Acme'), eve = person('eve', '');
  const all = [ben, ann, acme, eve];
  expect(peopleOf(all, acme)).toEqual([ann]);
  expect(peopleOf(all, ann)).toEqual([]);
  expect(companyOf(all, ann)).toBe(acme);
  expect([companyOf(all, ben), companyOf(all, eve), companyOf(all, acme), companyOf(all, null)]).toEqual([null, null, null, null]);
  // a card without a name for its people to share has none
  expect(peopleOf([eve], company('x', ''))).toEqual([]);
  // rather the company of the person's own address book
  const other = company('acme2', 'Acme GmbH', { addressbook_href: '/other/' });
  expect(companyOf([acme, other], person('dan', 'Acme GmbH', { addressbook_href: '/other/' }))).toBe(other);
  expect(contactEmails([acme, ann])).toEqual(['hello@acme.example', 'ann@x.example']);
});

test('the organizations suggested: companies and those written before, each once', () => {
  expect(orgSuggestions([person('a', 'acme'), company('c', 'Acme'), person('b', 'Zeta'), person('d', '')])).toEqual(['Acme', 'Zeta']);
});

test('the forms for a person of a company and for the company of a person', () => {
  const acme = company('c', 'Acme'), ann = person('ann', 'Acme');
  expect(draftBody({ ...personDraft(acme), fn_name: 'Ben' })).toMatchObject({ account_id: 'a', addressbook_href: '/ab/', fn_name: 'Ben', org: 'Acme', company: false });
  expect(draftBody(companyDraft(ann))).toMatchObject({ account_id: 'a', addressbook_href: '/ab/', fn_name: 'Acme', org: 'Acme', company: true });
});

test("a company's organization is its name; one of another app's that differs is kept until it is renamed", () => {
  const acme = company('c', 'Acme (Berlin)', { org: 'Acme' });
  expect(draftBody(editDraft(acme)).org).toBe('Acme');
  expect(draftBody({ ...editDraft(acme), fn_name: 'Acme AG' }).org).toBe('Acme AG');
  expect(draftBody({ ...editDraft(person('p', 'Holding')), company: true }).org).toBe('p');
});

test('renaming a company says how many people keep the old name', () => {
  const acme = company('c', 'Acme'), all = [acme, person('a', 'Acme'), person('b', 'Acme')];
  expect(renameNote(all, editDraft(acme))).toBe('');
  expect(renameNote(all, { ...editDraft(acme), fn_name: 'Acme AG' })).toBe(m.contacts_renameMany({ count: 2, name: 'Acme' }));
  expect(renameNote(all.slice(0, 2), { ...editDraft(acme), fn_name: 'Acme AG' })).toBe(m.contacts_renameOne({ name: 'Acme' }));
  expect(renameNote([acme], { ...editDraft(acme), fn_name: 'Acme AG' })).toBe('');
});

test('sorted by when the user was last in touch: any address counts, a company by its people, those never met last', () => {
  const ann = { ...contact('ann', 'ann@x.org', 'ann@home.org'), org: 'Acme' }, ben = contact('ben', 'Ben@x.org');
  const acme = { ...contact('acme'), fn_name: 'Acme', company: true }, cat = contact('cat', 'cat@x.org');
  const list = [acme, ann, ben, cat];
  const days = touchDays(list, [{ email: 'ann@x.org', day: '2026-03-01' }, { email: 'ann@home.org', day: '2026-12-20' }, { email: 'ben@x.org', day: '2025-06-01' }]);
  expect([...days]).toEqual([['a|ann', '2026-12-20'], ['a|ben', '2025-06-01'], ['a|acme', '2026-12-20']].map(([k, d]) => [expect.stringContaining(k!.slice(2)), d]));
  const shown = (sort: 'name' | 'recent' | 'quiet') => contactGroups(list, sort, days, '2026-12-28').map((g) => [g.letter, ...g.items.map((c) => c.uid)]);
  expect(shown('recent')).toEqual([[m.contacts_touchMonth(), 'acme', 'ann'], [m.contacts_touchOlder(), 'ben'], [m.contacts_touchNever(), 'cat']]);
  expect(shown('quiet')).toEqual([[m.contacts_touchOlder(), 'ben'], [m.contacts_touchMonth(), 'acme', 'ann'], [m.contacts_touchNever(), 'cat']]);
  expect(shown('name').map(([letter]) => letter)).toEqual(['A', 'B', 'C']);
});
