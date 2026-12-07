import { expect, test } from 'vitest';
import { harvestsAutocrypt } from './pgp-keys.ts';
import type { SenderFacts } from './MailTypes.ts';

const facts = (result: 'pass' | 'fail' | 'none'): SenderFacts => ({ known: 'new', impersonates: null, resembles: null, auth: { result, domain: null } });
const msg = (mailbox: string, sender: SenderFacts | null, from_address: string | null = 'alice@acme.example') => ({ mailbox, sender, from_address });

test('an Autocrypt key is kept from ordinary mail, whatever its server proved short of a failure', () => {
  expect(harvestsAutocrypt(msg('INBOX', facts('pass')))).toBe(true);
  expect(harvestsAutocrypt(msg('INBOX', facts('none')))).toBe(true);
  expect(harvestsAutocrypt(msg('INBOX', null))).toBe(true);
  expect(harvestsAutocrypt(msg('INBOX', { ...facts('none'), auth: null }))).toBe(true);
  expect(harvestsAutocrypt(msg('Projects/Acme', null))).toBe(true);
});

test('not from a mail its server refused, from Junk or Trash, or without a single sender address', () => {
  expect(harvestsAutocrypt(msg('INBOX', facts('fail')))).toBe(false);
  for (const mailbox of ['Junk', 'Spam', 'INBOX.Junk E-mail', 'Trash', '[Gmail]/Trash', 'Deleted Items', 'Deleted Messages']) {
    expect(harvestsAutocrypt(msg(mailbox, facts('pass'))), mailbox).toBe(false);
  }
  expect(harvestsAutocrypt(msg('INBOX', facts('pass'), null))).toBe(false);
});
