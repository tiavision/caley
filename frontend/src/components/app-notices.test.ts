import { expect, test } from 'vitest';
import { render, mockRequests, mockStream, memoryStorage } from '@tiaforge-ui/sinter/testing';
import { configure } from '@tiaforge-ui/sinter';
import { m } from '@tiaforge-ui/sinter/messages';
import { messages } from '../test-messages.ts';
import { app } from '../test-components.ts';
import { noticeFix, noticeHoldsMail, noticeRetries, noticeTried, noticeWhat, noticeWhy, type Notice } from '../lib/notices.ts';
import '../test-dom.ts';

const mail: Notice = {
  kind: 'mail', subject: 'acc 1', name: 'Work', reason: 'sign_in', item: null, detail: 'IMAP login failed: no', since: 1, last_at: 5,
};
const calendar: Notice = { ...mail, kind: 'calendars', subject: 'dav', name: '', reason: 'failed', item: 'Private', detail: 'REPORT returned 500' };

async function page(rows: Notice[]) {
  let now = rows;
  const requests = mockRequests({
    'GET /api/user': { user_id: 'u', display_name: 'Ada' },
    'GET /api/notices': () => now,
    'POST /api/notice/retry': { status: 'ok' },
    'DELETE /api/notice': { status: 'ok' },
  });
  const stream = mockStream();
  const p = await render(`<app-layout data-sn-with="{ here: '/tasks/' }"><main></main></app-layout>`, {
    ...app, requests, messages, storage: memoryStorage(), streams: { '/api/events/stream': stream },
    actions: { notify: { status: () => null, toggle: async (s: unknown) => s } },
    helpers: { userTz: () => 'UTC', noticeFix, noticeHoldsMail, noticeRetries, noticeTried, noticeWhat, noticeWhy },
  });
  await p.settle();
  return { p, requests, stream, set: (rows: Notice[]) => { now = rows; } };
}

const bar = () => document.querySelector('.app-notices');
const button = (text: string) => [...document.querySelectorAll<HTMLButtonElement>('.app-notices button')].find((b) => b.textContent === text)!;

test('nothing without a failure', async () => {
  await page([]);
  expect(bar()).toBeNull();
});

test('a line per account and kind, with why, the server\'s words and where to change it', async () => {
  const { p } = await page([mail, calendar]);
  const lines = [...document.querySelectorAll('.app-notices li')];
  expect(lines).toHaveLength(2);
  expect(lines[0]!.textContent).toContain(m.notice_mail({ name: 'Work' }));
  expect(lines[0]!.textContent).toContain(m.notice_signIn());
  expect(lines[0]!.querySelector('a')!.getAttribute('href')).toBe('/mail/?edit=acc%201');
  expect(lines[1]!.textContent).toContain('Private');
  expect(lines[1]!.textContent).not.toContain('REPORT returned 500');
  [...lines[1]!.querySelectorAll('button')].find((b) => b.textContent === m.notice_details())!.click();
  await p.settle();
  expect(lines[1]!.textContent).toContain('REPORT returned 500');
  expect(lines[1]!.querySelector('a')).toBeNull();
});

test('trying again runs until the next attempt is reported; it goes once it works', async () => {
  const { p, requests, stream, set } = await page([mail]);
  button(m.notice_retry()).click();
  await p.settle();
  expect(requests.calls.some((c) => c.method === 'POST' && c.url.includes('/api/notice/retry?kind=mail&subject=acc%201'))).toBe(true);
  expect(button(m.notice_trying()).disabled).toBe(true);
  set([{ ...mail, last_at: 9 }]);
  stream.emit('notices_changed', 1);
  await p.settle();
  expect(button(m.notice_retry()).disabled).toBe(false);
  set([]);
  stream.emit('notices_changed', 1);
  await p.settle();
  expect(bar()).toBeNull();
});

test('an unsent mail: tried again or deleted after a question while it is only here; no more than closed once it is a draft', async () => {
  const asked: string[] = [];
  configure({ confirm: (text: string) => { asked.push(text); return false; } });
  const unsent: Notice = { ...mail, kind: 'outgoing_mail', subject: 'o1', name: 'The plan', item: null };
  const { p, requests } = await page([unsent, { ...unsent, subject: 'o2', item: 'Drafts' }]);
  const lines = [...document.querySelectorAll('.app-notices li')];
  expect(lines[0]!.textContent).toContain(m.notice_unsent({ name: 'The plan' }));
  expect(lines[1]!.textContent).toContain(m.notice_unsentDraft({ name: 'The plan' }));
  expect(lines.map((l) => l.textContent!.includes(m.notice_retry()))).toEqual([true, false]);
  expect(lines[0]!.querySelector('a')).toBeNull();
  for (const l of lines) l.querySelector<HTMLButtonElement>('[aria-label]:is(button)')!.click();
  await p.settle();
  expect(asked).toEqual([m.notice_unsentDelete()]);
  expect(requests.calls.filter((c) => c.method === 'DELETE').map((c) => c.url)).toEqual([expect.stringContaining('subject=o2')]);
  configure({ confirm: null as never });
});

test('closing takes it away', async () => {
  const { p, requests } = await page([mail]);
  document.querySelector<HTMLButtonElement>('.app-notices [aria-label]:is(button)')!.click();
  await p.settle();
  expect(requests.calls.some((c) => c.method === 'DELETE' && c.url.includes('kind=mail&subject=acc%201'))).toBe(true);
  expect(bar()).toBeNull();
});

test('words', () => {
  expect(noticeWhat(calendar)).toBe(m.notice_calendar({ item: 'Private', name: m.notice_unnamed() }));
  expect(noticeFix({ ...calendar, reason: 'unreachable' })).toBe('/settings/');
  expect(noticeFix({ ...mail, reason: 'signed_out' })).toBe('');
  const at = new Date(2026, 11, 29, 14, 5).getTime();
  expect(noticeTried({ ...mail, last_at: at }, 'de', new Date(2026, 11, 29, 15))).toContain('14:05');
  expect(noticeTried({ ...mail, last_at: at }, 'de', new Date(2026, 11, 30, 1))).toContain('29.');
});
