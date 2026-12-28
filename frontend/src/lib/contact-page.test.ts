import { expect, test } from 'vitest';
import type { ContactJson } from '../types/calendar.ts';
import { contactEmails, contactOfEmail, isFrom, senderContact, taskContact, tasksOfContact, wantedDraft } from './contact-page.ts';
import { wikiContactUrl } from './wiki-links.ts';

const contact = (uid: string, ...emails: string[]): ContactJson => ({
  account_id: 'a', uid, addressbook_href: '/ab/', fn_name: uid, emails: emails.map((value) => ({ value, type_label: 'work' })), phones: [], addresses: [], org: '', has_photo: false,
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
  expect(tasksOfContact(tasks, { uid: '1' })).toEqual([tasks[0]]);
});
