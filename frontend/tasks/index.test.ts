import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { configure } from '@tiaforge-ui/sinter';
import { render, mockRequests, mockStream, memoryStorage, type RouteResponse } from '@tiaforge-ui/sinter/testing';
import * as helpers from '../src/sinter.helpers.ts';
import '../src/islands/common.ts';                 // data-shortcut keys
import { messages } from '../src/test-messages.ts';
import page from './index.html?raw';
import { app, scripts, noteLinks } from '../src/test-components.ts';
import { RtVisualComponent } from '../node_modules/@tiavision/sinter-richtext/sinter/components/rt-visual.html';
import type { Task } from '../src/lib/tasks.ts';
import '../src/test-dom.ts';                 // jsdom: dialogs, popovers, commandfor

const NOW = new Date(2026, 11, 1, 10, 0);
const user = { display_name: 'Demo User', has_settings: true, has_caldav: true, oidc_enabled: false, map_url: '', wiki_max_file_mb: 1024 };
const cal = (href: string, name: string, extra: object = {}) =>
  ({ account_id: 'acc', href, name, color: '#3b82f6', is_active: true, has_events: false, has_tasks: true, read_only: false, server_read_only: false, ...extra });
const calendars = [
  cal('/cal/work/', 'Work'),
  cal('/cal/home/', 'Home', { color: null }),
  cal('/cal/personal/', 'Personal', { has_tasks: false, has_events: true }),
  cal('/cal/off/', 'Off', { is_active: false }),
];

function task(href: string, summary: string, extra: Partial<Task> = {}): Task {
  return {
    key: `acc|${href}`, uid: href.replace(/\W/g, ''), account_id: 'acc', calendar_href: href.replace(/[^/]+$/, ''), href, summary,
    description: '', location: '', status: 'needs-action', priority: 0, percent: 0, due: null, dtstart: null, completed: null,
    parent_uid: null, sort_order: null, categories: [], rrule: null, repeats: null, has_alarm: false, hide_subtasks: false,
    color: '#3b82f6', list_name: 'Work', read_only: false, days_late: 0, url: null, mail_mid: null, ...extra,
  };
}
const day = (date: string, time: string | null = null) => ({ date, time, tz: time ? 'UTC' : null });

const report = task('/cal/work/report.ics', 'Send the report', { priority: 1, due: day('2026-12-01', '17:00'), sort_order: 2048, categories: ['report'] });
const slides = task('/cal/work/slides.ics', 'Prepare the slides', { percent: 60, status: 'in-process', due: day('2026-12-04'), sort_order: 1024 });
const charts = task('/cal/work/charts.ics', 'Design the charts', { parent_uid: 'calworkslidesics', sort_order: 1 });
const outline = task('/cal/work/outline.ics', 'Draft the outline', { parent_uid: 'calworkslidesics', status: 'completed', completed: '2026-11-30T09:00:00Z', percent: 100 });
const badge = task('/cal/work/badge.ics', 'Renew the badge', { due: day('2026-11-28'), days_late: 3, priority: 5, sort_order: 3072 });
const groceries = task('/cal/home/groceries.ics', 'Weekly groceries', { due: day('2026-12-05'), repeats: 'weekly', rrule: 'FREQ=WEEKLY', list_name: 'Home', calendar_href: '/cal/home/' });
const answer = task('/cal/work/answer.ics', 'Answer Bob', { url: 'https://c.example/mail/?mid=bob%40y', mail_mid: 'bob@y', sort_order: 4096 });
const open = [report, slides, charts, badge, groceries, answer];

beforeEach(() => configure({ confirm: () => true }));
afterEach(() => configure({ confirm: null as never }));

async function show(url = '/tasks/', routes: Record<string, RouteResponse> = {}, more: Record<string, unknown> = {}, own: Record<string, unknown> = {}) {
  const requests = mockRequests({
    'GET /api/notices': [], 'GET /api/user': user,
    'GET /api/calendars': calendars,
    'GET /api/linked-pages': [],
    'GET /api/caldav/accounts': { accounts: [{ account_id: 'acc', display_name: 'Demo' }] },
    'GET /api/tasks': (call) => {
      const q = new URL(call.url, 'http://x').searchParams;
      if (q.get('smart') === 'today') return [badge, report];
      if (q.get('smart') === 'mail') return [answer];
      if (q.get('list') === 'acc|/cal/work/') {
        const all = [report, slides, charts, badge];
        return q.get('completed') === 'true' ? [...all, outline] : all;
      }
      return open;
    },
    'PATCH /api/task/status': (call) => ({ ...report, status: (call.body as { status: Task['status'] }).status }),
    'POST /api/task': (call) => ({ ...report, ...(call.body as object) }),
    'PUT /api/tasks/order': [],
    'PUT /api/tasks/board': [],
    ...routes,
  });
  const stream = mockStream();
  const actions = { ...noteLinks, ...own, notify: { status: () => ({ supported: false, permission: 'default', enabled: false }), toggle: async (s: unknown) => s } };
  const r = await render(page, { ...app, scripts: { ...app.scripts, ...more },
    messages, requests, actions, helpers, now: NOW, locale: 'en', url, storage: memoryStorage(), streams: { '/api/events/stream': stream },
  });
  await r.settle();
  return { ...r, requests, stream };
}

const titles = (root: HTMLElement) => [...root.querySelectorAll('.task-row .task-title')].map((b) => b.textContent!.replace(/\s+/g, ' ').trim());

function type(input: HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement, value: string) {
  input.value = value;
  input.dispatchEvent(new Event(input instanceof HTMLSelectElement ? 'change' : 'input', { bubbles: true }));
}

test('the sidebar lists the smart lists and the active task lists, with their open counts', async () => {
  const { root } = await show();
  const items = [...root.querySelectorAll<HTMLAnchorElement>('nav.tasks-side a')].map((a) => a.textContent!.replace(/\s+/g, ' ').trim().replace(/(\D)(\d)/, '$1 $2'));
  // today: due on or before today (report, badge); scheduled: with a date; important: priority 1–4
  expect(items).toEqual(['Today 2', 'Scheduled 4', 'Important 1', 'From mail 1', 'Completed', 'Work 5', 'Home 1']);
  expect(root.querySelector('nav.tasks-side a[aria-current="page"]')!.textContent).toContain('Today');
  expect(root.querySelector('h1')!.textContent).toBe('Today');
});

test('Today groups its tasks by date, with the list, the due chip and the priority', async () => {
  const { root, requests } = await show();
  expect(requests.calls.find((c) => c.path === '/api/tasks' && c.url.includes('smart'))!.url).toMatch(/^\/api\/tasks\?smart=today&tz=/);
  expect([...root.querySelectorAll('.tasks-group-heading')].map((h) => h.textContent)).toEqual(['Overdue', 'Today']);
  expect(titles(root)).toEqual(['!! Medium priority Renew the badge', '!!! High priority Send the report']);
  const row = root.querySelectorAll('.task-row')[1]!;
  expect(row.querySelector('.task-due')!.getAttribute('data-state')).toBe('today');
  // the group says the day: a task of today shows only its time
  expect(row.querySelector('.task-due')!.textContent).toBe('5:00 PM');
  expect(row.querySelector('.task-list')!.textContent!.trim()).toBe('Work');
  expect(root.querySelector('.task-row .task-due')!.getAttribute('data-state')).toBe('late');
});

test('a task list: its open tasks in their manual order, subtasks under their parent', async () => {
  const { root, requests } = await show('/tasks/?list=acc%7C%2Fcal%2Fwork%2F');
  expect(requests.calls.find((c) => c.url.includes('list='))!.url).toMatch(/^\/api\/tasks\?list=acc%7C%2Fcal%2Fwork%2F&tz=/);
  expect(root.querySelector('h1')!.textContent).toBe('Work');
  expect(titles(root)).toEqual(['Prepare the slides', 'Design the charts', '!!! High priority Send the report', '!! Medium priority Renew the badge']);
  const rows = root.querySelectorAll<HTMLElement>('.task-row');
  expect(rows[1]!.style.getPropertyValue('--depth')).toBe('1');
  expect(rows[0]!.querySelector('.task-check')!.hasAttribute('data-ring')).toBe(true);
  expect(rows[0]!.querySelector('.task-fold')!.getAttribute('aria-expanded')).toBe('true');
  expect(root.querySelectorAll('.alloy-sortable .al-handle')).toHaveLength(3);
});

test('ticking a task completes it at once and sends its status', async () => {
  const { root, requests, settle } = await show();
  const check = root.querySelectorAll<HTMLButtonElement>('.task-check')[1]!;
  expect(check.getAttribute('aria-label')).toBe('Complete Send the report');
  check.click();
  await settle();
  const patch = requests.calls.find((c) => c.method === 'PATCH')!;
  expect(patch.path).toBe('/api/task/status');
  expect(patch.body).toEqual({ account_id: 'acc', href: '/cal/work/report.ics', status: 'completed' });
  expect(root.querySelectorAll('.task-check')[1]!.getAttribute('aria-checked')).toBe('true');
});

test('quick add puts a titled task into the list shown, due today in Today', async () => {
  const { root, requests, settle } = await show();
  const input = root.querySelector<HTMLInputElement>('.tasks-quick input')!;
  expect(input.placeholder).toBe('Add a task to Work…');
  type(input, 'Call Alice');
  root.querySelector<HTMLFormElement>('.tasks-quick')!.requestSubmit();
  await settle();
  const post = requests.calls.find((c) => c.method === 'POST')!;
  expect(post.body).toEqual({ account_id: 'acc', calendar_href: '/cal/work/', summary: 'Call Alice', due: { date: '2026-12-01', time: null, tz: null } });
  expect(input.value).toBe('');
  expect(root.querySelector('main .live-region')!.textContent!.trim()).toBe('Task added.');
});

test('the form posts only the fields that changed', async () => {
  const { root, requests, settle } = await show('/tasks/?list=acc%7C%2Fcal%2Fwork%2F');
  root.querySelectorAll<HTMLButtonElement>('.task-row .task-title')[2]!.click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#task-form')!;
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector<HTMLInputElement>('input[type=text]')!.value).toBe('Send the report');
  expect(dialog.querySelector<HTMLInputElement>('input[type=time]')!.value).toBe('17:00');
  type(dialog.querySelector('textarea')!, 'With the charts');
  dialog.querySelector<HTMLFormElement>('form')!.requestSubmit();
  await settle();
  const post = requests.calls.find((c) => c.method === 'POST')!;
  expect(post.body).toEqual({ account_id: 'acc', href: '/cal/work/report.ics', description: 'With the charts' });
  expect(dialog.open).toBe(false);
});

test('notes are written in the editor and stored as Markdown that reads as plain text', async () => {
  // (<rt-visual>'s own script needs a browser: this one says what it was given, and its `change` is sent below)
  let given = '';
  const RtVisual = class extends RtVisualComponent { connected() { given = this.props.value; } };
  const { root, requests, settle } = await show('/tasks/?list=acc%7C%2Fcal%2Fwork%2F', { 'GET /api/tasks': [{ ...report, description: 'Ask Ann\nor Ben' }] },
    { 'note-editor': scripts['note-editor'], 'rt-visual': { RtVisual } });
  root.querySelector<HTMLButtonElement>('.task-row .task-title')!.click();
  await vi.waitFor(async () => { await settle(); expect(root.querySelector('#task-form [data-rt-editor]')).not.toBeNull(); });
  const dialog = root.querySelector<HTMLDialogElement>('#task-form')!;
  const editor = dialog.querySelector('[data-rt-editor]')!;
  expect(given).toBe('Ask Ann\\\nor Ben');
  editor.dispatchEvent(new CustomEvent('change', { detail: 'Ask Ann\\\nor Ben\n\n- [ ] **today**', bubbles: true }));
  dialog.querySelector<HTMLFormElement>('form')!.requestSubmit();
  await settle();
  expect(requests.calls.find((c) => c.method === 'POST')!.body).toEqual({ account_id: 'acc', href: '/cal/work/report.ics', description: 'Ask Ann\nor Ben\n\n- [ ] **today**' });
});

test('"Link to…" in the notes offers the mails opened last and the pages changed last, then what is found, and puts in a link for other apps', async () => {
  const put: string[] = [];
  const RtVisual = class extends RtVisualComponent {};
  const mail = { account_id: 'm', mailbox: 'INBOX', uid: 3, message_id: '<a@b.example>', subject: 'Sprint [24] notes', from: 'Alice', sent_at: null };
  const { root, settle } = await show('/tasks/?list=acc%7C%2Fcal%2Fwork%2F', {
    'GET /api/email/search': { messages: [], has_more: false }, 'GET /api/search': [], 'GET /api/contacts': { contacts: [], addressbooks: [] },
  }, { 'note-editor': scripts['note-editor'], 'rt-visual': { RtVisual } }, {
    notes: { ...noteLinks.notes, openedLast: async () => [mail], pagesLast: async () => [{ id: 'P1', title: 'Packing', space: 'S1', name: 'Family' }], insert: async (text: string) => { put.push(text); return true; } },
    find: { pages: async () => ({ pages: [{ id: 'P2', title: 'Report notes', path: 'report-notes', space: '', name: '', snippet: { parts: [] } }], whole: true }) },
  });
  root.querySelector<HTMLButtonElement>('.task-row .task-title')!.click();
  await vi.waitFor(async () => { await settle(); expect(root.querySelector('#task-form [data-rt-editor]')).not.toBeNull(); });
  const dialog = root.querySelector<HTMLDialogElement>('#note-link')!;
  const hits = () => [...dialog.querySelectorAll('section')].map((s) => [s.querySelector('h3')!.textContent, ...[...s.querySelectorAll('.note-link-hit > span')].map((b) => b.textContent)]);
  const openIt = async () => { root.querySelector<HTMLButtonElement>('#task-form .note-tools [aria-haspopup=dialog]')!.click(); await settle(); };
  await openIt();
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector('[role=note]')).toBeNull();
  expect(hits()).toEqual([['Mails you opened last', 'Sprint [24] notes'], ['Wiki pages changed last', 'Packing']]);
  for (const i of [0, 1]) { dialog.querySelectorAll<HTMLButtonElement>('.note-link-hit')[i]!.click(); await settle(); expect(dialog.open).toBe(false); await openIt(); }
  expect(put).toEqual([`[Sprint \\[24\\] notes](${location.origin}/mail/?mid=a%40b.example)`, `[Packing](${location.origin}/wiki/?space=S1&id=P1)`]);
  type(dialog.querySelector<HTMLInputElement>('input[type=search]')!, 'report');
  await vi.waitFor(async () => { await settle(); expect(hits()[0]).toEqual(['Wiki', 'Report notes']); });
  expect(hits()[1]![0]).toBe('Tasks');
  // (the form is as it was: nothing was written)
  expect(root.querySelector<HTMLDialogElement>('#task-form')!.open).toBe(true);
});

test('the board shows a column per status, subtasks marked; the view is remembered per list', async () => {
  const { root, requests, navigations } = await show('/tasks/?list=acc%7C%2Fcal%2Fwork%2F&view=board');
  expect(requests.calls.find((c) => c.url.includes('list='))!.url).toContain('completed=true');
  const columns = [...root.querySelectorAll('.alloy-board section.al-column')];
  expect(columns.map((c) => c.getAttribute('aria-label'))).toEqual(['To do', 'Doing', 'Done', 'Cancelled']);
  expect(columns[1]!.textContent).toContain('Prepare the slides');
  expect(columns[2]!.textContent).toContain('Draft the outline');
  expect(columns[2]!.textContent).toContain('Subtask');
  expect(navigations).toEqual([]);
});

test('a smart board: a read-only card dragged without effect goes back where the server has it', async () => {
  const a = task('/cal/work/a.ics', 'A', { sort_order: 10 });
  const b = task('/cal/work/b.ics', 'B', { sort_order: 20 });
  const c = task('/cal/work/c.ics', 'C');
  const l = task('/cal/shared/l.ics', 'L', { calendar_href: '/cal/shared/', list_name: 'Partner', read_only: true });
  // the server writes nothing (the read-only card keeps no value, C needs none) and answers the column as it is
  const { root, requests, settle } = await show('/tasks/?list=today&view=board', {
    'GET /api/calendars': [...calendars, cal('/cal/shared/', 'Partner', { read_only: true })],
    'GET /api/tasks': [a, b, c, l],
    'PUT /api/tasks/board': [a, b, l, c],
  });
  const todo = () => [...root.querySelectorAll('.alloy-board section.al-column')[0]!.querySelectorAll('.task-card .task-title')]
    .map((t) => t.textContent!.trim());
  expect(todo()).toEqual(['A', 'B', 'C', 'L']);
  const handle = () => root.querySelector<HTMLButtonElement>('button.al-handle[aria-label="Move L"]')!;
  handle().click();
  handle().dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true, cancelable: true }));
  handle().click();
  await settle();
  const put = requests.calls.find((x) => x.method === 'PUT' && x.path === '/api/tasks/board')!;
  expect(put.body).toEqual({ group: 'needs-action', order: [a.key, b.key, l.key, c.key] });
  expect(todo()).toEqual(['A', 'B', 'C', 'L']);
});

/** Moves the row `name` one place up with its handle's keys. */
function moveUp(root: HTMLElement, name: string) {
  const handle = () => root.querySelector<HTMLButtonElement>(`button.al-handle[aria-label="Move ${name}"]`)!;
  handle().click();
  handle().dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true, cancelable: true }));
  handle().click();
}

test('a moved task saves the list order, in the viewer\'s zone; the answer updates the tasks shown and adds none', async () => {
  const a = task('/cal/work/a.ics', 'A', { sort_order: 10 });
  const b = task('/cal/work/b.ics', 'B', { sort_order: 20 });
  const { root, requests, settle } = await show('/tasks/?list=acc%7C%2Fcal%2Fwork%2F&view=list', {
    'GET /api/tasks': [a, b],
    'PUT /api/tasks/order': [{ ...b, sort_order: 5 }, a, task('/cal/work/x.ics', 'Elsewhere', { sort_order: 1 })],
  });
  expect(titles(root)).toEqual(['A', 'B']);
  moveUp(root, 'B');
  await settle();
  const put = requests.calls.find((x) => x.path === '/api/tasks/order')!;
  expect(put.body).toEqual({ order: [b.key, a.key] });
  expect(new URL(put.url, 'http://x').searchParams.get('tz')).toBeTruthy();   // the answer's times are written too
  expect(titles(root)).toEqual(['B', 'A']);
});

test('a refused move puts the task back and says so', async () => {
  const a = task('/cal/work/a.ics', 'A', { sort_order: 10 });
  const b = task('/cal/work/b.ics', 'B', { sort_order: 20 });
  const { root, settle } = await show('/tasks/?list=acc%7C%2Fcal%2Fwork%2F&view=list', {
    'GET /api/tasks': [a, b],
    'PUT /api/tasks/order': { status: 403, body: { error: 'read_only' } },
  });
  moveUp(root, 'B');
  await settle();
  expect(titles(root)).toEqual(['A', 'B']);
  expect(root.querySelector('main [role=alert]')!.textContent).toBe('The new order could not be saved.');
});

test('From mail lists the open tasks made from a mail, each with a link to its mail', async () => {
  const { root, requests } = await show('/tasks/?list=mail');
  expect(requests.calls.find((c) => c.path === '/api/tasks' && c.url.includes('smart'))!.url).toMatch(/^\/api\/tasks\?smart=mail&tz=/);
  expect(root.querySelector('h1')!.textContent).toBe('From mail');
  expect(root.querySelector('nav.tasks-side a[aria-current="page"]')!.textContent).toContain('From mail');
  expect(titles(root)).toEqual(['Answer Bob']);
  const link = root.querySelector<HTMLAnchorElement>('.task-row a.task-mail')!;
  expect([link.getAttribute('href'), link.getAttribute('aria-label')]).toEqual(['/mail/?mid=bob%40y', 'Open the mail of “Answer Bob”']);
});

test('a read-only list: a lock in the sidebar, no quick add or handles, disabled checkboxes, the form read-only', async () => {
  const shared = task('/cal/shared/plan.ics', 'Plan the trip', { list_name: 'Partner', calendar_href: '/cal/shared/', read_only: true, sort_order: 1024 });
  const { root, requests, settle } = await show('/tasks/?list=acc%7C%2Fcal%2Fshared%2F', {
    'GET /api/calendars': [...calendars, cal('/cal/shared/', 'Partner', { read_only: true })],
    'GET /api/tasks': (call) => (new URL(call.url, 'http://x').searchParams.get('list') === 'acc|/cal/shared/' ? [shared] : open),
  });
  const item = [...root.querySelectorAll('nav.tasks-side a')].find((a) => a.textContent!.includes('Partner'))!;
  expect(item.querySelector('[data-tm-icon="lock"]')!.getAttribute('aria-label')).toBe('Read-only');
  expect(root.querySelector('nav.tasks-side a[href*="work"] [data-tm-icon="lock"]')).toBeNull();
  expect(root.querySelector('.tasks-quick')).toBeNull();
  expect(root.querySelector('.tasks-footer .read-only-note')!.textContent).toBe('This list is read-only.');
  expect(root.querySelectorAll('.alloy-sortable .al-handle')).toHaveLength(0);
  expect(root.querySelector<HTMLButtonElement>('.task-check')!.disabled).toBe(true);

  root.querySelector<HTMLButtonElement>('.task-row .task-title')!.click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#task-form')!;
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector('h2')!.textContent).toBe('Task');
  expect(dialog.querySelector<HTMLFieldSetElement>('fieldset')!.disabled).toBe(true);
  expect(dialog.querySelector<HTMLSelectElement>('fieldset select[required]')!.selectedOptions[0]!.textContent).toBe('Partner');
  expect(dialog.querySelector('button[type=submit]')).toBeNull();
  expect([...dialog.querySelectorAll('button')].some((b) => b.textContent === 'Delete')).toBe(false);
  expect(requests.calls.filter((c) => c.method !== 'GET')).toEqual([]);
});

test('New task in a read-only list drafts into the first writable list; the form offers only writable lists', async () => {
  const { root, settle } = await show('/tasks/?list=acc%7C%2Fcal%2Fshared%2F', {
    'GET /api/calendars': [...calendars, cal('/cal/shared/', 'Partner', { read_only: true })],
  });
  root.querySelector<HTMLButtonElement>('.tasks-toolbar button[data-shortcut="c"]')!.click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#task-form')!;
  const select = dialog.querySelector<HTMLSelectElement>('select[required]')!;
  expect([...select.options].map((o) => o.textContent)).toEqual(['Work', 'Home']);
  expect(select.value).toBe('acc|/cal/work/');
  expect(dialog.querySelector<HTMLFieldSetElement>('fieldset')!.disabled).toBe(false);
});

test('the list menu renames the list shown', async () => {
  const { root, requests, settle } = await show('/tasks/?list=acc%7C%2Fcal%2Fwork%2F', {
    'PATCH /api/calendar': { ok: true },
  });
  const menu = root.querySelector('#tasks-list-menu')!;
  const items = [...menu.querySelectorAll('button')].map((b) => b.textContent);
  expect(items).toEqual(['Rename list…', 'Delete list…', 'New list']);
  menu.querySelector<HTMLButtonElement>('button')!.click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#task-list-dialog')!;
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector('h2')!.textContent).toBe('Edit list');
  const name = dialog.querySelector<HTMLInputElement>('input[type=text]')!;
  expect(name.value).toBe('Work');
  type(name, ' Office ');
  dialog.querySelector<HTMLFormElement>('form')!.requestSubmit();
  await settle();
  const patch = requests.calls.find((c) => c.method === 'PATCH' && c.url.startsWith('/api/calendar'))!;
  expect(new URLSearchParams(patch.body as string).toString()).toBe('account_id=acc&href=%2Fcal%2Fwork%2F&name=Office&color=%233b82f6');
  expect(dialog.open).toBe(false);
});

test('deleting a list asks first, says what goes with it, then shows Today', async () => {
  const { root, requests, settle } = await show('/tasks/?list=acc%7C%2Fcal%2Fwork%2F', {
    'DELETE /api/calendar': { ok: true },
  });
  root.querySelectorAll<HTMLButtonElement>('#tasks-list-menu button')[1]!.click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#task-list-dialog')!;
  expect(dialog.open).toBe(true);
  expect(dialog.textContent).toContain('Delete “Work”?');
  expect(requests.calls.some((c) => c.method === 'DELETE')).toBe(false);
  const del = [...dialog.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent === 'Delete list and its tasks')!;
  del.click();
  await settle();
  const call = requests.calls.find((c) => c.method === 'DELETE')!;
  expect(call.url).toBe('/api/calendar?account_id=acc&href=%2Fcal%2Fwork%2F');
  expect(dialog.open).toBe(false);
  expect(root.querySelector('h1')!.textContent).toBe('Today');
});

test('a calendar with events warns that its events go too; smart and read-only lists offer only New list', async () => {
  const mixed = [cal('/cal/work/', 'Work', { has_events: true }), cal('/cal/shared/', 'Shared', { read_only: true })];
  const { root, settle } = await show('/tasks/?list=acc%7C%2Fcal%2Fwork%2F', { 'GET /api/calendars': mixed });
  root.querySelectorAll<HTMLButtonElement>('#tasks-list-menu button')[1]!.click();
  await settle();
  expect(root.querySelector('#task-list-dialog [role=note]')!.textContent).toBe('This list is also a calendar: its events are deleted with it.');
  for (const url of ['/tasks/?list=today', '/tasks/?list=acc%7C%2Fcal%2Fshared%2F']) {
    const r = await show(url, { 'GET /api/calendars': mixed });
    expect([...r.root.querySelectorAll('#tasks-list-menu button')].map((b) => b.textContent)).toEqual(['New list']);
  }
});

test('phones pick the list from the heading, with the open counts; the page opens on the list shown last', async () => {
  const { root } = await show();
  const picker = root.querySelector<HTMLSelectElement>('select.tasks-picker')!;
  expect([...picker.options].map((o) => o.textContent)).toEqual(['Today (2)', 'Scheduled (4)', 'Important (1)', 'From mail (1)', 'Completed', 'Work (5)', 'Home (1)']);
  expect(picker.value).toBe('today');

  const storage = memoryStorage();
  storage.setItem('sn:tasks', JSON.stringify({ views: {}, showDone: false, last: 'acc|/cal/home/', into: 'acc|/cal/home/' }));
  const r = await render(page, { ...app,
    messages, requests: mockRequests({ 'GET /api/notices': [], 'GET /api/user': user, 'GET /api/calendars': calendars, 'GET /api/caldav/accounts': { accounts: [] }, 'GET /api/tasks': [groceries] }),
    actions: { ...noteLinks, notify: { status: () => ({ supported: false, permission: 'default', enabled: false }), toggle: async (x: unknown) => x } },
    helpers, now: NOW, locale: 'en', url: '/tasks/', storage, streams: { '/api/events/stream': mockStream() },
  });
  await r.settle();
  expect(r.root.querySelector('h1')!.textContent).toBe('Home');
  expect(r.root.querySelector<HTMLSelectElement>('select.tasks-picker')!.value).toBe('acc|/cal/home/');
});

test('from a smart list, new tasks go to the task list shown last', async () => {
  const storage = memoryStorage();
  storage.setItem('sn:tasks', JSON.stringify({ views: {}, showDone: false, last: 'today', into: 'acc|/cal/home/' }));
  const requests = mockRequests({ 'GET /api/notices': [], 'GET /api/user': user, 'GET /api/calendars': calendars, 'GET /api/caldav/accounts': { accounts: [] }, 'GET /api/tasks': [badge, report] });
  const r = await render(page, { ...app,
    messages, requests,
    actions: { ...noteLinks, notify: { status: () => ({ supported: false, permission: 'default', enabled: false }), toggle: async (x: unknown) => x } },
    helpers, now: NOW, locale: 'en', url: '/tasks/', storage, streams: { '/api/events/stream': mockStream() },
  });
  await r.settle();
  expect(r.root.querySelector<HTMLInputElement>('.tasks-quick input')!.placeholder).toBe('Add a task to Home…');
});

test('a link to a task by its UID shows its list and opens it; one that is gone says so', async () => {
  const routes: Record<string, RouteResponse> = { 'GET /api/tasks': (call) => (call.url.includes('uid=gone') ? [] : [report]) };
  const r = await show(`/tasks/?uid=${report.uid}`, routes);
  const dialog = r.root.querySelector<HTMLDialogElement>('#task-form')!;
  expect([dialog.open, dialog.querySelector<HTMLInputElement>('input[type=text]')!.value]).toEqual([true, report.summary]);
  expect(r.navigations.concat(r.url()).some((u) => u.includes('list=acc%7C%2Fcal%2Fwork%2F'))).toBe(true);
  const gone = await show('/tasks/?uid=gone', routes);
  expect(gone.root.querySelector('.tasks-content [role=alert]')!.textContent).toBe(messages.en.tasks_linkNotFound);
});

test('a task about a contact links to them, in the list and on the board', async () => {
  const about = task('/cal/work/ada.ics', 'Get back to Ada', { url: 'https://c.example/de/contacts/?uid=a%20b', sort_order: 1 });
  for (const view of ['list', 'board']) {
    const { root } = await show(`/tasks/?list=${encodeURIComponent('acc|/cal/work/')}&view=${view}`, { 'GET /api/tasks': [about] });
    expect([...root.querySelectorAll('a.task-mail')].map((a) => a.getAttribute('href'))).toEqual(['/contacts/?uid=a%20b']);
  }
});

test('a task shows the wiki pages that link to it; one about a page leads there by its id', async () => {
  const about = task('/cal/work/lisbon.ics', 'Lisbon', { url: 'https://c.example/wiki/?space=S1&id=p1', sort_order: 1 });
  for (const view of ['list', 'board']) {
    const { root } = await show(`/tasks/?list=${encodeURIComponent('acc|/cal/work/')}&view=${view}`, { 'GET /api/tasks': [about] });
    expect([...root.querySelectorAll('a.task-mail')].map((a) => a.getAttribute('href'))).toEqual(['/wiki/?space=S1&id=p1']);
  }
  const r = await show(`/tasks/?uid=${report.uid}`, {
    'GET /api/tasks': [report], 'GET /api/linked-pages': [{ id: 'p', space: '', wiki: '', title: 'Numbers', path: 'numbers', changed: '' }],
  });
  expect([...r.root.querySelectorAll('#task-form .task-pages a')].map((a) => a.getAttribute('href'))).toEqual(['/wiki/?path=numbers']);
  expect(r.requests.calls.filter((c) => c.path === '/api/linked-pages').map((c) => c.url)).toEqual([`/api/linked-pages?kind=task&id=${encodeURIComponent(report.uid)}`]);
});
