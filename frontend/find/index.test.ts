import { expect, test } from 'vitest';
import { messages } from '../src/test-messages.ts';
import { render, mockRequests, mockStream, type RouteResponse } from '@tiaforge-ui/sinter/testing';
import * as helpers from '../src/sinter.helpers.ts';
import * as find from '../src/actions/find.ts';
import page from './index.html?raw';
import { app } from '../src/test-components.ts';
import '../src/test-dom.ts';                 // jsdom: dialogs, popovers, commandfor

const user = { display_name: 'Demo User', has_settings: true, has_caldav: true, oidc_enabled: false, map_url: '', wiki_max_file_mb: 1024 };
const contact = (uid: string, fn_name: string, extra: object = {}) => ({
  account_id: 'acc', uid, addressbook_href: '/ab/', fn_name, emails: [], phones: [], addresses: [], org: '', company: false, has_photo: false, ...extra,
});
const task = (uid: string, summary: string, extra: object = {}) => ({
  key: `acc|/t/${uid}.ics`, uid, account_id: 'acc', calendar_href: '/t/', href: `/t/${uid}.ics`, summary, description: '', location: '', status: 'needs-action',
  priority: 0, percent: 0, due: null, dtstart: null, completed: null, parent_uid: null, sort_order: null, categories: [], rrule: null, repeats: null,
  has_alarm: false, hide_subtasks: false, color: '#3a3', list_name: 'Home', read_only: false, days_late: 0, url: null, mail_mid: null, ...extra,
});
const event = {
  account_id: 'acc', uid: 'e&1', time_range: '', summary: 'Trip planning', color: '#33a', dtstart: '2026-11-12', dtend: '', is_all_day: true, tz: '', location: 'Room 1',
  description: '', is_recurring: false, recurrence: null, calendar_href: '/cal/', master_dtstart: '', alarms: [], attendees: [], organizer: '', server_tells: false,
};
const mail = (uid: number, extra: object = {}) => ({
  account_id: 'm', mailbox: 'INBOX', uid, rowid: uid, subject: `Trip ${uid}`, from: 'Ada <ada@example.com>', to: [], sent_at: 1_700_000_000 - uid, is_read: true, is_flagged: false,
  has_attachments: false, message_id: `<${uid}@x>`, flags: [], ...extra,
});
const hit = (id: string, title: string) => ({ id, title, path: id, snippet: { parts: [{ text: 'the ', hit: false }, { text: 'trip', hit: true }] } });

async function show(url: string, routes: Record<string, RouteResponse> = {}) {
  const requests = mockRequests({
    'GET /api/notices': [], 'GET /api/user': user, 'GET /api/wiki/encrypted': [],
    'GET /api/contacts': { addressbooks: [], contacts: [contact('c1', 'Bob', { org: 'Trip Ltd' }), contact('c2', 'Tripp Ada'), contact('c3', 'Carl')] },
    'GET /api/tasks': [task('t0', 'Trip done', { status: 'completed' }), task('t1', 'Pack', { description: 'for the **trip**' }), task('t2', 'Other')],
    'GET /api/search': [event],
    'GET /api/email/search': (call) => {
      const q = new URL(call.url, 'http://x').searchParams, from = Number(q.get('cursor_rowid') ?? 0), n = Number(q.get('limit'));
      return { messages: Array.from({ length: Math.min(n, 60 - from) }, (_, i) => mail(from + i + 1)), has_more: from + n < 60 };
    },
    'GET /wiki-api/admin/api/spaces': { items: [{ id: 'home', name: '', personal: true }, { id: 's1', name: 'Family', personal: false }] },
    'GET /wiki-api/admin/api/search': (call) => (call.url.includes('space=s1') ? { items: [hit('f1', 'Family trip')] } : { items: [hit('p1', 'Lisbon'), hit('p2', 'Porto')] }),
    ...routes,
  });
  const actions = { find, notify: { status: () => ({ supported: false, permission: 'default', enabled: false }), toggle: async (s: unknown) => s } };
  const r = await render(page, { ...app, messages, requests, actions, helpers, streams: { '/api/events/stream': mockStream() }, url });
  await r.settle();
  return { ...r, requests };
}

const sections = (root: HTMLElement) => Object.fromEntries([...root.querySelectorAll('main section')].map((s) =>
  [s.querySelector('h2')!.textContent, [...s.querySelectorAll('.find-row strong')].map((t) => t.textContent)]));
const asked = (requests: { calls: { path: string }[] }) => new Set(requests.calls.map((c) => c.path));

test('nothing is asked for before there is something to search for', async () => {
  const { root, requests } = await show('/find/?q=t');
  expect(root.querySelector('main [role=status]')!.textContent).toContain('at least two letters');
  expect([...asked(requests)].filter((p) => /search|contacts|\/tasks$/.test(p))).toEqual([]);
});

test('finds a few of everything, each a link to it', async () => {
  const { root } = await show('/find/?q=%20trip%20');
  expect(sections(root)).toEqual({
    Contacts: ['Tripp Ada', 'Bob'],                  // the name first, then the organization
    Wiki: ['Lisbon', 'Family trip', 'Porto'],         // the best of each wiki first
    Tasks: ['Pack', 'Trip done'],                     // open ones first
    Calendar: ['Trip planning'],
    Mail: ['Trip 1', 'Trip 2', 'Trip 3', 'Trip 4', 'Trip 5'],
  });
  const hrefs = [...root.querySelectorAll('.find-row')].map((a) => a.getAttribute('href'));
  expect(hrefs).toContain('/contacts/?contact=acc%7C%2Fab%2F%7Cc2');
  expect(hrefs).toContain('/wiki/?space=s1&path=f1');
  expect(hrefs).toContain('/tasks/?uid=t1');
  expect(hrefs).toContain('/calendar/?uid=e%261');
  expect(hrefs).toContain('/mail/?account_id=m&mailbox=INBOX&uid=1');
  expect(root.querySelector('mark')!.textContent).toBe('trip');
  expect([...root.querySelectorAll('main section header a')].map((a) => a.getAttribute('href'))).toEqual(['/find/?q=trip&in=mail']);
});

test('one part alone: all of it, and nothing else is searched', async () => {
  const { root, requests, settle } = await show('/find/?q=trip&in=mail');
  expect([asked(requests).has('/api/search'), asked(requests).has('/wiki-api/admin/api/search')]).toEqual([false, false]);
  expect(Object.keys(sections(root))).toEqual(['Mail']);
  expect(root.querySelectorAll('.find-row').length).toBe(50);
  root.querySelector<HTMLButtonElement>('main button[data-tm-variant=outline]')!.click();
  await settle();
  expect(root.querySelectorAll('.find-row').length).toBe(60);
  expect(root.querySelector('main button[data-tm-variant=outline]')).toBeNull();
});

test('what cannot be searched is said, and leaves the rest', async () => {
  const { root } = await show('/find/?q=trip', {
    'GET /wiki-api/admin/api/search': (call) => (call.url.includes('space=s1') ? new Response('{}', { status: 500 }) : { items: [hit('p1', 'Lisbon')] }),
    'GET /api/wiki/encrypted': [{ space: 'x1', name: 'Diary', role: 'owner', renew: false }],
  });
  expect(root.querySelector('main [role=alert]')!.textContent).toContain('Not everything could be searched');
  expect(sections(root)['Wiki']).toEqual(['Lisbon']);
  expect(root.querySelector('.find-sealed')!.textContent).toBe('Diary');
});

test('typing searches, replacing the entry; the arrows go through the results', async () => {
  const { root, settle, url } = await show('/find/');
  const field = root.querySelector<HTMLInputElement>('#find-field')!;
  field.value = 'trip';
  field.dispatchEvent(new Event('input', { bubbles: true }));
  await settle();
  expect(new URL(url()).search).toBe('?q=trip');
  expect(Object.keys(sections(root)).length).toBe(5);

  const { root: found } = await show('/find/?q=trip');
  const at = (key: string) => document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }));
  found.querySelector<HTMLInputElement>('#find-field')!.focus();
  at('ArrowDown'); at('ArrowDown');
  expect(document.activeElement!.querySelector('strong')!.textContent).toBe('Bob');
  at('ArrowUp'); at('ArrowUp');
  expect((document.activeElement as HTMLElement).id).toBe('find-field');
});
