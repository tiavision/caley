import { expect, test } from 'vitest';
import { m } from '@tiaforge-ui/sinter/messages';
import '../test-messages.ts';
import { draftBack, movedMail, noToasts, toastElapsed, toastUndone, undoneByKey, unsentMail, withHeld, withMoved, type HeldMail } from './mail-undo.ts';
import { composeDraft } from './mail.ts';

const held = (id: string): HeldMail => ({ id, send_at: 1, message_id: 'm@x', draft: composeDraft('new', null, []), uploaded: [] });

test('what a move says', () => {
  expect(movedMail({ undo: null, moved: 0 }, 'delete')).toBeNull();
  expect(movedMail({ undo: 'u', moved: 1 }, 'move', 'Clients')).toEqual({ undo: 'u', text: m.mail_movedTo({ folder: 'Clients' }) });
  expect(movedMail({ undo: 'u', moved: 3 }, 'spam')!.text).toBe(m.mail_movedSpamMany({ n: 3 }));
});

test('one move and any number of mails can be undone; the key takes the latest', () => {
  let t = withMoved(withHeld(withMoved(noToasts(), { undo: 'a', text: 'A' }), held('h')), { undo: 'b', text: 'B' });
  expect(t.map((x) => x.id)).toEqual(['h', 'b']);
  expect(undoneByKey(t)).toBe('b');
  t = toastElapsed(t, 'b');
  expect(undoneByKey(t)).toBe('h');
  t = toastElapsed(t, 'h');
  expect(t).toMatchObject([{ id: 'h', state: 'sending' }]);
  expect(undoneByKey(t)).toBe('');
  expect(toastElapsed(t, 'h')).toEqual([]);
});

test('messages that could not be moved back are counted', () => {
  const t = withMoved(noToasts(), { undo: 'a', text: 'A' });
  expect(toastUndone(t, 'a', { failed: [] })[0]).toMatchObject({ state: 'done' });
  expect(toastUndone(t, 'a', { failed: [1, 2] })[0]).toMatchObject({ state: 'failed', text: m.mail_undoneNot({ n: 2 }) });
});

test('an unsent mail replaces the copy the server kept, one taken back has none', () => {
  const back = unsentMail(withHeld(noToasts(), held('h')), 'h', 'no')!;
  expect(back.error).toBe(m.mail_unsent({ error: 'no' }));
  expect(draftBack(back).message_id).toBe('m@x');
  expect(draftBack({ ...back, error: '' }).message_id).toBeNull();
  expect(unsentMail(noToasts(), 'h', 'no')).toBeNull();
});
