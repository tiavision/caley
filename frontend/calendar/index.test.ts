import * as wikiNote from '../src/actions/wiki-note.ts';
import { m } from '@tiaforge-ui/sinter/messages';
import { messages } from '../src/test-messages.ts';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { configure } from '@tiaforge-ui/sinter';
import { render, mockRequests, mockStream, memoryStorage, type RouteResponse } from '@tiaforge-ui/sinter/testing';
import * as helpers from '../src/sinter.helpers.ts';
import '../src/islands/common.ts';                 // data-shortcut keys
import { threadRows } from '../src/lib/thread.ts';
import page from './index.html?raw';
import { app, noteLinks } from '../src/test-components.ts';
import '../src/test-dom.ts';                 // jsdom: dialogs, popovers, commandfor

const NOW = new Date(2026, 10, 11, 12, 0); // Wednesday, Nov 11 2026

const user = { display_name: 'Demo User', has_settings: true, has_caldav: true, oidc_enabled: false, map_url: '', wiki_max_file_mb: 1024 };
const calendars = [{ account_id: 'acc', href: '/cal/work/', name: 'Work', color: '#3a3', is_active: true, has_events: true, has_tasks: true, read_only: false, server_read_only: false }];
const event = (uid: string, summary: string, dtstart: string, extra: object = {}) => ({
  account_id: 'acc', uid, time_range: '', summary, color: '#3a3', dtstart, dtend: '', is_all_day: true, tz: '', location: '',
  description: '', is_recurring: false, recurrence: null, calendar_href: '/cal/work/', master_dtstart: '', alarms: [], attendees: [], organizer: '', server_tells: false,
  start_date: dtstart.slice(0, 10), end_date: dtstart.slice(0, 10), read_only: false, ...extra,
});
const days = (start: string, events: Record<string, ReturnType<typeof event>[]>, n = 7) => Array.from({ length: n }, (_, i) => {
  const d = new Date(start + 'T00:00:00');
  d.setDate(d.getDate() + i);
  const iso = helpers.localDateIso(d);
  return { date_iso: iso, day_name: '', is_today: false, events: events[iso] ?? [] };
});
const lunch = event('l1', 'Lunch', '2026-11-11');
const grid = (month: string) => ({
  month, month_name: month === '2026-11' ? 'November' : 'December', month_number: Number(month.slice(5)), year: 2026,
  prev_month: '2026-10', next_month: '2026-12',
  days: Array.from({ length: 35 }, (_, i) => {
    const d = new Date(2026, 9, 26 + i);
    return { day_number: d.getDate(), date_str: helpers.localDateIso(d), is_current_month: d.getMonth() === 10, event_colors: [] };
  }),
});


beforeEach(() => configure({ confirm: () => true, urlSchemes: ['geo:'] }));
afterEach(() => configure({ confirm: null as never, urlSchemes: [] }));

async function show(routes: Record<string, RouteResponse> = {}, storage = memoryStorage(), url?: string, settled = true) {
  const requests = mockRequests({
    'GET /api/notices': [], 'GET /api/user': user,
    'GET /api/calendars': calendars,
    'GET /api/linked-pages': [],
    'GET /api/email/identities': { identities: [] },
    'GET /api/caldav/accounts': { accounts: [{ account_id: 'acc', display_name: 'Demo', sort_order: 0, calendars: [{ account_id: 'acc', href: '/cal/work/', name: 'Work', color: null, is_active: true, has_events: true, has_tasks: true }], addressbooks: [] }] },
    'GET /api/events': (call) => {
      const q = new URL(call.url, 'http://x').searchParams;
      const n = Math.round((Date.parse(q.get('end')!) - Date.parse(q.get('start')!)) / 86400000) + 1;
      return days(q.get('start')!, { '2026-11-11': [lunch] }, n);
    },
    'GET /api/calendar': (call) => grid(new URL(call.url, 'http://x').searchParams.get('month')!),
    'GET /api/calendar/event-emails': [],
    'GET /api/contacts': { addressbooks: [], contacts: [] },
    'GET /api/tasks/days': [],
    ...routes,
  });
  const stream = mockStream();
  const actions = { ...noteLinks,
    wikiNote,
    notify: { status: () => ({ supported: false, permission: 'default', enabled: false }), toggle: async (s: unknown) => s },
    share: { native: () => false, prepare: async () => null, send: async () => {}, download: async () => {}, email: async () => {} },
    maps: { open: async () => {} },
    ics: { preview: async () => [], run: async () => ({ imported: 0, errors: 0, calendar: '' }) },
  };
  const r = await render(page, { ...app,
    messages, requests, actions, helpers, now: NOW, storage, locale: 'en', streams: { '/api/events/stream': stream }, url,
  });
  if (settled) await r.settle();
  return { ...r, requests, stream, storage };
}

const key = (target: Element, k: string) => target.dispatchEvent(new KeyboardEvent('keydown', { key: k, shiftKey: k !== k.toLowerCase(), bubbles: true }));
// The range as shown on a wide toolbar (month view: the long month name; phones show the short one, calendar.scss),
// thin spaces (Intl's, around the dash) as plain ones.
const range = (root: HTMLElement) => (root.querySelector('.cal-range .cal-long') ?? root.querySelector('.cal-range'))!.textContent.replace(/\s/g, ' ');

test('shows the current week; n, p and t move it', async () => {
  const { root, settle, requests } = await show();
  expect(range(root)).toBe('Nov 9 – 15');
  expect(requests.calls.find((c) => c.path === '/api/events')!.url).toMatch(/^\/api\/events\?start=2026-11-09&end=2026-11-15&tz=/);
  expect([...root.querySelectorAll('.week .event-trigger span')].map((s) => s.textContent)).toEqual(['Lunch']);
  expect(root.querySelector('.day[data-date="2026-11-11"] .day-heading')!.getAttribute('aria-current')).toBe('date');
  expect(root.querySelector('.day[data-date="2026-11-09"]')!.classList.contains('past')).toBe(true);

  key(root, 'n');
  await settle();
  expect(range(root)).toBe('Nov 16 – 22');
  key(root, 'P');
  await settle();
  expect(range(root)).toBe('Oct 19 – 25');
  key(root, 't');
  await settle();
  expect(range(root)).toBe('Nov 9 – 15');
});

test('the heading opens a calendar: the week filled, a dot per calendar with events; a day picked goes to its week', async () => {
  const { root, settle, requests } = await show({
    'GET /api/calendar': (call) => {
      const g = grid(new URL(call.url, 'http://x').searchParams.get('month')!);
      return { ...g, days: g.days.map((d) => (d.date_str === '2026-11-11' ? { ...d, event_colors: ['#3a3', '#c33'] } : d)) };
    },
  });
  const heading = root.querySelector<HTMLButtonElement>('.cal-toolbar button.cal-range')!;
  expect(heading.getAttribute('aria-haspopup')).toBe('dialog');
  heading.click();
  await settle();
  expect(heading.getAttribute('aria-expanded')).toBe('true');
  expect(requests.calls.some((c) => c.path === '/api/calendar' && c.url.includes('month=2026-11'))).toBe(true);
  const day = (iso: string) => root.querySelector<HTMLButtonElement>(`.alloy-day [data-al-day="${iso}"]`)!;
  expect(day('2026-11-12').classList.contains('between')).toBe(true);                   // the week shown, filled
  expect(root.querySelector('.alloy-day th')!.getAttribute('abbr')).toBe('Monday');      // the page's Monday weeks
  expect([...day('2026-11-11').querySelectorAll<HTMLElement>('.al-dot')].map((d) => d.style.getPropertyValue('--al-mark'))).toEqual(['#3a3', '#c33']);
  day('2026-11-19').click();
  await settle();
  expect(range(root)).toBe('Nov 16 – 22');
  expect(heading.getAttribute('aria-expanded')).toBe('false');
});

test('Shift+N/P move four weeks with the focus in the week grid; the arrows stay the grid\'s', async () => {
  const { root, settle } = await show({
    'GET /api/events': (call) => days(new URL(call.url, 'http://x').searchParams.get('start')!, {
      '2026-11-11': [lunch], '2026-11-12': [event('v060-d1', 'v060-Dinner', '2026-11-12')],
      '2026-12-09': [event('v060-l2', 'v060-Later', '2026-12-09')],
    }),
  });
  const press = (target: Element, k: string, shiftKey = false) =>
    target.dispatchEvent(new KeyboardEvent('keydown', { key: k, shiftKey, bubbles: true, cancelable: true }));
  const chip = (summary: string) => [...root.querySelectorAll<HTMLButtonElement>('.week .event-trigger')].find((b) => b.textContent!.includes(summary))!;

  chip('Lunch').focus();
  expect(press(chip('Lunch'), 'ArrowRight')).toBe(false);          // taken by the grid: the next chip
  await settle();
  expect(document.activeElement).toBe(chip('v060-Dinner'));
  expect(range(root)).toBe('Nov 9 – 15');

  press(chip('v060-Dinner'), 'N', true);                            // not the grid's: the page moves four weeks
  await settle();
  expect(range(root)).toBe('Dec 7 – 13');
  press(chip('v060-Later'), 'P', true);
  await settle();
  expect(range(root)).toBe('Nov 9 – 15');
});

test('the month view shows the month grid, and is remembered across reloads', async () => {
  const first = await show();
  first.root.querySelector<HTMLInputElement>('input[name=cal-view][value=month]')!.click();
  await first.settle();
  expect(range(first.root)).toBe('November 2026');
  expect(first.root.querySelectorAll('.month-cell')).toHaveLength(42);
  expect(first.root.querySelector('.month-cell[data-date="2026-11-11"] .chip-text')!.textContent).toBe('Lunch');
  await first.window('pagehide');

  const second = await show({}, first.storage);
  expect(range(second.root)).toBe('November 2026');
  expect(second.root.querySelectorAll('.month-cell')).toHaveLength(42);
  expect(second.root.querySelector<HTMLInputElement>('input[name=cal-view]:checked')!.value).toBe('month');
});

test('an .ics file dropped on the calendar opens the import with it; another file is not taken', async () => {
  const { root, settle } = await show();
  const drop = (file: File) => {
    const e = new Event('drop', { bubbles: true, cancelable: true });
    Object.defineProperty(e, 'dataTransfer', { value: { types: ['Files'], files: [file] } });
    root.querySelector('.cal .week')!.dispatchEvent(e);
    return e;
  };
  drop(new File(['x'], 'photo.png', { type: 'image/png' }));
  await settle();
  expect(root.querySelector<HTMLDialogElement>('#import-ics')!.open).toBe(false);
  expect(drop(new File(['BEGIN:VCALENDAR'], 'party.ics', { type: 'text/calendar' })).defaultPrevented).toBe(true);
  await settle();
  expect(root.querySelector<HTMLDialogElement>('#import-ics')!.open).toBe(true);
  expect(root.querySelector('#import-ics')!.textContent).toContain('party.ics');
});

test('an event dragged onto another day is saved there, its time kept; its own day refuses it', async () => {
  const { root, settle, requests } = await show({ 'POST /api/event': { uid: 'l1' } });
  const chip = root.querySelector<HTMLElement>('.day[data-date="2026-11-11"] .event-trigger')!;
  const key = chip.getAttribute('data-al-drag')!;
  expect(root.querySelector('.day[data-date="2026-11-13"]')!.getAttribute('data-al-drop')).toBe('2026-11-13');
  // what <alloy-drop> emits for a drag: lift (the chip's key), then move onto a day
  const drop = root.querySelector('.alloy-drop')!;
  const drag = async (target: string) => {
    drop.dispatchEvent(new CustomEvent('lift', { detail: key, bubbles: true, cancelable: true }));
    await settle(); // the pointer moves a while before it is let go
    drop.dispatchEvent(new CustomEvent('move', { detail: { key, target }, bubbles: true, cancelable: true }));
  };
  drop.dispatchEvent(new CustomEvent('lift', { detail: key, bubbles: true, cancelable: true }));
  await settle();
  expect(root.querySelector('.day[data-date="2026-11-11"]')!.getAttribute('aria-disabled')).toBe('true'); // its own day refuses it
  expect(root.querySelector('.day[data-date="2026-11-13"]')!.getAttribute('aria-disabled')).toBeNull();
  drop.dispatchEvent(new CustomEvent('cancel', { detail: key, bubbles: true, cancelable: true }));
  await drag('2026-11-13');
  await settle();
  const saves = requests.calls.filter((c) => c.method === 'POST' && c.path === '/api/event');
  expect(saves).toHaveLength(1);
  const body = new URLSearchParams(String(saves[0]!.body));
  expect([body.get('uid'), body.get('date'), body.get('summary'), body.get('scope')]).toEqual(['l1', '2026-11-13', 'Lunch', 'series']);
  expect(requests.calls.slice(requests.calls.indexOf(saves[0]!)).some((c) => c.path === '/api/events')).toBe(true); // the week reloads
});

test('a first visit starts in the week view', async () => {
  const { root } = await show();
  expect(range(root)).toBe('Nov 9 – 15');
  expect(root.querySelectorAll('.month-cell')).toHaveLength(0);
});

test('a new event goes to the day of its + button; saving reloads the week', async () => {
  const { root, settle, flush, requests } = await show({ 'POST /api/event': '' });
  root.querySelector<HTMLButtonElement>('.day[data-date="2026-11-12"] .day-add')!.click();
  await flush();
  const form = root.querySelector<HTMLDialogElement>('#event-form')!;
  expect(form.open).toBe(true);
  expect(form.querySelector<HTMLInputElement>('input[type=date]')!.value).toBe('2026-11-12');
  const summary = form.querySelector<HTMLInputElement>('input[type=text]')!;
  summary.value = 'Dentist';
  summary.dispatchEvent(new Event('input', { bubbles: true }));
  const before = requests.calls.length;
  form.querySelector('form')!.requestSubmit();
  await settle();
  const body = new URLSearchParams(String(requests.calls.find((c) => c.method === 'POST')!.body));
  expect([body.get('summary'), body.get('date'), body.get('is_all_day'), body.get('calendar_href')]).toEqual(['Dentist', '2026-11-12', 'true', '/cal/work/']);
  expect(form.open).toBe(false);
  expect(requests.calls.slice(before).some((c) => c.path === '/api/events')).toBe(true);
});

test('a save refused as uid_exists (a move into a calendar holding the event) says so; other errors show their text', async () => {
  let answer: RouteResponse = { status: 409, body: { error: 'uid_exists' } };
  const { root, settle, flush } = await show({ 'POST /api/event': () => answer });
  root.querySelector<HTMLButtonElement>('.day[data-date="2026-11-12"] .day-add')!.click();
  await flush();
  const form = root.querySelector<HTMLDialogElement>('#event-form')!;
  const summary = form.querySelector<HTMLInputElement>('input[type=text]')!;
  summary.value = 'Dentist';
  summary.dispatchEvent(new Event('input', { bubbles: true }));
  form.querySelector('form')!.requestSubmit();
  await settle();
  expect(form.open).toBe(true);
  expect(form.querySelector('[role=alert]')!.textContent).toBe(m.event_uidExists());
  answer = { status: 409, body: 'Failed to save event: it changed on the server meanwhile; try again' };
  form.querySelector('form')!.requestSubmit();
  await settle();
  expect(form.querySelector('[role=alert]')!.textContent).toBe('Failed to save event: it changed on the server meanwhile; try again');
});

test('an event of several days: a new start date moves its end along; an end before the start is refused', async () => {
  const { root, settle, flush, requests } = await show({ 'POST /api/event': '' });
  root.querySelector<HTMLButtonElement>('.day[data-date="2026-11-12"] .day-add')!.click();
  await flush();
  const form = root.querySelector<HTMLDialogElement>('#event-form')!;
  const [start, end] = form.querySelectorAll<HTMLInputElement>('input[type=date]');
  const set = async (input: HTMLInputElement, value: string) => {
    input.value = value;
    input.dispatchEvent(new Event('input', { bubbles: true }));
    input.dispatchEvent(new Event('change', { bubbles: true }));
    await settle();
  };
  expect([start!.value, end!.value]).toEqual(['2026-11-12', '2026-11-12']);
  await set(end!, '2026-11-14');
  await set(start!, '2026-11-20');
  expect(end!.value).toBe('2026-11-22');
  await set(end!, '2026-11-19');
  expect(form.querySelector('[role=alert]')!.textContent).toBe(m.event_endsBeforeStart());
  expect(form.querySelector<HTMLButtonElement>('button[type=submit]')!.disabled).toBe(true);
  await set(end!, '2026-11-21');
  expect(form.querySelector('[role=alert]')).toBeNull();
  const summary = form.querySelector<HTMLInputElement>('input[type=text]')!;
  summary.value = 'Trip';
  summary.dispatchEvent(new Event('input', { bubbles: true }));
  form.querySelector('form')!.requestSubmit();
  await settle();
  const body = new URLSearchParams(String(requests.calls.find((c) => c.method === 'POST')!.body));
  expect([body.get('date'), body.get('end_date'), body.get('is_all_day')]).toEqual(['2026-11-20', '2026-11-21', 'true']);
});

test('the form: a late start ends the next day; a start after a given end is refused; all day keeps the days', async () => {
  const { root, settle, flush } = await show();
  root.querySelector<HTMLButtonElement>('.day[data-date="2026-11-12"] .day-add')!.click();
  await flush();
  const form = root.querySelector<HTMLDialogElement>('#event-form')!;
  const set = async (input: HTMLInputElement, value: string | boolean) => {
    if (typeof value === 'boolean') input.checked = value; else input.value = value;
    input.dispatchEvent(new Event('input', { bubbles: true }));
    input.dispatchEvent(new Event('change', { bubbles: true }));
    await settle();
  };
  const allDay = form.querySelector<HTMLInputElement>('input[role=switch]')!;
  await set(allDay, false);
  const [start, end] = form.querySelectorAll<HTMLInputElement>('input[type=time]');
  const endDate = () => form.querySelectorAll<HTMLInputElement>('input[type=date]')[1]!.value;
  await set(start!, '23:45');
  expect([end!.value, endDate()]).toEqual(['00:15', '2026-11-13']);
  expect(form.querySelector('[role=alert]')).toBeNull();
  // corrected: the end the form filled in follows
  await set(start!, '10:00');
  expect([end!.value, endDate()]).toEqual(['10:30', '2026-11-12']);
  await set(start!, '23:45');
  // all day: an end just past midnight is still one day; back to times, the next day again
  await set(allDay, true);
  expect(endDate()).toBe('2026-11-12');
  await set(allDay, false);
  expect(endDate()).toBe('2026-11-13');
  // a given end: a later start is refused, not moved to the next day
  const [, endField] = form.querySelectorAll<HTMLInputElement>('input[type=date]');
  await set(endField!, '2026-11-12');
  const [start2, end2] = form.querySelectorAll<HTMLInputElement>('input[type=time]');
  await set(start2!, '10:00');
  await set(end2!, '11:00');
  await set(start2!, '14:00');
  expect([end2!.value, endDate()]).toEqual(['11:00', '2026-11-12']);
  expect(form.querySelector('[role=alert]')!.textContent).toBe(m.event_endsBeforeStart());
});

test('an event of several days dragged by a later chip moves by as many days as the chip; that chip\'s day refuses it', async () => {
  const away = event('a1', 'Away', '2026-11-10', { dtend: '2026-11-13', start_date: '2026-11-10', end_date: '2026-11-12' });
  const { root, settle, requests } = await show({
    'POST /api/event': '',
    'GET /api/events': (call) => {
      const q = new URL(call.url, 'http://x').searchParams;
      const n = Math.round((Date.parse(q.get('end')!) - Date.parse(q.get('start')!)) / 86400000) + 1;
      return days(q.get('start')!, { '2026-11-10': [away], '2026-11-11': [away], '2026-11-12': [away] }, n);
    },
  });
  const key = root.querySelector('.day[data-date="2026-11-12"] .event-trigger')!.getAttribute('data-al-drag')!;
  const drop = root.querySelector('.alloy-drop')!;
  drop.dispatchEvent(new CustomEvent('lift', { detail: key, bubbles: true, cancelable: true }));
  await settle();
  expect(root.querySelector('.day[data-date="2026-11-12"]')!.getAttribute('aria-disabled')).toBe('true');
  expect(root.querySelector('.day[data-date="2026-11-10"]')!.getAttribute('aria-disabled')).toBeNull();
  drop.dispatchEvent(new CustomEvent('move', { detail: { key, target: '2026-11-13' }, bubbles: true, cancelable: true }));
  await settle();
  const body = new URLSearchParams(String(requests.calls.find((c) => c.method === 'POST')!.body));
  expect([body.get('date'), body.get('end_date')]).toEqual(['2026-11-11', '2026-11-13']);
});

test('an event of several days has a chip on each of its days, marked as going on', async () => {
  const away = event('a1', 'Away', '2026-11-10', { dtend: '2026-11-13', start_date: '2026-11-10', end_date: '2026-11-12' });
  const { root } = await show({
    'GET /api/events': (call) => {
      const q = new URL(call.url, 'http://x').searchParams;
      const n = Math.round((Date.parse(q.get('end')!) - Date.parse(q.get('start')!)) / 86400000) + 1;
      return days(q.get('start')!, { '2026-11-10': [away], '2026-11-11': [away], '2026-11-12': [away] }, n);
    },
  });
  const chip = (iso: string) => root.querySelector<HTMLButtonElement>(`.day[data-date="${iso}"] .event-trigger`)!;
  expect([chip('2026-11-10').className.includes('span-before'), chip('2026-11-10').className.includes('span-after')]).toEqual([false, true]);
  expect([chip('2026-11-11').className.includes('span-before'), chip('2026-11-11').className.includes('span-after')]).toEqual([true, true]);
  expect([chip('2026-11-12').className.includes('span-before'), chip('2026-11-12').className.includes('span-after')]).toEqual([true, false]);
  expect(chip('2026-11-11').querySelector('small')!.textContent).toBe(m.event_dayOf({ n: '2', total: '3' }));
  // each chip its own place for the arrow keys
  expect(new Set(['2026-11-10', '2026-11-11', '2026-11-12'].map((iso) => chip(iso).dataset.pos)).size).toBe(3);
});

test('leaving the page is refused while the open event form has been edited, with a note; closed, it goes', async () => {
  const { root, settle, flush } = await show();
  const leave = async () => {
    const click = new MouseEvent('click', { bubbles: true, cancelable: true });
    root.querySelector('nav[data-tm-rail] a[href$="/mail/"]')!.dispatchEvent(click);
    await settle();
    return click.defaultPrevented;
  };
  root.querySelector<HTMLButtonElement>('.day[data-date="2026-11-12"] .day-add')!.click();
  await flush();
  const form = root.querySelector<HTMLDialogElement>('#event-form')!;
  expect(await leave()).toBe(false);                                   // nothing typed yet
  const summary = form.querySelector<HTMLInputElement>('input[type=text]')!;
  summary.value = 'Dentist';
  summary.dispatchEvent(new Event('input', { bubbles: true }));
  await settle();
  expect(await leave()).toBe(true);
  expect(form.querySelector('[role=alert]')!.textContent).toBe(m.draft_leave());
  // Escape and a phone's Back ask to close it: refused as well, but not a file picker's `cancel`, which bubbles
  const cancel = (el: Element) => { const e = new Event('cancel', { bubbles: el !== form, cancelable: true }); el.dispatchEvent(e); return e.defaultPrevented; };
  expect(cancel(form)).toBe(true);
  expect(cancel(summary)).toBe(false);
  form.close();
  await settle();
  expect(await leave()).toBe(false);
});

test('a removed event closes its detail; server changes reload the week', async () => {
  const { root, settle, flush, stream, requests } = await show();
  root.querySelector<HTMLButtonElement>('.week .event-trigger')!.click();
  await settle();
  const detail = root.querySelector<HTMLDialogElement>('#event-detail')!;
  expect(detail.open).toBe(true);
  const before = requests.calls.length;
  stream.emit('event_removed', { account_id: 'acc', uid: 'l1', calendar_href: '/cal/work/' });
  await settle();
  expect(detail.open).toBe(false);
  expect(requests.calls.slice(before).some((c) => c.path === '/api/events')).toBe(true);
});

test('the open event is in the URL: Back closes its detail, a reload opens it again, closing it clears the URL', async () => {
  const { root, flush, settle, url, history, back } = await show();
  root.querySelector<HTMLButtonElement>('.week .event-trigger')!.click();
  await settle();
  const detail = root.querySelector<HTMLDialogElement>('#event-detail')!;
  expect(detail.open).toBe(true);
  const param = new URL(url()).searchParams.get('event');
  expect(param).toBe('2026-11-11|acc|/cal/work/|l1|2026-11-11');
  expect(history()).toHaveLength(2);
  await back();
  await settle();
  expect(detail.open).toBe(false);

  // a reload of that URL: the event's day is asked for and its detail opens
  const again = await show({}, memoryStorage(), `/calendar/?event=${encodeURIComponent(param!)}`);
  const reopened = again.root.querySelector<HTMLDialogElement>('#event-detail')!;
  expect(again.requests.calls.some((c) => c.path === '/api/events' && /start=2026-11-11&end=2026-11-11&/.test(c.url))).toBe(true);
  expect(reopened.open).toBe(true);
  expect(reopened.querySelector('h2')!.textContent).toBe('Lunch');
  // closed (no entry of this page before it to go back to): the parameter goes, in this entry
  reopened.close();
  await again.settle();
  expect(new URL(again.url()).searchParams.has('event')).toBe(false);
  expect(again.history()).toHaveLength(1);
});

test('a reload with the day list and an event in the URL opens both; closing the event keeps the day', async () => {
  const param = '2026-11-11|acc|/cal/work/|l1|2026-11-11';
  const { root, settle, url, requests } = await show({}, memoryStorage(), `/calendar/?day=2026-11-11&event=${encodeURIComponent(param)}`);
  const day = root.querySelector<HTMLDialogElement>('#day-events')!, detail = root.querySelector<HTMLDialogElement>('#event-detail')!;
  expect(day.open).toBe(true);
  expect(detail.open).toBe(true);
  expect([...day.querySelectorAll('[data-tm-list] button span')].map((s) => s.textContent)).toEqual(['Lunch']);
  expect(requests.calls.some((c) => c.path === '/api/events' && /start=2026-11-11&end=2026-11-11&/.test(c.url))).toBe(true);
  // closed by the user (no entry of this page before it): its parameter goes in place, the day list stays
  detail.close();
  await settle();
  expect(day.open).toBe(true);
  expect(new URL(url()).searchParams.has('event')).toBe(false);
  expect(new URL(url()).searchParams.get('day')).toBe('2026-11-11');
});

test('an event from a mail opens its conversation', async () => {
  const email = { account_id: 'm', mailbox: 'INBOX', uid: 7, from: 'Ada <ada@example.com>', subject: 'Invite', sent_at: 1 };
  const msg = (uid: number, message_id: string, parent: string | null, from: string) =>
    ({ uid, account_id: 'm', mailbox: 'INBOX', message_id, parent_message_id: parent, from, subject: 'Invite', sent_at: 1, is_read: true });
  const { root, settle, flush } = await show({
    'GET /api/calendar/event-emails': [email],
    'GET /api/email/thread': { messages: [msg(7, 'a', null, 'Ada <ada@example.com>'), msg(8, 'b', 'a', 'Bob <bob@example.com>')] },
    'GET /api/email/thread-events': [{ account_id: 'm', mailbox: 'INBOX', uid: 7, events: [lunch] }],
  });
  root.querySelector<HTMLButtonElement>('.week .event-trigger')!.click();
  await settle();
  root.querySelector<HTMLButtonElement>('#event-detail button[data-tm-icon="list-tree"]')!.click();
  await settle();
  await flush();
  const dialog = root.querySelector<HTMLDialogElement>('#thread-dialog')!;
  expect(dialog.open).toBe(true);
  const rows = [...dialog.querySelectorAll<HTMLElement>('.thread-row')];
  expect(rows.map((r) => [r.style.getPropertyValue('--thread-depth'), r.textContent!.replace(/\s+/g, ' ').trim()])).toEqual([
    ['0', 'Ada Invite Jan 1, 1970'.replace('Jan 1, 1970', rows[0]!.querySelector('small')!.textContent!)],
    ['1', expect.stringContaining('Lunch')],
    ['1', expect.stringContaining('Bob')],
  ]);
  expect(rows[1]!.querySelector('button')!.getAttribute('aria-current')).toBe('true');
  expect(rows[0]!.querySelector('a')!.getAttribute('href')).toBe('/mail/?account_id=m&mailbox=INBOX&uid=7');
});

test('threadRows: replies indent under their parent, imported events under their mail', () => {
  const n = (uid: number, id: string, parent: string | null) => ({ uid, account_id: 'm', mailbox: 'I', message_id: id, parent_message_id: parent, from: null, subject: null, sent_at: null, is_read: true });
  const rows = threadRows([n(1, 'a', null), n(2, 'b', 'a'), n(3, 'c', 'b')], [], { account_id: 'm', mailbox: 'I', uid: 2, current: true });
  expect(rows.map((r) => [r.node!.uid, r.depth, r.current])).toEqual([[1, 0, false], [2, 1, true], [3, 2, false]]);
});

test('a view saved by the old page (its whole <html> state, under calendar-view) is left alone: the week view', async () => {
  const storage = memoryStorage();
  storage.setItem('sn:calendar-view', JSON.stringify({ view: 'month' }));
  const { root } = await show({}, storage);
  expect(root.querySelector<HTMLInputElement>('input[name=cal-view]:checked')!.value).toBe('week');
  expect(root.querySelectorAll('.month-cell')).toHaveLength(0);
});

// ── Tasks on the calendar (GET /api/tasks/days) ──────────────────────────────────────────────────────────────

const time = (date: string, t: string | null = null, tz: string | null = null) => ({ date, time: t, tz });
const task = (href: string, summary: string, extra: object = {}) => ({
  key: `acc|${href}`, uid: href, account_id: 'acc', calendar_href: '/cal/work/', href, summary, description: '', location: '',
  status: 'needs-action', priority: 0, percent: 0, due: null, dtstart: null, completed: null, parent_uid: null, sort_order: null,
  categories: [], rrule: null, repeats: null, has_alarm: false, hide_subtasks: false, color: '#c33', list_name: 'Work', read_only: false, days_late: 0, ...extra,
});
const report = task('/cal/work/report.ics', 'Send report', { due: time('2026-11-11', '17:00', 'Europe/Berlin') });
const badge = task('/cal/work/badge.ics', 'Renew badge', { due: time('2026-11-08'), days_late: 3 });
const rent = task('/cal/work/rent.ics', 'Pay rent', { status: 'completed', due: time('2026-11-12'), completed: '2026-11-10T09:00:00Z' });
const plan = task('/cal/work/plan.ics', 'Plan talk', { dtstart: time('2026-11-12') });
const taskDays = (start: string, tasks: Record<string, ReturnType<typeof task>[]>, n: number) => Array.from({ length: n }, (_, i) => {
  const d = new Date(start + 'T00:00:00');
  d.setDate(d.getDate() + i);
  const iso = helpers.localDateIso(d);
  return { date_iso: iso, is_today: iso === '2026-11-11', tasks: tasks[iso] ?? [] };
});
const tasksRoute = (tasks: Record<string, ReturnType<typeof task>[]> = { '2026-11-10': [rent], '2026-11-11': [badge, report], '2026-11-12': [plan] }) => ({
  'GET /api/tasks/days': (call: { url: string }) => {
    const q = new URL(call.url, 'http://x').searchParams;
    const n = Math.round((Date.parse(q.get('end')!) - Date.parse(q.get('start')!)) / 86400000) + 1;
    return taskDays(q.get('start')!, tasks, n);
  },
});
const bodyOf = (b: unknown) => (typeof b === 'string' ? JSON.parse(b) : b) as Record<string, unknown>;
const rows = (el: Element) => [...el.querySelectorAll('.cal-task')].map((r) => r.querySelector('.cal-task-title')!.textContent!.replace(/\s+/g, ' ').trim());
const todayRows = (root: HTMLElement) => [...root.querySelectorAll<HTMLElement>('.day[data-date="2026-11-11"] .cal-task')];

test('the week lists each day\'s tasks after its events: a timed one with its time, an overdue one on today, a done one struck through', async () => {
  const { root, requests } = await show(tasksRoute());
  expect(requests.calls.find((c) => c.path === '/api/tasks/days')!.url).toMatch(/^\/api\/tasks\/days\?start=2026-11-09&end=2026-11-15&tz=/);
  const today = root.querySelector('.day[data-date="2026-11-11"]')!;
  expect([...today.querySelectorAll('.event-trigger, .cal-task')].map((e) => e.classList.contains('cal-task'))).toEqual([false, true, true]); // events first
  const [late, timed] = todayRows(root);
  expect(late!.classList.contains('late')).toBe(true);
  expect(rows(today)[0]).toBe('Renew badge · 3 days late');
  expect(timed!.querySelector('.cal-task-time')!.textContent).toMatch(/05:00 PM|17:00/);
  expect(rows(today)[1]).toMatch(/Send report$/);
  expect(timed!.style.getPropertyValue('--task-tone')).toBe('#c33');
  expect(late!.style.getPropertyValue('--task-tone')).toBe('');                 // the danger tone (calendar-tasks.scss)
  const done = root.querySelector<HTMLElement>('.day[data-date="2026-11-10"] .cal-task')!;
  expect(done.classList.contains('done')).toBe(true);
  expect(done.querySelector<HTMLInputElement>('input[type=checkbox]')!.checked).toBe(true);
  expect(done.getAttribute('data-al-drag')).toBeNull();                         // a done task stays where it is
  expect(rows(root.querySelector('.day[data-date="2026-11-12"]')!)).toEqual(['Plan talk']); // only DTSTART: on its date
  // the title leads to its list on the Tasks page
  expect(timed!.querySelector('a')!.getAttribute('href')).toBe('/tasks/?list=acc%7C%2Fcal%2Fwork%2F');
});

test('the Tasks toggle hides the tasks and stops loading them; it is remembered across reloads', async () => {
  const first = await show(tasksRoute());
  const toggle = first.root.querySelector<HTMLButtonElement>('.cal-tasks-toggle')!;
  expect(toggle.getAttribute('aria-pressed')).toBe('true');
  toggle.click();
  await first.settle();
  expect(toggle.getAttribute('aria-pressed')).toBe('false');
  expect(first.root.querySelectorAll('.cal-task')).toHaveLength(0);
  expect(first.root.querySelectorAll('.week .event-trigger')).toHaveLength(1);  // the events stay
  await first.window('pagehide');

  const second = await show(tasksRoute(), first.storage);
  expect(second.root.querySelector('.cal-tasks-toggle')!.getAttribute('aria-pressed')).toBe('false');
  expect(second.root.querySelectorAll('.cal-task')).toHaveLength(0);
  expect(second.requests.calls.some((c) => c.path === '/api/tasks/days')).toBe(false);
  second.root.querySelector<HTMLButtonElement>('.cal-tasks-toggle')!.click();
  await second.settle();
  expect(second.root.querySelectorAll('.cal-task')).toHaveLength(4);
});

test('the view menu of a narrow toolbar has the Tasks toggle too', async () => {
  const { root, settle } = await show(tasksRoute());
  const item = root.querySelector<HTMLButtonElement>('#cal-view-menu [role="menuitemcheckbox"]')!;
  expect(item.getAttribute('aria-checked')).toBe('true');
  item.click();
  await settle();
  expect(item.getAttribute('aria-checked')).toBe('false');
  expect(root.querySelectorAll('.cal-task')).toHaveLength(0);
});

test('the toolbar leads to the calendar search, which the rail does not list', async () => {
  const { root } = await show();
  expect(root.querySelector('.cal-toolbar a[href="/search/"]')!.getAttribute('aria-label')).toBe('Search calendar');
  expect(root.querySelector('nav[data-tm-rail] a[href="/search/"]')).toBeNull();
});

test('ticking a task completes it (PATCH /task/status) and reloads the days; unticking opens it again', async () => {
  const { root, settle, requests } = await show({ ...tasksRoute(), 'PATCH /api/task/status': (call) => ({ ...report, status: bodyOf(call.body).status }) });
  const box = todayRows(root)[1]!.querySelector<HTMLInputElement>('input[type=checkbox]')!;
  expect(box.getAttribute('aria-label')).toBe('Done: Send report');
  const before = requests.calls.length;
  box.click();
  await settle();
  const patch = requests.calls.find((c) => c.method === 'PATCH')!;
  expect(patch.path).toBe('/api/task/status');
  expect(bodyOf(patch.body)).toEqual({ account_id: 'acc', href: '/cal/work/report.ics', status: 'completed' });
  expect(box.checked).toBe(true);
  expect(box.closest('.cal-task')!.classList.contains('done')).toBe(true);      // shown done before the days reload
  expect(requests.calls.slice(before).some((c) => c.path === '/api/tasks/days')).toBe(true);

  root.querySelector<HTMLInputElement>('.day[data-date="2026-11-10"] .cal-task input')!.click();
  await settle();
  expect(bodyOf(requests.calls.filter((c) => c.method === 'PATCH')[1]!.body).status).toBe('needs-action');
});

test('a failed tick is taken back, with an alert', async () => {
  const { root, settle } = await show({ ...tasksRoute(), 'PATCH /api/task/status': { status: 500, body: 'no' } });
  const box = root.querySelector<HTMLInputElement>('.day[data-date="2026-11-12"] .cal-task input')!;
  box.click();
  await settle();
  expect(box.checked).toBe(false);
  expect(root.querySelector('.cal [role=alert]')!.textContent).toBe(m.cal_taskSaveError());
});

test('a task dragged onto another day gets its DUE there, time and zone kept; its own date refuses it; no event save is sent', async () => {
  const { root, settle, requests } = await show({ ...tasksRoute(), 'POST /api/task': report, 'POST /api/event': { uid: 'x' } });
  const key = todayRows(root)[1]!.getAttribute('data-al-drag')!;
  expect(key.startsWith('task')).toBe(true);
  const drop = root.querySelector('.alloy-drop')!;
  drop.dispatchEvent(new CustomEvent('lift', { detail: key, bubbles: true, cancelable: true }));
  await settle();
  expect(root.querySelector('.day[data-date="2026-11-11"]')!.getAttribute('aria-disabled')).toBe('true');
  expect(root.querySelector('.day[data-date="2026-11-13"]')!.getAttribute('aria-disabled')).toBeNull();
  const before = requests.calls.length;
  drop.dispatchEvent(new CustomEvent('move', { detail: { key, target: '2026-11-13' }, bubbles: true, cancelable: true }));
  await settle();
  const saves = requests.calls.filter((c) => c.method === 'POST');
  expect(saves.map((c) => c.path)).toEqual(['/api/task']);
  expect(bodyOf(saves[0]!.body)).toEqual({ account_id: 'acc', href: '/cal/work/report.ics', due: { date: '2026-11-13', time: '17:00', tz: 'Europe/Berlin' } });
  expect(requests.calls.slice(before).some((c) => c.path === '/api/tasks/days')).toBe(true);
});

test('an overdue task dropped on today is due today; a task with only a start moves its start', async () => {
  const { root, settle, requests } = await show({ ...tasksRoute(), 'POST /api/task': report });
  const drop = root.querySelector('.alloy-drop')!;
  const drag = async (row: Element, target: string) => {
    const key = row.getAttribute('data-al-drag')!;
    drop.dispatchEvent(new CustomEvent('lift', { detail: key, bubbles: true, cancelable: true }));
    await settle();
    const disabled = root.querySelector(`.day[data-date="${target}"]`)!.getAttribute('aria-disabled');
    drop.dispatchEvent(new CustomEvent('move', { detail: { key, target }, bubbles: true, cancelable: true }));
    await settle();
    return disabled;
  };
  expect(await drag(root.querySelector('.day[data-date="2026-11-11"] .cal-task.late')!, '2026-11-11')).toBeNull();
  expect(await drag(root.querySelector('.day[data-date="2026-11-12"] .cal-task')!, '2026-11-14')).toBeNull();
  const bodies = requests.calls.filter((c) => c.method === 'POST').map((c) => bodyOf(c.body));
  expect(bodies).toEqual([
    { account_id: 'acc', href: '/cal/work/badge.ics', due: { date: '2026-11-11', time: null, tz: null } },
    { account_id: 'acc', href: '/cal/work/plan.ics', dtstart: { date: '2026-11-14', time: null, tz: null } },
  ]);
});

test('the month grid lists tasks after the events of each cell, over the grid\'s days', async () => {
  const { root, settle, requests } = await show(tasksRoute());
  root.querySelector<HTMLInputElement>('input[name=cal-view][value=month]')!.click();
  await settle();
  expect(requests.calls.filter((c) => c.path === '/api/tasks/days').at(-1)!.url).toMatch(/start=2026-10-26&end=2026-12-06/);
  const cell = root.querySelector('.month-cell[data-date="2026-11-11"]')!;
  expect([...cell.querySelectorAll('.chips > *')].map((e) => e.textContent!.replace(/\s+/g, ' ').trim())).toEqual([
    'Lunch', 'Renew badge · 3 days late', expect.stringMatching(/Send report$/),
  ]);
  expect(root.querySelector('.month-cell[data-date="2026-11-10"] .cal-task.done')).not.toBeNull();
  // the day's list has them too
  root.querySelector<HTMLElement>('.month-cell[data-date="2026-11-11"] .cell-dots')!.click(); // the URL's `day`
  await settle();
  expect(root.querySelector<HTMLDialogElement>('#day-events')!.open).toBe(true);
  expect(rows(root.querySelector('#day-events')!)).toEqual(['Renew badge · 3 days late', expect.stringMatching(/Send report$/)]);
});

test('server task changes reload the days', async () => {
  const { settle, stream, requests } = await show(tasksRoute());
  for (const name of ['task_updated', 'task_removed', 'tasks_refetch']) {
    const before = requests.calls.length;
    stream.emit(name, { key: 'acc|/cal/work/report.ics', account_id: 'acc', calendar_href: '/cal/work/', href: '/cal/work/report.ics', uid: 'r' });
    await settle();
    expect(requests.calls.slice(before).some((c) => c.path === '/api/tasks/days')).toBe(true);
  }
});

test('a read-only calendar: its chips and task rows are not dragged, its event shows no Edit, the form offers only writable calendars', async () => {
  const shared = { ...calendars[0]!, href: '/cal/shared/', name: 'Partner', read_only: true };
  const dinner = event('d1', 'Dinner', '2026-11-12', { calendar_href: '/cal/shared/', read_only: true });
  const trip = task('/cal/shared/trip.ics', 'Book the trip', { calendar_href: '/cal/shared/', due: time('2026-11-12'), read_only: true });
  const { root, settle, flush } = await show({
    'GET /api/calendars': [...calendars, shared],
    'GET /api/events': (call) => {
      const q = new URL(call.url, 'http://x').searchParams;
      const n = Math.round((Date.parse(q.get('end')!) - Date.parse(q.get('start')!)) / 86400000) + 1;
      return days(q.get('start')!, { '2026-11-11': [lunch], '2026-11-12': [dinner] }, n);
    },
    ...tasksRoute({ '2026-11-12': [trip] }),
  });
  const day = root.querySelector('.day[data-date="2026-11-12"]')!;
  expect(day.querySelector('.event-trigger')!.getAttribute('data-al-drag')).toBeNull();
  expect(root.querySelector('.day[data-date="2026-11-11"] .event-trigger')!.getAttribute('data-al-drag')).not.toBeNull();
  const row = day.querySelector<HTMLElement>('.cal-task')!;
  expect(row.getAttribute('data-al-drag')).toBeNull();
  expect(row.querySelector<HTMLInputElement>('input[type=checkbox]')!.disabled).toBe(true);

  day.querySelector<HTMLButtonElement>('.event-trigger')!.click();
  await settle();
  const detail = root.querySelector<HTMLDialogElement>('#event-detail')!;
  expect(detail.open).toBe(true);
  expect(detail.querySelector('.event-edit')).toBeNull();
  expect(detail.querySelector('.event-delete')).toBeNull();                     // nor Delete, though the page offers it
  expect(detail.querySelector('.read-only-note')!.textContent).toBe('This calendar is read-only.');
  detail.close();

  root.querySelector<HTMLButtonElement>('.day[data-date="2026-11-12"] .day-add')!.click();
  await flush();
  const form = root.querySelector<HTMLDialogElement>('#event-form')!;
  const options = [...form.querySelectorAll('select option')].map((o) => o.textContent);
  expect(options).toContain('Work');
  expect(options).not.toContain('Partner');
});

test('the detail deletes an event; a recurring one asks: this occurrence or the whole series', async () => {
  const gym = event('g1', 'Gym', '2026-11-11T06:30:00', {
    is_all_day: false, is_recurring: true, recurrence_id: '2026-11-11T06:30:00', recurrence_tz: '', master_dtstart: '2026-11-09T06:30:00',
    recurrence: { freq: 'DAILY', interval: 1, until: null, count: null, by_day: [], by_month_day: [], by_month: [], by_set_pos: [] },
  });
  const { root, settle, flush, requests } = await show({
    'GET /api/events': (call) => {
      const q = new URL(call.url, 'http://x').searchParams;
      const n = Math.round((Date.parse(q.get('end')!) - Date.parse(q.get('start')!)) / 86400000) + 1;
      return days(q.get('start')!, { '2026-11-11': [lunch, gym] }, n);
    },
    'DELETE /api/event': '',
  });
  const detail = root.querySelector<HTMLDialogElement>('#event-detail')!;
  const open = async (summary: string) => {
    [...root.querySelectorAll<HTMLElement>('.week .event-trigger')].find((t) => t.textContent!.includes(summary))!.click();
    await settle();
    expect(detail.open).toBe(true);
  };
  const deletes = () => requests.calls.filter((c) => c.method === 'DELETE').map((c) => c.url);

  // one occurrence
  await open('Gym');
  detail.querySelector<HTMLButtonElement>('.event-delete')!.click();
  await flush();
  const menu = root.querySelector<HTMLElement>('#event-delete-choice')!;
  expect([...menu.querySelectorAll('button')].map((b) => b.textContent)).toEqual([m.event_deleteInstance(), m.event_deleteSeries()]);
  menu.querySelectorAll<HTMLButtonElement>('button')[0]!.click();
  await settle();
  expect(deletes()).toEqual(['/api/event?account_id=acc&uid=g1&calendar_href=%2Fcal%2Fwork%2F&scope=this_instance&original_dtstart=2026-11-11T06%3A30%3A00&tz=']);
  expect(detail.open).toBe(false);

  // the whole series
  await open('Gym');
  detail.querySelector<HTMLButtonElement>('.event-delete')!.click();
  await flush();
  menu.querySelectorAll<HTMLButtonElement>('button')[1]!.click();
  await settle();
  expect(deletes()[1]).toBe('/api/event?account_id=acc&uid=g1&calendar_href=%2Fcal%2Fwork%2F');

  // a single event: no menu
  await open('Lunch');
  detail.querySelector<HTMLButtonElement>('.event-delete')!.click();
  await settle();
  expect(deletes()[2]).toBe('/api/event?account_id=acc&uid=l1&calendar_href=%2Fcal%2Fwork%2F');
  expect(detail.open).toBe(false);
});

test('the week is marked ready (its rows shown on phones) once its events and tasks are in, not before', async () => {
  let answer!: () => void;
  const held = new Promise<void>((resolve) => { answer = resolve; });
  const { root, settle, flush, requests } = await show({ 'GET /api/tasks/days': async () => { await held; return []; } }, memoryStorage(), undefined, false);
  const week = () => root.querySelector('.week')!;
  void requests.deliver();   // not settle(): it would wait for the tasks
  await vi.waitFor(async () => {
    await flush();
    expect(week().textContent).toContain('Lunch');
  });
  expect(week().hasAttribute('data-ready')).toBe(false);
  answer();
  await settle();
  expect(week().hasAttribute('data-ready')).toBe(true);

  // the next week keeps the rows while its tasks load
  document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'n', bubbles: true }));
  await settle();
  expect(week().hasAttribute('data-ready')).toBe(true);
});

test('the week is ready without tasks: switched off, or failed', async () => {
  const off = await show({}, memoryStorage({ 'sn:calendar-tasks': '{"showTasks":false}' }));
  expect(off.root.querySelector('.week')!.hasAttribute('data-ready')).toBe(true);
  const failed = await show({ 'GET /api/tasks/days': { status: 500, body: 'no' } });
  expect(failed.root.querySelector('.week')!.hasAttribute('data-ready')).toBe(true);
});

test('a link to an event by its UID goes to its week and opens it; one that is gone says so', async () => {
  const far = event('far', 'Workshop', '2027-03-03');
  const routes: Record<string, RouteResponse> = { 'GET /api/event/locate': (call) => (call.url.includes('uid=far') ? far : { status: 404, body: { error: 'no such event' } }) };
  const r = await show(routes, memoryStorage(), '/calendar/?uid=far&on=2027-03-03');
  expect(r.requests.calls.find((c) => c.path === '/api/event/locate')!.url).toContain('uid=far&on=2027-03-03&tz=');
  // (render() records the navigation, which leads to the page with `event`)
  expect(r.navigations.concat(r.url()).some((u) => u.includes('event=2027-03-03%7Cacc%7C'))).toBe(true);
  expect(r.requests.calls.some((c) => c.path === '/api/events' && c.url.includes('start=2027-03-01'))).toBe(true);
  const gone = await show(routes, memoryStorage(), '/calendar/?uid=gone');
  expect(gone.root.querySelector('.cal [role=alert]')!.textContent).toBe(messages.en.cal_linkNotFound);
});

test('an event\'s "Meeting notes" makes a wiki page with its day and a link to it', async () => {
  const API = '/wiki-api/admin/api';
  const { root, settle, requests, navigations } = await show({
    [`GET ${API}/spaces`]: { items: [{ id: 'home', name: '', personal: true, role: 'owner' }] },
    [`GET ${API}/collections/pages/tree`]: { items: [] },
    [`POST ${API}/collections/pages/entries`]: { id: 'n', rev: 1, path: 'lunch', data: { title: 'x' } },
  });
  root.querySelector<HTMLButtonElement>('.week .event-trigger')!.click();
  await settle();
  root.querySelector<HTMLButtonElement>('.event-notes')!.click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#wiki-note')!;
  expect(dialog.open).toBe(true);
  expect(root.querySelector<HTMLDialogElement>('#event-detail')!.open).toBe(false);
  dialog.querySelector('form')!.requestSubmit();
  await settle();
  const { data } = requests.calls.find((c) => c.method === 'POST' && c.url.startsWith(API))!.body as { data: { title: string; body: string } };
  expect(data.title).toBe('Lunch, November 11, 2026');
  expect(data.body).toContain('[Lunch](/calendar/?uid=l1)');
  expect(navigations.at(-1)).toMatch(/\/wiki\/\?path=lunch&edit=1$/);
});

test('meeting notes start from a template, which is remembered for the next ones', async () => {
  const API = '/wiki-api/admin/api';
  const at = (id: string, slug: string, parent: string | null) => ({ id, title: id, slug, path: slug, parent_id: parent, depth: parent ? 2 : 1, children: 0 });
  const { root, settle, requests } = await show({
    [`GET ${API}/spaces`]: { items: [{ id: 'home', name: '', personal: true, role: 'owner' }] },
    [`GET ${API}/collections/pages/tree`]: { items: [at('T', 'templates', null), at('Weekly', 'weekly', 'T')] },
    [`GET ${API}/collections/pages/entries/Weekly`]: { id: 'Weekly', rev: 1, path: 'templates/weekly', data: { title: 'Weekly', body: '## Agenda' } },
    [`POST ${API}/collections/pages/entries`]: { status: 422, body: { code: 'validation_failed', message: 'no' } },
  });
  const open = async () => {
    root.querySelector<HTMLButtonElement>('.week .event-trigger')!.click();
    await settle();
    root.querySelector<HTMLButtonElement>('.event-notes')!.click();
    await settle();
    return root.querySelector<HTMLDialogElement>('#wiki-note')!;
  };
  const dialog = await open();
  const template = () => [...dialog.querySelectorAll('select')].at(-1)!;
  expect([...template().options].map((o) => o.textContent)).toEqual(['None', 'Weekly']);
  template().value = 'Weekly';
  template().dispatchEvent(new Event('change', { bubbles: true }));
  await settle();
  dialog.querySelector('form')!.requestSubmit();
  await settle();
  const { data } = requests.calls.find((c) => c.method === 'POST' && c.url.startsWith(API))!.body as { data: { body: string } };
  expect(data.body).toContain('[Lunch](/calendar/?uid=l1)');
  expect(data.body).toMatch(/\n\n## Agenda\n\n$/);
  expect(data.body).not.toContain('## Notes');
  dialog.close();
  await settle();
  await open();
  expect(template().value).toBe('Weekly');
});

test('meeting notes made before: the dialog says the title is taken and stays open', async () => {
  const API = '/wiki-api/admin/api';
  const { root, settle, navigations } = await show({
    [`GET ${API}/spaces`]: { items: [{ id: 'home', name: '', personal: true, role: 'owner' }] },
    [`GET ${API}/collections/pages/tree`]: { items: [] },
    [`POST ${API}/collections/pages/entries`]: { status: 422, body: { code: 'validation_failed', message: '1 field is invalid' } },
  });
  root.querySelector<HTMLButtonElement>('.week .event-trigger')!.click();
  await settle();
  root.querySelector<HTMLButtonElement>('.event-notes')!.click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#wiki-note')!;
  dialog.querySelector('form')!.requestSubmit();
  await settle();
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector('[role=alert]')!.textContent).toBe(messages.en.wiki_noteTaken);
  expect(dialog.querySelector<HTMLButtonElement>('button[type=submit]')!.disabled).toBe(false);
  expect(navigations).toEqual([]);
});

// ── Guests: saving tells nobody unless asked to ───────────────────────────────────────────────────────────────

const IDENTITIES = { identities: [
  { identity_id: 'i1', account_id: 'work', name: 'Me', email: 'me@work.example', is_default: true, sort_order: 0 },
  { identity_id: 'i2', account_id: 'home', name: 'Me', email: 'me@home.example', is_default: false, sort_order: 1 },
] };
const ANN = { cn: 'Ann', email: 'ann@acme.example', partstat: 'ACCEPTED' };
const weekOf = (ev: ReturnType<typeof event>): RouteResponse => (call) => {
  const q = new URL(call.url, 'http://x').searchParams;
  return days(q.get('start')!, { '2026-11-11': [ev] }, Math.round((Date.parse(q.get('end')!) - Date.parse(q.get('start')!)) / 86400000) + 1);
};
const saves = (requests: { calls: { method: string; path: string; body?: unknown }[] }) =>
  requests.calls.filter((c) => c.method !== 'GET').map((c) => `${c.method} ${c.path}`);

/** The form of a new event with one guest. */
async function withGuest(routes: Record<string, RouteResponse> = {}, email = 'ann@acme.example') {
  const r = await show({ 'GET /api/email/identities': IDENTITIES, 'POST /api/event': { uid: 'new-1' }, 'POST /api/event/invite': { invited: [email], removed: [] }, ...routes });
  r.root.querySelector<HTMLButtonElement>('.day[data-date="2026-11-12"] .day-add')!.click();
  await r.flush();
  const form = r.root.querySelector<HTMLDialogElement>('#event-form')!;
  const type = (input: HTMLInputElement, value: string) => { input.value = value; input.dispatchEvent(new Event('input', { bubbles: true })); };
  type(form.querySelector<HTMLInputElement>('input[type=text]')!, 'Plan');
  const press = async (label: string) => { [...form.querySelectorAll('button')].find((b) => b.textContent === label)!.click(); await r.settle(); };
  expect(form.querySelector('.event-ask')).toBeNull();
  await press(m.event_attendeeAdd());
  type(form.querySelector<HTMLInputElement>('input[type=email]')!, email);
  await r.settle();
  return { ...r, form, press };
}

test('an event with guests asks whether to mail them; Enter and "Save only" mail nobody', async () => {
  const r = await withGuest();
  expect(r.form.querySelector('.event-ask')!.textContent).toContain(m.event_askGuests());
  // (Enter in a field presses the first submit button)
  expect(r.form.querySelector('button[type=submit]')!.textContent).toBe(m.event_saveOnly());
  await r.press(m.event_saveOnly());
  expect(saves(r.requests)).toEqual(['POST /api/event']);
  expect(r.form.open).toBe(false);
});

test('"Save and send" mails the guests as the identity chosen, once the event is saved', async () => {
  const r = await withGuest();
  const from = r.form.querySelector<HTMLSelectElement>('.event-ask select')!;
  expect(from.selectedOptions[0]!.textContent).toBe('me@work.example');
  from.value = 'i2';
  from.dispatchEvent(new Event('change', { bubbles: true }));
  await r.settle();
  await r.press(m.event_saveAndSend());
  expect(saves(r.requests)).toEqual(['POST /api/event', 'POST /api/event/invite']);
  const body = r.requests.calls.find((c) => c.path === '/api/event/invite')!.body as Record<string, unknown>;
  expect(body).toMatchObject({ account_id: 'acc', calendar_href: '/cal/work/', uid: 'new-1', identity_id: 'i2', lang: 'en' });
  expect(r.form.open).toBe(false);
});

test('a mail that failed keeps the form, which then edits the saved event', async () => {
  const r = await withGuest({ 'POST /api/event/invite': { status: 502, body: { error: 'not_told', detail: 'refused' } } });
  await r.press(m.event_saveAndSend());
  expect(r.form.open).toBe(true);
  expect(r.form.querySelector('[role=alert]')!.textContent).toBe(`${m.event_notTold()} (refused)`);
  await r.press(m.event_saveAndSend());
  const posts = r.requests.calls.filter((c) => c.path === '/api/event' && c.method === 'POST').map((c) => new URLSearchParams(String(c.body)));
  expect(posts.map((p) => p.get('uid'))).toEqual(['', 'new-1']);
});

test('without a mail account, or for somebody else’s event, nothing is asked and the form says why', async () => {
  const r = await withGuest({ 'GET /api/email/identities': { identities: [] } });
  expect(r.form.querySelector('.event-ask')).toBeNull();
  expect(r.form.textContent).toContain(m.event_guestsNoIdentity());
  const { asksGuests, guestsNote } = helpers;
  const ids = IDENTITIES.identities as unknown as Parameters<typeof asksGuests>[1];
  const theirs = { organizer: 'eve@acme.example', server_tells: false, attendees: [ANN] };
  expect([asksGuests(theirs, ids), guestsNote(theirs, ids)]).toEqual([false, m.event_guestsNotYours({ who: 'eve@acme.example' })]);
  const server = { organizer: 'me@work.example', server_tells: true, attendees: [ANN] };
  expect([asksGuests(server, ids), guestsNote(server, ids)]).toEqual([false, m.event_guestsServer()]);
  // the last guest taken out may still be told
  expect(asksGuests({ organizer: 'ME@work.example', server_tells: false, attendees: [] }, ids)).toBe(true);
});

const invited = event('l1', 'Lunch', '2026-11-11', { organizer: 'me@work.example', attendees: [ANN] });

test('deleting an event its guests know of asks whether to tell them', async () => {
  const r = await show({ 'GET /api/email/identities': IDENTITIES, 'GET /api/events': weekOf(invited), 'DELETE /api/event': '' });
  r.root.querySelector<HTMLButtonElement>('.day[data-date="2026-11-11"] .event-trigger')!.click();
  await r.settle();
  const choice = r.root.querySelector('#event-delete-choice')!;
  const buttons = [...choice.querySelectorAll('button')];
  const label = m.event_delete();
  expect(buttons.map((b) => b.textContent)).toEqual([m.event_deleteTell({ label }), m.event_deleteQuietly({ label })]);
  buttons[0]!.click();
  await r.settle();
  const url = new URL(r.requests.calls.find((c) => c.method === 'DELETE')!.url, 'http://x');
  expect([url.searchParams.get('uid'), url.searchParams.get('tell'), url.searchParams.get('lang')]).toEqual(['l1', 'true', 'en']);
});

test('an event its guests know of, dragged to another day, opens the form there instead of moving at once', async () => {
  const r = await show({ 'GET /api/email/identities': IDENTITIES, 'GET /api/events': weekOf(invited), 'POST /api/event': { uid: 'l1' } });
  const drop = r.root.querySelector('.alloy-drop')!;
  const key = r.root.querySelector('.event-trigger')!.getAttribute('data-al-drag')!;
  drop.dispatchEvent(new CustomEvent('lift', { detail: key, bubbles: true }));
  await r.settle();
  drop.dispatchEvent(new CustomEvent('move', { detail: { key, target: '2026-11-13' }, bubbles: true }));
  await r.settle();
  const form = r.root.querySelector<HTMLDialogElement>('#event-form')!;
  expect(form.open).toBe(true);
  expect(form.querySelector<HTMLInputElement>('input[type=date]')!.value).toBe('2026-11-13');
  expect(form.querySelector('.event-ask')).not.toBeNull();
  expect(form.querySelector('.event-ask select')).toBeNull();   // (they were invited as one identity)
  expect(saves(r.requests)).toEqual([]);
});
