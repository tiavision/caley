import { expect, test } from 'vitest';
import { launchedIcs, launchedVcard, parseMailto } from './launch.ts';
import type { AddressbookJson } from '../types/calendar.ts';

test('mailto links: recipients, subject and body', () => {
  expect(parseMailto('mailto:alice@example.com')).toEqual({ to: 'alice@example.com', cc: '', bcc: '', subject: '', body: '' });
  expect(parseMailto('MAILTO:a@x.example,b@x.example?cc=c@x.example&bcc=d@x.example&subject=Hi%20there&body=Line%201%0D%0ALine+2&to=e@x.example'))
    .toEqual({ to: 'a@x.example, b@x.example, e@x.example', cc: 'c@x.example', bcc: 'd@x.example', subject: 'Hi there', body: 'Line 1\nLine+2' });
  expect(parseMailto('mailto:?subject=%E2%82%AC')).toEqual({ to: '', cc: '', bcc: '', subject: '€', body: '' });
  expect(parseMailto('mailto:bad%ZZ@x.example')?.to).toBe('bad%ZZ@x.example');
  expect(parseMailto('https://example.com')).toBeNull();
  expect(parseMailto(null)).toBeNull();
});

const launch = (name: string, type: string, text: string) =>
  new CustomEvent('launch-file', { detail: { file: new File([text], name, { type }), text } });

test('an .ics file is for the import, a vCard is not', () => {
  const ics = launch('invite.ics', 'text/calendar', 'BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n');
  expect(launchedIcs(ics)?.name).toBe('invite.ics');
  expect(launchedVcard(ics, [])).toBeNull();
  expect(launchedIcs(launch('x', '', 'BEGIN:VCARD\nEND:VCARD'))).toBeNull();
  expect(launchedIcs(new CustomEvent('launch-file', { detail: 'nothing' }))).toBeNull();
});

test('a vCard becomes a new contact draft in the first address book', () => {
  const books = [{ account_id: 'acc', href: '/ab/' }] as AddressbookJson[];
  const card = [
    'BEGIN:VCARD', 'VERSION:4.0', 'N:Brennan;Alice;;;', 'FN:Alice Bren', ' nan',
    'item1.EMAIL;TYPE=work:alice@acme.example', 'item1.X-ABLabel:Billing', 'TEL;TYPE="cell,voice":+49 30 1234', 'TEL;VALUE=uri:tel:+1-555',
    'item2.TEL;TYPE=work:+49 30 99', 'item2.X-ABLabel:Front desk', 'item3.TEL:+49 30 98', 'item3.X-ABLabel:_$!<Main>!$_',
    'ORG:Acme\\, Inc.;Research', 'ADR;TYPE=home:;;Main St 1\\nFloor 2;Berlin;;10115;Germany', 'END:VCARD',
    'BEGIN:VCARD', 'FN:Second', 'END:VCARD',
  ].join('\r\n');
  const draft = launchedVcard(launch('alice.vcf', 'text/vcard', card), books);
  expect(draft).toMatchObject({
    uid: null,
    fn_name: 'Alice Brennan',
    emails: [{ value: 'alice@acme.example', type_label: 'work', name: 'Billing', pick: 'custom' }],
    phones: [{ value: '+49 30 1234', type_label: 'mobile' }, { value: '+1-555', type_label: 'other' },
      { value: '+49 30 99', type_label: 'work', name: 'Front desk', pick: 'custom' }, { value: '+49 30 98', type_label: 'other', name: '' }],
    org: 'Acme, Inc., Research',
    addresses: [{ street: 'Main St 1\nFloor 2', city: 'Berlin', region: '', postal: '10115', country: 'Germany', type_label: 'home' }],
  });
  expect(draft?.addressbook).toBe('acc\n/ab/');
  // no FN: the name from N; no email or phone: one empty row each, as the form starts
  expect(launchedVcard(launch('b.vcf', '', 'BEGIN:VCARD\nN:Doe;Jane\nEND:VCARD'), books))
    .toMatchObject({ fn_name: 'Jane Doe', emails: [{ value: '' }], phones: [{ value: '' }] });
});
