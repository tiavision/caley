// The rules of the draft that keeps itself: when, what, and what a save that ends means by then.
import '../test-dom.ts';
import { expect, test } from 'vitest';
import { m } from '@tiaforge-ui/sinter/messages';
import { composeDraft, type ComposeDraft } from './mail.ts';
import type { Identity } from './MailTypes.ts';
import { keepAfter, keepCloses, keepEnds, keepRefused, keepSays, keepStarts, keptHere, keptLate, leavingRefused, noKeeping, withDraftId, worthKeeping } from './mail-drafts.ts';

const ids: Identity[] = [{ identity_id: 'i1', account_id: 'work', name: 'Me', email: 'me@büro.example', is_default: true, sort_order: 0, signature: '' }];
const draft = (over: Partial<ComposeDraft> = {}): ComposeDraft => ({ ...composeDraft('new', null, ids), ...over });
const kept = (d: ComposeDraft, error = '', noFolder = false) => ({ draft: d, error, noFolder });

test('only a mail with something in it is kept, a large one less often', () => {
  expect(worthKeeping(draft({ body: ' \n' }))).toBe(false);
  expect(worthKeeping(draft({ subject: 'Hi' }))).toBe(true);
  expect(worthKeeping(draft({ message_id: 'd@x' }))).toBe(true);
  expect(keepAfter(draft(), false)).toBe(10_000);
  expect(keepAfter(draft(), true)).toBe(60_000);
  expect(keepAfter(draft({ files: [new File([new Uint8Array(2 ** 20 + 1)], 'a')] }), false)).toBe(60_000);
});

test('encrypted or decrypted text is never kept, nor a draft without a sender or a folder', () => {
  expect(keepRefused(draft(), ids, false, '')).toBe('');
  expect(keepRefused(draft({ encrypt: true }), ids, false, '')).toBe(m.mail_leaveEncrypted());
  expect(keepRefused(draft({ decrypted: true }), ids, false, '')).toBe(m.mail_leaveEncrypted());
  expect(keepRefused(draft(), ids, true, '')).toBe(m.mail_leaveBusy());
  expect(keepRefused(draft(), [], false, '')).toBe(m.mail_leaveDraft());
  expect(keepRefused(draft(), ids, false, 'i1')).toBe(m.mail_leaveNoFolder());
});

test('the Message-ID is given once, in the domain of the sender', () => {
  const first = withDraftId(draft(), ids)!;
  expect(first.message_id).toMatch(/^[0-9a-f-]{36}@xn--bro-hoa\.example$/);
  expect(withDraftId(first, ids)).toBe(first);
  expect(withDraftId(draft(), [])!.message_id).toMatch(/@caley\.local$/);
});

test('a save that ends is said where the draft is: in the dialog, later, or nowhere once it was discarded', () => {
  const before = draft({ body: 'x' });
  const d = withDraftId(before, ids)!;
  const keep = { ...keepStarts(noKeeping(), before, d), opened: true };
  expect(keep).toMatchObject({ saving: 1, last: d.message_id });
  expect(keptHere(keep, d)).toBe(true);
  expect(keptHere(keepStarts(noKeeping(), d, d), d)).toBe(false);       // a saved draft that was opened
  expect(keepEnds(keep, kept(d), d)).toMatchObject({ saving: 0, state: 'saved' });
  expect(keepEnds(keep, kept(d, 'no'), d).state).toBe('failed');
  expect(keptLate(keep, kept(d), d)).toBe(false);
  expect(keepSays(keep, kept(d, 'no'), d, '')).toBe('no');
  expect(keepSays(keep, kept(d, 'no', true), d, '')).toBe('');          // no folder: said when the dialog closes, or when asked
  expect(keepSays({ ...keep, asked: true }, kept(d, 'no', true), d, '')).toBe('no');
  expect(keepSays({ ...keep, state: 'failed' }, kept(d), d, 'no')).toBe('');

  const closed = keepEnds(keepCloses(keep, null, d, ids, false, []), kept(d, 'no'), d);
  expect(closed.state).toBe('');
  expect(keptLate(closed, kept(d, 'no'), d)).toBe(true);
  expect(keptLate({ ...closed, saving: 1 }, kept(d, 'no'), d)).toBe(false);  // it is being saved again
  const gone = keepCloses({ ...keep, dropped: true }, d, d, ids, false, []);
  expect(keptLate(keepEnds(gone, kept(d, 'no'), d), kept(d, 'no'), d)).toBe(false);
});

test('closing keeps, drops or loses the draft; uploaded files go only when nothing links to them', () => {
  const d = draft({ message_id: 'd@x' }), fresh = draft({ body: 'x' }), secret = draft({ body: 'x', encrypt: true }), keep = { ...noKeeping(), opened: true };
  expect(keepCloses(keep, d, d, ids, false, ['f'])).toMatchObject({ next: 'keep', withdraw: false, opened: false });
  expect(keepCloses(keep, null, d, ids, false, ['f'])).toMatchObject({ next: '', withdraw: false });
  expect(keepCloses(keep, secret, secret, ids, false, ['f'])).toMatchObject({ next: 'lost', withdraw: true });
  expect(keepCloses(keep, draft(), draft(), ids, false, [])).toMatchObject({ next: '' });
  expect(keepCloses({ ...keep, dropped: true }, null, d, ids, false, ['f'])).toMatchObject({ next: 'drop', withdraw: true, gone: 'd@x' });
  expect(keepCloses({ ...keep, dropped: true }, null, fresh, ids, false, [])).toMatchObject({ next: '' });
  expect(keepCloses({ ...keep, sent: true }, d, d, ids, false, ['f'])).toMatchObject({ next: '', withdraw: false });
});

test('leaving the page waits for what is unsaved; Back, which closes the dialog, does not', () => {
  const keep = { ...noKeeping(), opened: true }, d = draft({ body: 'x' });
  expect(leavingRefused({ to: '/calendar/' }, d, ids, false, keep)).toBe(m.mail_leaveDraft());
  expect(leavingRefused({ to: location.href }, d, ids, false, keep)).toBe('');
  expect(leavingRefused({ to: location.href }, { ...d, encrypt: true }, ids, false, keep)).toBe(m.mail_leaveEncrypted());
  expect(leavingRefused({ to: '/calendar/' }, null, ids, false, keep)).toBe('');
});
