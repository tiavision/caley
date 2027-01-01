import { expect, test } from 'vitest';
import { composeDraft, type Identity } from './mail.ts';
import cases from './mail-forgotten.cases.json';
import { forgottenIn, speaksOfAttachment } from './mail-forgotten.ts';

// (the same cases run against the Android app's rule: android/core, ForgottenTest)
test.each(cases as [string, boolean][])('%j: %s', (text, says) => expect(speaksOfAttachment(text)).toBe(says));

test('a mail without a subject or the attachment it speaks of is asked about', () => {
  const draft = { ...composeDraft('new', null, [] as Identity[]), subject: 'The plan', body: 'It is attached.' };
  expect(forgottenIn({ ...draft, body: 'See you' }, false)).toEqual([]);
  expect(forgottenIn(draft, false)).toHaveLength(1);
  expect(forgottenIn({ ...draft, subject: ' ' }, false)).toHaveLength(2);
  const file = new File(['x'], 'a.png', { type: 'image/png' });
  for (const there of [{ files: [file] }, { body: 'Attached: ![](cid:a@x)', pictures: [{ cid: 'a@x', file }] }]) expect(forgottenIn({ ...draft, ...there }, false)).toEqual([]);
  expect(forgottenIn(draft, true)).toEqual([]);
  // the subject of a new mail counts, an answer's is the other mail's
  const about = { ...draft, subject: 'Attachments for Monday', body: 'Hi' };
  expect(forgottenIn(about, false)).toHaveLength(1);
  expect(forgottenIn({ ...about, mode: 'reply' }, false)).toEqual([]);
  expect(forgottenIn({ ...about, in_reply_to: 'a@x' }, false)).toEqual([]);
});
