import { describe, expect, test } from 'vitest';
import { composeDraft } from './mail.ts';
import { entryName, splitAddressList } from './addresses.ts';
import type { Identity, Message } from './MailTypes.ts';

const identity = (email: string, account_id = 'a', is_default = false) => ({ identity_id: email, account_id, name: 'Me', email, is_default }) as Identity;
const mine = [identity('me@x.example', 'a', true), identity('me@work.example'), identity('other@y.example', 'b')];
const message = (extra: Partial<Message>) => ({
  uid: 1, account_id: 'a', mailbox: 'INBOX', message_id: 'c@x', from: 'Ann <ann@x.example>', from_address: 'ann@x.example',
  to: ['me@x.example'], cc: [], reply_to: [], subject: 'Plans', sent_at: 1, flags: [], attachments: [], ...extra,
}) as unknown as Message;

describe('replies', () => {
  test('to everyone: none of the own addresses, nobody twice', () => {
    const d = composeDraft('replyAll', message({ to: ['Me <me@work.example>', 'Bob <bob@x.example>', 'ann@x.example'], cc: ['OTHER@y.example', 'bob@x.example', 'eve@x.example'] }), mine);
    expect(d.to).toBe('Ann <ann@x.example>');
    expect(d.cc).toBe('Bob <bob@x.example>, eve@x.example');
    expect(d.identity_id).toBe('me@work.example');
  });
  test('from the address it was sent to, not one that only looks alike', () => {
    expect(composeDraft('reply', message({ to: ['some@work.example', 'notme@work.example'] }), mine).identity_id).toBe('me@x.example');
    expect(composeDraft('reply', message({ to: ['list@x.example'], cc: ['me@work.example'] }), mine).identity_id).toBe('me@work.example');
  });
  test('to an own mail: to those it went to, from the same address', () => {
    const d = composeDraft('reply', message({ mailbox: 'Sent', from: 'Me <me@work.example>', from_address: 'me@work.example', to: ['bob@x.example'] }), mine);
    expect([d.to, d.identity_id]).toEqual(['bob@x.example', 'me@work.example']);
  });
  test('prefixes of other languages are not stacked', () => {
    expect(composeDraft('reply', message({ subject: 'AW: Plans' }), mine).subject).toBe('AW: Plans');
    expect(composeDraft('forward', message({ subject: 'WG: Plans' }), mine).subject).toBe('WG: Plans');
    expect(composeDraft('reply', message({ subject: 'Regarding' }), mine).subject).toBe('Re: Regarding');
  });
  test('the references hold the whole conversation', () => {
    const d = composeDraft('reply', message({ references: 'a@x b@x' }), mine);
    expect([d.in_reply_to, d.references!.replace(/[<>]/g, '')]).toEqual(['c@x', 'a@x b@x c@x']);
    const long = composeDraft('reply', message({ references: Array.from({ length: 50 }, (_, i) => `${i}@x`).join(' ') }), mine).references!.replace(/[<>]/g, '').split(' ');
    expect([long.length, long[0], long.at(-1)]).toEqual([21, '0@x', 'c@x']);
  });
});

test('a semicolon separates addresses too, and names are read without their quotes', () => {
  expect(splitAddressList('a@x; "B; C" <b@x>, c@x')).toEqual(['a@x', '"B; C" <b@x>', 'c@x']);
  expect([entryName('"Doe, Jane" <j@x>'), entryName('j@x')]).toEqual(['Doe, Jane', '']);
});
