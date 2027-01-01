import * as wikiNote from '../src/actions/wiki-note.ts';
import { afterEach, beforeEach, expect, test } from 'vitest';
import { configure } from '@tiaforge-ui/sinter';
import { messages } from '../src/test-messages.ts';
import { render, mockRequests, mockStream, type RouteResponse } from '@tiaforge-ui/sinter/testing';
import * as helpers from '../src/sinter.helpers.ts';
import page from './index.html?raw';
import { app, noteLinks } from '../src/test-components.ts';
import '../src/test-dom.ts';                 // jsdom: dialogs, popovers, commandfor


const user = { display_name: 'Demo User', has_settings: true, has_caldav: true, oidc_enabled: false, map_url: '', wiki_max_file_mb: 1024 };
const cal = (href: string, name: string, is_active = true) => ({ account_id: 'acc', href: `/cal/${href}/`, name, color: '#3a3', is_active, has_events: true, has_tasks: true });
const calendars = [cal('work', 'Work'), cal('home', 'Home'), cal('old', 'Old', false)];
const event = (uid: string, summary: string, href: string, dtstart: string, extra: object = {}) => ({
  account_id: 'acc', uid, time_range: '', summary, color: '#3a3', dtstart, dtend: '', is_all_day: true, tz: '', location: '',
  description: '', is_recurring: false, recurrence: null, calendar_href: `/cal/${href}/`, master_dtstart: '', alarms: [], attendees: [], organizer: '', server_tells: false, ...extra,
});
const standup = event('s1', 'Standup', 'work', '2026-11-09', {
  is_recurring: true, recurrence: { freq: 'WEEKLY', interval: 1, by_day: ['MO'] }, location: 'Room 1', description: 'Daily',
  attendees: [{ cn: 'Ada', email: 'ada@example.com', partstat: 'ACCEPTED' }],
});
const dinner = event('d1', 'Dinner', 'home', '2026-11-12');


beforeEach(() => configure({ confirm: () => true, urlSchemes: ['geo:'] }));
afterEach(() => configure({ confirm: null as never, urlSchemes: [] }));

async function show(routes: Record<string, RouteResponse> = {}, url?: string) {
  const requests = mockRequests({
    'GET /api/notices': [], 'GET /api/user': user,
    'GET /api/calendars': calendars,
    'GET /api/linked-pages': [],
    'GET /api/email/identities': { identities: [] },
    'GET /api/caldav/accounts': { accounts: [{ account_id: 'acc', display_name: 'Demo' }] },
    'GET /api/search': (call) => {
      const cals = new URL(call.url, 'http://x').searchParams.getAll('cal');
      return [standup, dinner].filter((e) => !cals.length || cals.includes(`acc\0${e.calendar_href}`));
    },
    'GET /api/contacts': { addressbooks: [], contacts: [] },
    ...routes,
  });
  const actions = { ...noteLinks,
    wikiNote,
    notify: { status: () => ({ supported: false, permission: 'default', enabled: false }), toggle: async (s: unknown) => s },
    share: { native: () => false, prepare: async () => null, send: async () => {}, download: async () => {}, email: async () => {} },
    maps: { open: async () => {} },
  };
  const r = await render(page, { ...app,
    messages, requests, actions, helpers, streams: { '/api/events/stream': mockStream() }, url,
  });
  await r.settle();
  return { ...r, requests };
}

function type(input: HTMLInputElement | HTMLSelectElement, value: string) {
  input.value = value;
  input.dispatchEvent(new Event(input instanceof HTMLSelectElement ? 'change' : 'input', { bubbles: true }));
}

async function search(root: HTMLElement, settle: () => Promise<void>, q: string) {
  type(root.querySelector<HTMLInputElement>('main input[type=search]')!, q);
  root.querySelector<HTMLFormElement>('main form')!.requestSubmit();
  await settle();
}

const titles = (root: HTMLElement) => [...root.querySelectorAll('.search-result strong')].map((s) => s.textContent);

test('searches every calendar in one request, newest first', async () => {
  const { root, settle, requests, url } = await show();
  expect(root.querySelector('button[popovertarget=search-calendars]')!.textContent).toBe('Calendars');
  await search(root, settle, ' din ');
  const urls = requests.calls.filter((c) => c.path === '/api/search').map((c) => c.url);
  expect(urls).toEqual(['/api/search?q=din']); // no calendar checked: all of them
  expect(new URL(url()).search).toBe('?q=din');
  expect(titles(root)).toEqual(['Dinner', 'Standup']);
  expect(root.querySelector('.search-result small[data-tm-caption]')!.textContent).toBe('Home');
});

test('the calendar menu and the period narrow the search, at once when one is shown', async () => {
  const { root, settle, flush, requests, url } = await show();
  const boxes = root.querySelectorAll<HTMLInputElement>('#search-calendars input[type=checkbox]');
  expect([...boxes].map((b) => b.checked)).toEqual([false, false, false]);
  boxes[0]!.click();
  await flush();
  expect(root.querySelector('button[popovertarget=search-calendars]')!.textContent).toBe('Calendars (1/3)');
  // the period: two days picked in <alloy-range>'s calendar (it opens on today's month) go into the URL with
  // navigate(), which the page follows in place
  // (<alloy-range> adds them to the browser's own URL, which render() leaves alone)
  history.replaceState(null, '', new URL(url()).pathname + new URL(url()).search);
  const ym = new Date().toISOString().slice(0, 7);
  root.querySelector<HTMLButtonElement>('.alloy-range button[aria-haspopup]')!.click();
  await flush();
  root.querySelector<HTMLButtonElement>(`.alloy-range [data-al-day="${ym}-16"]`)!.click();
  root.querySelector<HTMLButtonElement>(`.alloy-range [data-al-day="${ym}-10"]`)!.click();
  await settle();
  const period = new URL(url()).searchParams;
  expect([period.get('start'), period.get('end')]).toEqual([`${ym}-10`, `${ym}-16`]);
  expect(requests.calls.filter((c) => c.path === '/api/search')).toHaveLength(0); // no words yet: no search
  await search(root, settle, 'dinner');
  expect(requests.calls.at(-1)!.url).toBe(`/api/search?q=dinner&start=${ym}-10&end=${ym}-16&cal=acc%00%2Fcal%2Fwork%2F`);
  expect(titles(root)).toEqual(['Standup']);
  expect(new URL(url()).searchParams.getAll('cal')).toEqual(['acc\0/cal/work/']);
  boxes[0]!.click(); // none checked again: every calendar, at once
  await settle();
  expect(requests.calls.at(-1)!.url).toBe(`/api/search?q=dinner&start=${ym}-10&end=${ym}-16`);
  expect(Object.fromEntries(new URL(url()).searchParams)).toEqual({ q: 'dinner', start: `${ym}-10`, end: `${ym}-16` });
});

test('a reload shows the search in the URL again, its period and calendars', async () => {
  const { root, requests } = await show({}, '/search/?q=din&start=2026-11-01&end=2026-11-30&cal=' + encodeURIComponent('acc\0/cal/home/'));
  expect(requests.calls.filter((c) => c.path === '/api/search').map((c) => c.url)).toEqual(['/api/search?q=din&start=2026-11-01&end=2026-11-30&cal=acc%00%2Fcal%2Fhome%2F']);
  expect(root.querySelector<HTMLInputElement>('main input[type=search]')!.value).toBe('din');
  expect(root.querySelector('.alloy-range button[aria-haspopup]')!.textContent).toBe('Nov 1, 2026 – Nov 30, 2026');
  expect([...root.querySelectorAll<HTMLInputElement>('#search-calendars input[type=checkbox]')].map((b) => b.checked)).toEqual([false, true, false]);
});

test('a new search keeps the last results, dimmed, with a bar, until its own arrive', async () => {
  const { root, settle, flush } = await show();
  await search(root, settle, 'din');
  type(root.querySelector<HTMLInputElement>('main input[type=search]')!, 'standup');
  root.querySelector<HTMLFormElement>('main form')!.requestSubmit();
  await flush();
  expect(titles(root)).toEqual(['Dinner', 'Standup']);
  expect(root.querySelector('main ul.search-results')!.getAttribute('aria-busy')).toBe('true');
  expect(root.querySelector('.search-progress progress')).not.toBeNull();
  await settle();
  expect(root.querySelector('main ul.search-results')!.getAttribute('aria-busy')).toBe(null);
  expect(root.querySelector('.search-progress progress')).toBeNull();
});


test('a result opens the detail; edit this instance fills the form; saving posts the form and searches again', async () => {
  const { root, settle, flush, requests } = await show({ 'POST /api/event': '' });
  await search(root, settle, 'standup');
  root.querySelectorAll<HTMLButtonElement>('.search-result')[1]!.click();
  await settle();
  const detail = root.querySelector<HTMLDialogElement>('#event-detail')!;
  expect(detail.open).toBe(true);
  expect(detail.querySelector('h2')!.textContent).toBe('Standup');
  expect([...detail.querySelectorAll('dt')].map((d) => d.textContent)).toEqual(['Time', 'Location', 'Repeats', 'Description', 'Attendees']);
  expect(detail.querySelector('[data-tm-badge]')!.getAttribute('data-tm-tone')).toBe('success');

  detail.querySelectorAll<HTMLButtonElement>('#event-edit-choice button')[1]!.click();
  await flush();
  const form = root.querySelector<HTMLDialogElement>('#event-form')!;
  expect(detail.open).toBe(false);
  expect(form.open).toBe(true);
  expect(form.querySelector<HTMLInputElement>('input[type=text]')!.value).toBe('Standup');
  expect([...form.querySelectorAll('small[data-tm-muted]')].map((e) => e.textContent)).toContain('Repeat settings apply to the whole series.');

  type(form.querySelector<HTMLInputElement>('input[type=text]')!, 'Standup (moved)');
  const before = requests.calls.length;
  form.querySelector('form')!.requestSubmit();
  await settle();
  const post = requests.calls.find((c) => c.method === 'POST')!;
  const body = new URLSearchParams(String(post.body));
  expect(body.get('summary')).toBe('Standup (moved)');
  expect(body.get('scope')).toBe('this_instance');
  expect(body.get('calendar_href')).toBe('/cal/work/');
  expect(form.open).toBe(false);
  expect(requests.calls.slice(before).filter((c) => c.path === '/api/search')).toHaveLength(1);
});

test('a refused save shows the server message in the form', async () => {
  const { root, settle, flush } = await show({ 'POST /api/event': { status: 400, body: 'Missing account_id' } });
  await search(root, settle, 'dinner');
  root.querySelector<HTMLButtonElement>('.search-result')!.click();
  await settle();
  root.querySelector<HTMLButtonElement>('#event-detail .event-edit')!.click();
  await flush();
  const form = root.querySelector<HTMLDialogElement>('#event-form')!;
  form.querySelector('form')!.requestSubmit();
  await settle();
  expect(form.open).toBe(true);
  expect(form.querySelector('[role=alert]')!.textContent).toBe('Missing account_id');
});

test('no results says so', async () => {
  const { root, settle } = await show({ 'GET /api/search': [] });
  await search(root, settle, 'nothing');
  expect(root.querySelector('main p[data-tm-muted]')!.textContent).toBe('No events found.');
});

test('belongs to the calendar: marked there in the rail, with a way back', async () => {
  const { root } = await show();
  expect(root.querySelector('nav[data-tm-rail] a[aria-current="page"]')!.getAttribute('href')).toBe('/calendar/');
  expect(root.querySelector('main a[href="/calendar/"]')!.getAttribute('aria-label')).toBe('Back to calendar');
});

test("an event's detail lists the wiki pages that link to it", async () => {
  const { root, settle, requests } = await show({ 'GET /api/linked-pages': [{ id: 'p', space: '', wiki: '', title: 'Dinner plans', path: 'dinner', changed: '' }] });
  await search(root, settle, 'din');
  expect(requests.calls.some((c) => c.path === '/api/linked-pages')).toBe(false);
  root.querySelector<HTMLElement>('.search-result')!.click();
  await settle();
  expect([...root.querySelectorAll('#event-detail .event-pages a')].map((a) => [a.textContent, a.getAttribute('href')])).toEqual([['Dinner plans', '/wiki/?path=dinner']]);
  expect(requests.calls.filter((c) => c.path === '/api/linked-pages').map((c) => c.url)).toEqual([`/api/linked-pages?kind=event&id=${encodeURIComponent(dinner.uid)}`]);
});
