import { expect, test, vi } from 'vitest';
import { render, mockRequests, mockStream, memoryStorage, type RouteResponse } from '@tiaforge-ui/sinter/testing';
import * as helpers from '../src/sinter.helpers.ts';
import * as wiki from '../src/actions/wiki.ts';
import { setLiveEditor } from '../src/lib/wiki-live.ts';
import { wikiEditorText } from '../src/lib/wiki.ts';
import '../src/islands/common.ts';                 // data-shortcut keys
import { messages } from '../src/test-messages.ts';
import page from './index.html?raw';
import { parse } from '@tiaforge-ui/sinter-markdown';
import { app, scripts, noteLinks } from '../src/test-components.ts';
import '../src/test-dom.ts';                 // jsdom: dialogs, popovers, commandfor

const API = '/wiki-api/admin/api';
const PAGES = `${API}/collections/pages`;
const user = { display_name: 'Demo User', has_settings: true, has_caldav: true, oidc_enabled: false, map_url: '', wiki_max_file_mb: 1024 };

const node = (id: string, title: string, path: string, parent: string | null, children = 0) =>
  ({ id, title, path, slug: path.split('/').pop()!, parent_id: parent, depth: path.split('/').length, children, position: id, status: 'draft', published: false });
const tree = [node('t', 'Travel', 'travel', null, 2), node('p', 'Packing', 'travel/packing', 't'), node('l', 'Lisbon', 'travel/lisbon', 't'), node('h', 'Home', 'home', null)];

const text = (value: string) => ({ type: 'text', value });
const link = (url: string, label: string) => ({ type: 'link', url, children: [text(label)] });
const entry = (id: string, extra: object = {}) => {
  const n = tree.find((x) => x.id === id)!;
  return {
    id, collection: 'pages', slug: n.slug, path: n.path, parent_id: n.parent_id, rev: 3, status: 'draft', changed: true, position: id,
    data: { title: n.title, slug: n.slug, body: 'Take the [list](entry:p~packing).' }, created_by: 'u', updated_by: 'u', created_at: '2026-12-01T10:00:00Z', updated_at: '2026-12-02T10:00:00Z',
    published_at: null, publish_at: null, unpublish_at: null, ...extra,
  };
};
const lisbon = entry('l', {
  published_at: '2026-12-02T10:00:00Z', public: false,
  // (read by its path: the address in place of the link)
  data: { title: 'Lisbon', slug: 'lisbon', body: 'Take the [list](/wiki/?path=travel/packing).' },
  links: {}, breadcrumbs: [{ id: 't', title: 'Travel', path: 'travel' }],
  md: { body: { type: 'root', children: [{ type: 'paragraph', children: [text('Take the '), link('/wiki/?path=travel/packing', 'list'), link('#missing', 'gone'), link('https://example.com/', 'site')] }] } },
});
const conflict = (body: string) => ({ status: 409, body: { code: 'conflict', message: 'stale', current: entry('l', { rev: 9, data: { title: 'Lisbon', slug: 'lisbon', body } }) } });
const home = { id: 'home', name: '', personal: true, role: 'owner', created_at: null };
const family = { id: 'S1', name: 'Family', personal: false, role: 'owner', created_at: '2026-12-01T10:00:00Z' };

async function show(url = '/wiki/', routes: Record<string, RouteResponse> = {}, storage = memoryStorage(), own: Record<string, unknown> = {}) {
  const requests = mockRequests({
    'GET /api/notices': [], 'GET /api/user': user,
    [`GET ${API}/spaces`]: { items: [home, family], can_create: true },
    'GET /api/wiki/encrypted': [], 'GET /api/pgp/vault': { status: 204, body: null },
    'GET /api/calendars': [], 'GET /api/tasks': [],
    [`GET ${API}/me`]: { id: 'u', via: 'host', scopes: [], name: 'Demo User' },
    [`GET ${PAGES}/tree`]: { items: tree },
    [`GET ${PAGES}/by-path`]: (call) => (new URL(call.url, 'http://x').searchParams.get('path') === 'travel/lisbon' ? lisbon : { status: 404, body: { code: 'not_found', message: 'no' } }),
    [`GET ${PAGES}/entries`]: { items: [{ ...entry('h'), cursor: 'c' }], next: null },
    [`GET ${PAGES}/entries/l/backlinks`]: { items: [{ id: 'h', collection: 'pages', title: 'Home', path: 'home', fields: ['body'], status: 'draft' }] },
    [`GET ${API}/search`]: { items: [{ id: 'l', collection: 'pages', title: 'Lisbon', path: 'travel/lisbon', status: 'draft', snippet: { text: 'the tram', highlights: [[4, 8]], parts: [{ text: 'the ', hit: false }, { text: 'tram', hit: true }] } }], next: null },
    [`GET ${API}/media`]: { items: [], next: null },
    [`GET ${PAGES}/entries/l`]: entry('l'),
    ...routes,
  });
  const stream = mockStream();
  const actions = { ...noteLinks, wiki: { ...wiki, ...own }, notify: { status: () => ({ supported: false, permission: 'default', enabled: false }), toggle: async (s: unknown) => s } };
  const r = await render(page, { ...app,
    messages, requests, actions, helpers, locale: 'en', url, storage,
    streams: { '/api/events/stream': mockStream(), [`${API}/events`]: stream },
    scripts: { ...app.scripts, 'wiki-checklist': scripts['wiki-checklist'] },
  });
  await r.settle();
  return { ...r, requests, stream };
}

type Shown = Awaited<ReturnType<typeof show>>;
const sent = (r: Shown, method: string) => r.requests.calls.filter((c) => c.method === method);
const words = (el: Element | null | undefined) => el?.textContent?.replace(/\s+/g, ' ').trim();
const click = async (r: Shown, selector: string, label?: string) => {
  const el = [...r.root.querySelectorAll<HTMLElement>(selector)].find((e) => !label || words(e) === label);
  expect(el, `${selector} ${label ?? ''}`).toBeTruthy();
  el!.click();
  await r.settle();
};
function type(input: Element | null, value: string) {
  (input as HTMLInputElement).value = value;
  input!.dispatchEvent(new Event(input instanceof HTMLSelectElement ? 'change' : 'input', { bubbles: true }));
}
/** the page asked for last: a new page or a move shows another path of this page */
const shownPath = (r: Shown) => sent(r, 'GET').filter((c) => c.url.includes('/by-path')).map((c) => new URL(c.url, 'http://x').searchParams.get('path')).at(-1);
const menu = (r: Shown, item: string) => click(r, '#wiki-page-menu button', item);

test('the start shows the tree and the pages changed last', async () => {
  const r = await show();
  expect([...r.root.querySelectorAll('.wiki-tree-link')].map((a) => [words(a), a.getAttribute('href')])).toEqual([
    ['Travel', '/wiki/?path=travel'], ['Packing', '/wiki/?path=travel/packing'], ['Lisbon', '/wiki/?path=travel/lisbon'], ['Home', '/wiki/?path=home'],
  ]);
  expect(words(r.root.querySelector('.wiki-recent strong'))).toBe('Home');
  // a page's children fold away
  await click(r, '.wiki-fold');
  expect([...r.root.querySelectorAll('.wiki-tree-link')].map(words)).toEqual(['Travel', 'Home']);
});

test('the top pages of the tree and those in lists have a mark from their title', async () => {
  const r = await show();
  const marks = (within: string) => [...r.root.querySelectorAll(`${within} .page-mark`)].map((x) => x.querySelector('[data-tm-icon]')?.getAttribute('data-tm-icon') ?? x.getAttribute('data-sign'));
  expect(marks('.wiki-tree')).toEqual(['plane', 'house']);
  expect(marks('.wiki-recent')[0]).toBe('house');
});

test('a page shows its text, its links, the pages above and those that link to it', async () => {
  const r = await show('/wiki/?path=travel/lisbon');
  expect(words(r.root.querySelector('.wiki-title'))).toBe('Lisbon');
  expect(words(r.root.querySelector('.wiki-crumbs'))).toBe('Travel');
  const links = [...r.root.querySelectorAll('.wiki-text a')];
  expect(links.map((a) => [a.getAttribute('href'), a.getAttribute('target')])).toEqual([['/wiki/?path=travel/packing', null], ['#missing', null], ['https://example.com/', '_blank']]);
  expect(words(r.root.querySelector('.wiki-related'))).toContain('Home');
  expect(words(r.root.querySelector('.wiki-tree-link[aria-current=page]'))).toBe('Lisbon');
});

test('the page before stays, buttons included, until the next one is loaded', async () => {
  const packing = { ...lisbon, id: 'p', path: 'travel/packing', data: { ...lisbon.data, title: 'Packing' } };
  const r = await show('/wiki/?path=travel/lisbon', {
    [`GET ${PAGES}/by-path`]: (call) => (call.url.includes('packing') ? packing : lisbon),
    [`GET ${PAGES}/entries/p/backlinks`]: { items: [] },
  });
  const button = r.root.querySelector('.wiki-actions button');
  r.root.querySelector<HTMLElement>('.wiki-text a')!.click();
  // (the request is answered by settle())
  await expect.poll(() => r.root.querySelector('.wiki-article')?.getAttribute('aria-busy')).toBe('true');
  expect(r.root.querySelector('.wiki-actions button')).toBe(button);
  expect(r.root.querySelector('.wiki-content progress')).toBeNull();
  await r.settle();
  expect(words(r.root.querySelector('.wiki-title'))).toBe('Packing');
  expect(r.root.querySelector('.wiki-actions button')).toBe(button);
  expect(r.root.querySelector('.wiki-article')!.hasAttribute('aria-busy')).toBe(false);
});

test('a path without a page says so', async () => {
  const r = await show('/wiki/?path=nowhere');
  expect(words(r.root.querySelector('.wiki-content [role=alert]'))).toBe(messages.en.wiki_noPage);
});

test('a search takes the tree\'s place and marks the words', async () => {
  const r = await show('/wiki/?q=tram');
  expect(words(r.root.querySelector('.wiki-hits mark'))).toBe('tram');
  expect(r.root.querySelector('.wiki-hits a')!.getAttribute('href')).toBe('/wiki/?path=travel/lisbon&q=tram');
  expect(r.root.querySelector('.wiki-tree')).toBeNull();
});

test('a new page is made below the one shown and opened', async () => {
  const r = await show('/wiki/?path=travel/lisbon', { [`POST ${PAGES}/entries`]: { ...entry('l'), id: 'n', path: 'travel/lisbon/food' } });
  await menu(r, 'New page below');
  type(r.root.querySelector('#wiki-form input'), 'Food');
  await r.settle();
  await click(r, '#wiki-form button[type=submit]');
  const [post] = sent(r, 'POST');
  expect(post!.body).toEqual({ parent_id: 'l', data: { title: 'Food' } });
  expect(new Headers(post!.headers).get('x-cms-request')).toBe('1');
  expect(shownPath(r)).toBe('travel/lisbon/food');
});

const withTemplates = [...tree, node('m', 'Templates', 'templates', null, 1), node('k', 'Trip', 'templates/trip', 'm')]
  .map((n) => ({ ...n, slug: n.path.split('/').at(-1)! }));

test('a new page can start from a template', async () => {
  const r = await show('/wiki/?path=travel/lisbon', {
    [`GET ${PAGES}/tree`]: { items: withTemplates },
    [`GET ${PAGES}/entries/k`]: { ...entry('l'), id: 'k', data: { title: 'Trip', body: '- [ ] Passport' } },
    [`POST ${PAGES}/entries`]: { ...entry('l'), id: 'n', path: 'travel/lisbon/rome' },
  });
  await menu(r, 'New page below');
  type(r.root.querySelector('#wiki-form input'), 'Rome');
  const select = r.root.querySelectorAll<HTMLSelectElement>('#wiki-form select')[1]!;
  expect([...select.options].map(words)).toEqual(['None', 'Trip']);
  type(select, 'k');
  await r.settle();
  await click(r, '#wiki-form button[type=submit]');
  expect(sent(r, 'POST')[0]!.body).toEqual({ parent_id: 'l', data: { title: 'Rome', body: '- [ ] Passport' } });
});

test('without templates the form for a new page does not speak of them', async () => {
  const r = await show('/wiki/?path=travel/lisbon');
  await menu(r, 'New page below');
  expect(r.root.querySelectorAll('#wiki-form select')).toHaveLength(1);
});

test('a page is saved as a template, unticked, the page for templates made when there is none', async () => {
  const ticked = { [`GET ${PAGES}/entries/l`]: entry('l', { data: { title: 'Lisbon', slug: 'lisbon', body: '- [x] Tram' } }) };
  const r = await show('/wiki/?path=travel/lisbon', {
    ...ticked,
    [`POST ${PAGES}/entries`]: (call) => ({ ...entry('l'), id: 'new', path: (call.body as { parent_id: string | null }).parent_id ? 'templates/lisbon' : 'templates' }),
  });
  await menu(r, 'Save as template');
  expect(sent(r, 'POST').map((c) => c.body)).toEqual([
    { parent_id: null, data: { title: 'Templates', body: messages.en.wiki_templatesText } },
    { parent_id: 'new', data: { title: 'Lisbon', body: '- [ ] Tram' } },
  ]);
  expect(shownPath(r)).toBe('templates/lisbon');
  const taken = await show('/wiki/?path=travel/lisbon', { ...ticked, [`GET ${PAGES}/tree`]: { items: withTemplates }, [`POST ${PAGES}/entries`]: { status: 422, body: { code: 'validation_failed', message: 'no' } } });
  await menu(taken, 'Save as template');
  expect(sent(taken, 'POST').map((c) => (c.body as { parent_id: string }).parent_id)).toEqual(['m']);
  expect(taken.root.textContent).toContain(messages.en.wiki_templateTaken);
});

const edit = async (r: Shown, value: string) => {
  await click(r, '.wiki-toolbar button', 'Edit');
  r.root.querySelector('.rv')!.dispatchEvent(new CustomEvent('change', { detail: value, bubbles: true }));
  await r.settle();
};

test('files pasted into the editor are uploaded and put in their places; one that fails leaves none, and is said', async () => {
  let count = 0;
  const r = await show('/wiki/?path=travel/lisbon', {
    [`POST ${API}/media`]: () => (++count === 1 ? { status: 413, body: {} } : { url: '/wiki-api/media/f/image.png', filename: 'image.png', alt: '', mime_type: 'image/png' }),
  });
  await click(r, '.wiki-toolbar button', 'Edit');
  const editor = r.root.querySelector('.rv')!, placed: unknown[] = [];
  editor.addEventListener('rt-place', (e) => placed.push((e as CustomEvent).detail));
  const file = (name: string) => new File(['x'], name, { type: 'image/png' });
  editor.dispatchEvent(new CustomEvent('files', { detail: { files: [{ id: '1', file: file('large.png') }, { id: '2', file: file('image.png') }] }, bubbles: true }));
  await r.flush();
  expect(r.root.querySelector<HTMLButtonElement>('.wiki-editor button[type=submit]')!.disabled).toBe(true);
  await r.settle();
  expect(placed).toEqual([{ id: '1', markdown: null }, { id: '2', markdown: '![](/wiki-api/media/f/image.png)', block: true }]);
  expect(words(r.root.querySelector('.wiki-file-error'))).toBe(messages.en.wiki_fileRefused);
  expect(r.root.querySelector<HTMLButtonElement>('.wiki-editor button[type=submit]')!.disabled).toBe(false);
});

test('an edit is saved over the revision it started from', async () => {
  const r = await show('/wiki/?path=travel/lisbon', { [`PATCH ${PAGES}/entries/l`]: entry('l', { rev: 4 }) });
  await edit(r, 'Tram 28');
  await click(r, '.wiki-editor button[type=submit]');
  const [patch] = sent(r, 'PATCH');
  expect(patch!.body).toEqual({ data: { title: 'Lisbon', body: 'Tram 28' } });
  expect(new Headers(patch!.headers).get('if-match')).toBe('"3"');
  expect(r.root.querySelector('.wiki-editor')).toBeNull();
});

test('the text has one button to put things in, a table among them, and its menus speak the page\'s language', async () => {
  const r = await show('/wiki/?path=travel/lisbon');
  await click(r, '.wiki-toolbar button', 'Edit');
  expect(r.root.querySelector('[data-rt-command=insert]')!.getAttribute('aria-label')).toBe(messages.en.wiki_rtInsert);
  const text = wikiEditorText();
  expect(Object.entries(text).filter(([k, v]) => /column|row|cell|table/i.test(k) && !(typeof v === 'function' ? (v as (...a: unknown[]) => string)('Alice', 3) : v))).toEqual([]);
  expect(text.writingInColumn!('Alice')).toContain('Alice');
});

test('the text edited is the stored one, whose links follow a moved page', async () => {
  const r = await show('/wiki/?path=travel/lisbon', { [`PATCH ${PAGES}/entries/l`]: entry('l', { rev: 4 }) });
  await click(r, '.wiki-toolbar button', 'Edit');
  type(r.root.querySelector('.wiki-editor input'), 'Lisbon!');
  await click(r, '.wiki-editor button[type=submit]');
  expect(sent(r, 'PATCH')[0]!.body).toEqual({ data: { title: 'Lisbon!', body: 'Take the [list](entry:p~packing).' } });
});

test('a page changed elsewhere meanwhile is put together with the draft and saved', async () => {
  let first = true;
  const r = await show('/wiki/?path=travel/lisbon', { [`PATCH ${PAGES}/entries/l`]: () => (first ? ((first = false), conflict('Take the [list](entry:p~packing).\n\nTheirs.')) : entry('l', { rev: 10 })) });
  await edit(r, 'Please take the [list](entry:p~packing).');
  await click(r, '.wiki-editor button[type=submit]');
  const again = sent(r, 'PATCH').at(-1)!;
  expect(again.body).toEqual({ data: { title: 'Lisbon', body: 'Please take the [list](entry:p~packing).\n\nTheirs.' } });
  expect(new Headers(again.headers).get('if-match')).toBe('"9"');
  expect(r.root.querySelector('.wiki-editor')).toBeNull();
});

test('where both changed the same words, both stand in the text and nothing is saved', async () => {
  let first = true;
  const r = await show('/wiki/?path=travel/lisbon', { [`PATCH ${PAGES}/entries/l`]: () => (first ? ((first = false), conflict('Take the tram.')) : entry('l', { rev: 10 })) });
  await edit(r, 'Take the ferry.');
  await click(r, '.wiki-editor button[type=submit]');
  expect(words(r.root.querySelector('.wiki-editor [role=alert]'))).toBe(messages.en.wiki_merged);
  expect(sent(r, 'PATCH').length).toBe(1);
  await click(r, '.wiki-editor button[type=submit]');
  const again = sent(r, 'PATCH').at(-1)!;
  expect(new Headers(again.headers).get('if-match')).toBe('"9"');
  const { body } = (again.body as { data: { body: string } }).data;
  expect(body).toContain('tram');
  expect(body).toContain('ferry');
  expect(r.root.querySelector('.wiki-editor')).toBeNull();
});

test('edited live, the shared text is what is saved', async () => {
  const r = await show('/wiki/?path=travel/lisbon');
  await edit(r, 'Mine');
  const saved: string[] = [];
  setLiveEditor({ joined: true, save: async (title, body) => (saved.push(title, body), { ...entry('l', { rev: 4 }), id: 'l', rev: 4, data: { title, body } }), discard: async () => {} });
  try { await click(r, '.wiki-editor button[type=submit]'); } finally { setLiveEditor(null); }
  expect(saved).toEqual(['Lisbon', 'Mine']);
  expect(sent(r, 'PATCH')).toEqual([]);
  expect(r.root.querySelector('.wiki-editor')).toBeNull();
});

test('Cancel drops what was typed here, and what others typed only when that is said', async () => {
  const cancel = async (left: boolean) => {
    const r = await show('/wiki/?path=travel/lisbon');
    await edit(r, 'Mine');
    const asked: boolean[] = [];
    setLiveEditor({ joined: true, save: async () => { throw new Error('no'); }, discard: async (_, all) => (asked.push(all), left && !all) });
    await click(r, '.wiki-editor-actions button', messages.en.tasks_cancel);
    await click(r, '.wiki-editor-actions button', messages.en.wiki_discardButton);
    return { r, asked };
  };
  try {
    const { r, asked } = await cancel(false);
    expect(asked).toEqual([false]);
    expect(r.root.querySelector('.wiki-editor')).toBeNull();
    const other = await cancel(true);
    expect(other.asked).toEqual([false]);
    expect(other.r.root.querySelector('.wiki-editor')).not.toBeNull();
  } finally { setLiveEditor(null); }
});

const inSpace = (r: Shown) => r.requests.calls.filter((c) => c.url.includes('/collections/pages')).map((c) => new URL(c.url, 'http://x').searchParams.get('space'));

test('a shared wiki: every request and link names it', async () => {
  const r = await show('/wiki/?space=S1&path=travel/lisbon', { [`PATCH ${PAGES}/entries/l`]: entry('l', { rev: 4 }), [`POST ${PAGES}/entries`]: { ...entry('l'), id: 'n', path: 'travel/lisbon/food' } });
  expect(words(r.root.querySelector('.wiki-heading'))).toBe('Family');
  expect(r.root.querySelector('.wiki-heading button')!.getAttribute('popovertarget')).toBe('wiki-space-menu');
  expect(r.root.querySelector('.wiki-tree-link')!.getAttribute('href')).toBe('/wiki/?space=S1&path=travel');
  await edit(r, 'Mine');
  await click(r, '.wiki-editor button[type=submit]');
  await menu(r, 'New page below');
  type(r.root.querySelector('#wiki-form input'), 'Food');
  await r.settle();
  await click(r, '#wiki-form button[type=submit]');
  expect(sent(r, 'PATCH').length + sent(r, 'POST').length).toBe(2);
  expect(new Set(inSpace(r))).toEqual(new Set(['S1']));
  // the user's own needs no name
  expect(new Set(inSpace(await show('/wiki/?path=travel/lisbon')))).toEqual(new Set([null]));
});

test('who only reads a shared wiki sees nothing to change it with', async () => {
  const r = await show('/wiki/?space=S1&path=travel/lisbon', { [`GET ${API}/spaces`]: { items: [home, { ...family, role: 'viewer' }], can_create: true } });
  expect(words(r.root.querySelector('.wiki-title'))).toBe('Lisbon');
  expect([...r.root.querySelectorAll('#wiki-page-menu button')].map(words)).toEqual([messages.en.wiki_remind, 'History']);
  expect([...r.root.querySelectorAll('button')].map(words).filter((w) => w === 'Edit' || w === 'New page')).toEqual([]);
  expect(r.root.querySelector('[data-al-drag]')).toBeNull();
  expect([...r.root.querySelectorAll('#wiki-space-menu button')].map(words)).toEqual(['New wiki…', 'People…', 'AI agents…']);
});

test('a shared wiki the user is not in says so', async () => {
  const none = { status: 404, body: { code: 'not_found', message: 'no' } };
  const r = await show('/wiki/?space=S9', { [`GET ${PAGES}/tree`]: none, [`GET ${PAGES}/entries`]: none });
  expect(words(r.root.querySelector('.wiki-side [role=alert] span'))).toBe(messages.en.wiki_noSpace);
  expect(r.root.querySelectorAll('.wiki-side [role=alert]').length).toBe(1);
});

test('an owner adds people by address and hears why not', async () => {
  let known = false;
  const people = [{ id: 'u', name: 'Demo User', role: 'owner', added_at: '' }];
  const r = await show('/wiki/?space=S1', {
    [`GET ${API}/spaces/S1/members`]: () => ({ items: [...people] }),
    [`POST ${API}/spaces/S1/members`]: () => (known ? (people.push({ id: 'a|b', name: 'Alice', role: 'editor', added_at: '' }), { status: 201, body: people[1] }) : { status: 404, body: { code: 'person_not_found', message: 'no' } }),
    [`PATCH ${API}/spaces/S1/members/a%7Cb`]: { id: 'a|b', role: 'viewer', added_at: '' },
  });
  await click(r, '#wiki-space-menu button', 'People…');
  expect(words(r.root.querySelector('.wiki-people li'))).toContain('Demo User (you)');
  type(r.root.querySelector('#wiki-people input[type=email]'), 'alice@acme.example');
  await r.settle();
  await click(r, '#wiki-people button[type=submit]');
  expect(words(r.root.querySelector('#wiki-people [role=alert]'))).toBe(messages.en.wiki_personNotFound);
  known = true;
  await click(r, '#wiki-people button[type=submit]');
  expect(sent(r, 'POST').at(-1)!.body).toEqual({ email: 'alice@acme.example', role: 'editor' });
  expect(r.root.querySelectorAll('.wiki-people li').length).toBe(2);
  type(r.root.querySelectorAll('.wiki-people select')[1]!, 'viewer');
  await r.settle();
  expect(sent(r, 'PATCH').at(-1)!.body).toEqual({ role: 'viewer' });
});

test('what AI agents may do in a wiki is chosen from its menu', async () => {
  const claude = { id: 'a1', name: 'Claude', client_host: 'claude.ai', returns_to: 'localhost', created_at: 0, last_used_at: null, access: { all_mail: true, wikis: [{ space: 'home', add: true }] } };
  const other = { ...claude, id: 'a2', name: 'Other', access: { wikis: [{ space: 'S1' }] } };
  let refuse = false;
  const r = await show('/wiki/?space=S1', {
    'GET /api/agents': () => [claude, other],
    'PUT /api/agent': () => (refuse ? { status: 400, body: { error: 'nothing' } } : claude),
  });
  // (asked for only when it is opened)
  expect(r.requests.calls.some((c) => c.url.startsWith('/api/agents'))).toBe(false);
  await click(r, '#wiki-space-menu button', 'AI agents…');
  const dialog = r.root.querySelector<HTMLDialogElement>('#wiki-agents')!;
  const selects = () => [...dialog.querySelectorAll('select')];
  expect(selects().map((s) => s.value)).toEqual(['none', 'read']);
  expect(dialog.querySelector('[role=note]')).toBeNull();
  type(selects()[0]!, 'add');
  await r.settle();
  expect(words(dialog.querySelector('[role=note]'))).toBe(messages.en.agents_sharedWarning);
  await click(r, '#wiki-agents button[type=submit]');
  expect(sent(r, 'PUT').map((c) => c.body)).toEqual([{ id: 'a1', access: { all_mail: true, all_wikis: false, wikis: [{ space: 'home', add: true }, { space: 'S1', add: true, on_purpose: true }] } }]);
  expect(dialog.open).toBe(false);
  refuse = true;
  await click(r, '#wiki-space-menu button', 'AI agents…');
  type(selects()[1]!, 'none');
  await r.settle();
  await click(r, '#wiki-agents button[type=submit]');
  expect(words(dialog.querySelector('[role=alert]'))).toBe(messages.en.agents_lastAccess);
  expect(dialog.open).toBe(true);
});

test('a page is made public and its link shown', async () => {
  const r = await show('/wiki/?path=travel/lisbon', { [`POST ${PAGES}/entries/l/share`]: entry('l', { public: true }) });
  await menu(r, 'Public access…');
  expect(r.root.querySelector('.wiki-public-link')).toBeNull();
  await click(r, '#wiki-public button', 'Make public');
  expect(r.root.querySelector<HTMLInputElement>('.wiki-public-link')!.value).toMatch(/\/s\/l$/);
  expect([...r.root.querySelectorAll('#wiki-public button')].map(words)).toContain('Stop public access');
});

test('cancel asks before it drops changes', async () => {
  const r = await show('/wiki/?path=travel/lisbon');
  await edit(r, 'Mine');
  await click(r, '.wiki-editor-actions button', 'Cancel');
  expect(r.root.querySelector('.wiki-editor')).not.toBeNull();
  await click(r, '.wiki-editor-actions button', 'Discard');
  expect(r.root.querySelector('.wiki-editor')).toBeNull();
  expect(sent(r, 'PATCH')).toEqual([]);
});

test('a move from the dialog changes the address shown', async () => {
  const r = await show('/wiki/?path=travel/lisbon', { [`POST ${PAGES}/entries/l/move`]: entry('l', { path: 'home/lisbon' }) });
  await menu(r, 'Move…');
  const [parent] = r.root.querySelectorAll('#wiki-move select');
  // neither the page itself nor, for a page with pages below it, those
  expect([...parent!.querySelectorAll('option')].map((o) => o.value)).toEqual(['', 't', 'p', 'h']);
  type(parent!, 'h');
  await r.settle();
  await click(r, '#wiki-move button[type=submit]');
  expect(sent(r, 'POST')[0]!.body).toEqual({ parent_id: 'h', after: null });
  expect(shownPath(r)).toBe('home/lisbon');
});

test('deleting takes the pages below, the deepest first', async () => {
  const gone: string[] = [];
  const del = (call: { url: string }) => (gone.push(call.url.match(/entries\/(\w+)/)![1]!), { status: 204, body: null });
  const travel = entry('t', { links: {}, breadcrumbs: [], md: { body: { type: 'root', children: [] } } });
  const r = await show('/wiki/?path=travel', {
    [`GET ${PAGES}/by-path`]: travel, [`GET ${PAGES}/entries/t/backlinks`]: { items: [] },
    [`DELETE ${PAGES}/entries/t`]: del, [`DELETE ${PAGES}/entries/p`]: del, [`DELETE ${PAGES}/entries/l`]: del,
  });
  await menu(r, 'Delete…');
  expect(words(r.root.querySelector('#wiki-delete [role=note]'))).toBe('The 2 pages below it are deleted too.');
  await click(r, '#wiki-delete button', 'Delete');
  expect(gone).toEqual(['l', 'p', 't']);
  expect(words(r.root.querySelector('.wiki-recent strong'))).toBe('Home');
});

test('an old version is shown and restored over the current one', async () => {
  const rev = (n: number, extra: object = {}) => ({ rev: n, created_by: 'u', by_name: null, created_at: `2026-12-0${n}T10:00:00Z`, published: false, current: n === 3, live: false, message: null, ...extra });
  const full = (n: number, body: string) => rev(n, { slug: 'lisbon', parent_id: 't', data: { title: 'Lisbon', body } });
  const r = await show('/wiki/?path=travel/lisbon', {
    [`GET ${PAGES}/entries/l/revisions`]: { items: [rev(3), rev(2)], next: null },
    [`GET ${PAGES}/entries/l/revisions/3`]: full(3, 'new'), [`GET ${PAGES}/entries/l/revisions/2`]: full(2, 'old text'),
    [`POST ${PAGES}/entries/l/revisions/2/restore`]: entry('l', { rev: 4 }),
  });
  await menu(r, 'History');
  await click(r, '.wiki-version-list li:nth-of-type(2) button');
  expect(words(r.root.querySelector('.wiki-version'))).toContain('old text');
  await click(r, '.wiki-version button', 'Restore');
  expect(new Headers(sent(r, 'POST')[0]!.headers).get('if-match')).toBe('"3"');
});

test('the history shows what a version changed, against the one before or any other, or the page as it was', async () => {
  const rev = (n: number) => ({ rev: n, created_by: 'u', by_name: null, created_at: `2026-12-0${n}T10:00:00Z`, published: false, current: n === 3, live: false, message: null });
  const full = (n: number, body: string, data: object = {}) => ({ ...rev(n), slug: 'lisbon', parent_id: 't', data: { title: 'Lisbon', body, ...data } });
  const r = await show('/wiki/?path=travel/lisbon', {
    [`GET ${PAGES}/entries/l/revisions`]: { items: [rev(3), rev(2), rev(1)], next: null },
    [`GET ${PAGES}/entries/l/revisions/3`]: full(3, 'We take the night train.', { stage: 'done' }),
    [`GET ${PAGES}/entries/l/revisions/2`]: full(2, 'We take the morning train.'), [`GET ${PAGES}/entries/l/revisions/1`]: full(1, 'We take the morning train.'),
  });
  await menu(r, 'History');
  // (the comparison is loaded when the first one is shown)
  for (let i = 0; i < 100 && !r.root.querySelector('.wiki-version ins'); i++) { await new Promise((done) => setTimeout(done, 20)); await r.settle(); }
  const marks = (tag: string) => [...r.root.querySelectorAll(`.wiki-version ${tag}`)].map(words);
  expect([marks('del'), marks('ins')]).toEqual([[messages.en.wiki_diffNoStage, 'morning'], [messages.en.wiki_stageDone, 'night']]);
  await click(r, '.wiki-version-list li:nth-of-type(2) button');
  expect(words(r.root.querySelector('.wiki-version'))).toContain(messages.en.wiki_diffNothing);
  // (an older version against a newer one: still from the older to the newer)
  const other = r.root.querySelector<HTMLSelectElement>('.wiki-compare-with select')!;
  other.value = '3';
  other.dispatchEvent(new Event('change', { bubbles: true }));
  await r.settle();
  expect(marks('ins')).toContain('night');
  const whole = r.root.querySelector<HTMLInputElement>('.wiki-version input[value=page]')!;
  whole.checked = true;
  whole.dispatchEvent(new Event('change', { bubbles: true }));
  await r.settle();
  expect(marks('ins')).toEqual([]);
  expect(words(r.root.querySelector('.wiki-version'))).toContain('We take the morning train.');
});

test('the recent changes say who did what, and open the history at a change', async () => {
  const log = (seq: number, op: string, id: string, rev: number, more: object = {}) =>
    ({ seq, at: `2026-12-05T10:0${seq}:00Z`, op, collection: 'pages', id, title: id === 'l' ? 'Lisbon' : 'Old plan', path: id === 'l' ? 'travel/lisbon' : 'old', old_path: null, rev, by: 'u', by_name: 'Alice', message: null, exists: id === 'l', ...more });
  const rev = (n: number) => ({ rev: n, created_by: 'u', by_name: 'Alice', created_at: `2026-12-05T10:0${n}:00Z`, published: false, current: n === 5, live: false, message: null });
  const r = await show('/wiki/?space=fam&view=changes', {
    [`GET ${API}/changes`]: (call) => ({ items: new URL(call.url, 'http://x').searchParams.get('before') ? [log(1, 'publish', 'x', 1)] : [log(5, 'delete', 'x', 1), log(4, 'publish', 'l', 4), log(3, 'publish', 'l', 3)], next: new URL(call.url, 'http://x').searchParams.get('before') ? null : 3 }),
    [`GET ${PAGES}/entries/l/revisions`]: { items: [5, 4, 3, 2].map(rev), next: null },
    [`GET ${PAGES}/entries/l/revisions/4`]: { ...rev(4), data: { title: 'Lisbon', body: 'b' } }, [`GET ${PAGES}/entries/l/revisions/2`]: { ...rev(2), data: { title: 'Lisbon', body: 'a' } },
  });
  const rows = () => [...r.root.querySelectorAll('.wiki-did small')].map(words);
  expect(rows().map((t) => t.split(' · ').slice(0, 2))).toEqual([['Deleted', 'Alice'], ['Changed 2 times', 'Alice']]);
  expect(r.root.querySelectorAll('.wiki-did a')).toHaveLength(1);
  await click(r, 'button', messages.en.wiki_didOlder);
  expect(rows()).toHaveLength(3);
  await click(r, '.wiki-did button');
  expect(r.root.querySelector<HTMLDialogElement>('#wiki-history')!.open).toBe(true);
  expect(sent(r, 'GET').map((c) => c.url).filter((u) => /revisions\/2/.test(u))).toHaveLength(1);
});

test('a change elsewhere reloads the tree and the page', async () => {
  const r = await show('/wiki/?path=travel/lisbon');
  const before = sent(r, 'GET').length;
  r.stream.emit('content', { seq: 1, at: '', op: 'update', collection: 'pages', id: 'l' });
  await r.settle();
  const again = sent(r, 'GET').slice(before).map((c) => c.url);
  expect(again.some((u) => u.includes('/tree'))).toBe(true);
  expect(again.some((u) => u.includes('/by-path'))).toBe(true);
});

test('an old address shows the page where it is now, and a draft written there outlives a failed reload', async () => {
  let gone = false;
  const r = await show('/wiki/?path=old/lisbon', {
    [`GET ${PAGES}/by-path`]: () => (gone ? { status: 404, body: { code: 'not_found', message: 'no' } } : { ...lisbon, moved_from: 'old/lisbon' }),
  });
  expect(words(r.root.querySelector('.wiki-title'))).toBe('Lisbon');
  expect(words(r.root.querySelector('wiki-tree [aria-current=page], .wiki-tree [aria-current=page]'))).toContain('Lisbon');
  await edit(r, 'Mine');
  gone = true;
  r.stream.emit('content', { seq: 1, at: '', op: 'delete', collection: 'pages', id: 'l' });
  await r.settle();
  expect(r.root.querySelector('.wiki-editor')).not.toBeNull();
});

test('a page moved while it is edited keeps the draft, and the save goes to its new address', async () => {
  let moved = false;
  const r = await show('/wiki/?path=travel/lisbon', {
    [`GET ${PAGES}/by-path`]: (call) => ((new URL(call.url, 'http://x').searchParams.get('path') === 'travel/lisbon') !== moved ? { ...lisbon, path: moved ? 'home/lisbon' : 'travel/lisbon' } : { status: 404, body: { code: 'not_found', message: 'no' } }),
    [`PATCH ${PAGES}/entries/l`]: entry('l', { rev: 5, path: 'home/lisbon' }),
  });
  await edit(r, 'Mine');
  moved = true;
  r.stream.emit('content', { seq: 1, at: '', op: 'move', collection: 'pages', id: 'l' });
  await r.settle();
  expect(r.root.querySelector('.wiki-editor')).not.toBeNull();
  await click(r, '.wiki-editor button[type=submit]');
  expect(sent(r, 'PATCH')[0]!.body).toEqual({ data: { title: 'Lisbon', body: 'Mine' } });
  expect(shownPath(r)).toBe('home/lisbon');
  expect(words(r.root.querySelector('.wiki-title'))).toBe('Lisbon');
});

/** Lisbon with a checklist, as the server has it now: a PATCH changes it, unless `refuse` answers instead. */
function checklist(refuse?: () => RouteResponse | null) {
  const now = { rev: 3, body: '- [ ] Tickets\n- [x] Shoes' };
  const data = () => ({ title: 'Lisbon', slug: 'lisbon', body: now.body });
  const routes: Record<string, RouteResponse> = {
    [`GET ${PAGES}/by-path`]: () => ({ ...lisbon, rev: now.rev, data: data(), md: { body: parse(now.body) } }),
    [`GET ${PAGES}/entries/l`]: () => entry('l', { rev: now.rev, data: data() }),
    [`PATCH ${PAGES}/entries/l`]: (call) => {
      const other = refuse?.();
      if (other) return other;
      now.body = (call.body as { data: { body: string } }).data.body;
      now.rev++;
      return entry('l', { rev: now.rev, data: data() });
    },
  };
  return { now, routes };
}
const boxes = (r: Shown) => [...r.root.querySelectorAll<HTMLInputElement>('.wiki-text input[type=checkbox]')];

test('a checklist is ticked in the page, without the editor', async () => {
  const { now, routes } = checklist();
  const r = await show('/wiki/?path=travel/lisbon', routes);
  expect(boxes(r).map((b) => [b.disabled, b.checked, b.getAttribute('aria-label')])).toEqual([[false, false, 'Tickets'], [false, true, 'Shoes']]);
  // one right after the other
  boxes(r)[0]!.click();
  await r.flush();
  const second = boxes(r)[1]!;
  boxes(r)[1]!.click();
  await r.settle();
  // (not drawn anew: the finger or the keyboard on a box stays on it)
  expect(boxes(r)[1]).toBe(second);
  expect(now.body).toBe('- [x] Tickets\n- [ ] Shoes');
  expect(sent(r, 'PATCH').map((c) => new Headers(c.headers).get('if-match'))).toEqual(['"3"', '"4"']);
  expect(boxes(r).map((b) => [b.disabled, b.checked])).toEqual([[false, true], [false, false]]);
});

test('a tick over a page saved meanwhile goes into that; one that fails is taken back', async () => {
  let answer: RouteResponse | null = conflict('x');
  const { now, routes } = checklist(() => { const a = answer; answer = null; return a; });
  const r = await show('/wiki/?path=travel/lisbon', routes);
  boxes(r)[0]!.click();
  await r.settle();
  expect(now.body).toBe('- [x] Tickets\n- [x] Shoes');
  answer = { status: 500, body: {} };
  boxes(r)[0]!.click();
  await r.settle();
  expect(boxes(r)[0]!.checked).toBe(true);
  expect(words(r.root.querySelector('.wiki-article [role=alert]'))).toBe(messages.en.wiki_saveError);
  // an item that is gone
  now.body = '- [x] Shoes';
  boxes(r)[0]!.click();
  await r.settle();
  expect(words(r.root.querySelector('.wiki-article [role=alert]'))).toBe(messages.en.wiki_tickGone);
  expect(boxes(r).map((b) => b.getAttribute('aria-label'))).toEqual(['Shoes']);
});

test('who only reads cannot tick', async () => {
  const { routes } = checklist();
  const r = await show('/wiki/?space=S1&path=travel/lisbon', { ...routes, [`GET ${API}/spaces`]: { items: [home, { ...family, role: 'viewer' }], can_create: true } });
  expect(boxes(r).map((b) => b.disabled)).toEqual([true, true]);
});

test('a public page says so, and the mark leads to ending it', async () => {
  let open = true;
  const routes: Record<string, RouteResponse> = {
    [`GET ${PAGES}/by-path`]: () => ({ ...lisbon, public: open }),
    [`POST ${PAGES}/entries/l/unshare`]: () => { open = false; return entry('l', { public: false }); },
  };
  const r = await show('/wiki/?path=travel/lisbon', routes);
  await click(r, '.wiki-public-mark', 'Public');
  await click(r, '#wiki-public button', 'Stop public access');
  expect(r.root.querySelector('.wiki-public-mark')).toBeNull();
  expect(r.root.querySelector('.wiki-public-link')).toBeNull();
  // who only reads gets the link
  open = true;
  const reader = await show('/wiki/?space=S1&path=travel/lisbon', { ...routes, [`GET ${API}/spaces`]: { items: [home, { ...family, role: 'viewer' }], can_create: true } });
  expect(reader.root.querySelector('.wiki-public-mark')).toBeNull();
  expect(reader.root.querySelector('.wiki-facts a')!.getAttribute('href')).toMatch(/\/s\/l$/);
});

test('the bar beside the tree sets its width, which is kept for the next visit', async () => {
  const storage = memoryStorage();
  storage.setItem('sn:wiki-width', JSON.stringify({ sideW: 340 }));
  const r = await show('/wiki/', {}, storage);
  const bar = r.root.querySelector<HTMLElement>('.wiki-columns > [role=separator]')!;
  expect(bar.getAttribute('aria-valuenow')).toBe('340');
  expect(bar.getAttribute('aria-label')).toBe(messages.en.wiki_resize);
  bar.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }));
  await r.settle();
  expect(JSON.parse(storage.getItem('sn:wiki-width')!).sideW).toBeGreaterThan(340);
});

test('top-level titles start at the edge unless a page beside them can be folded', async () => {
  const flat = await show('/wiki/', { [`GET ${PAGES}/tree`]: { items: [node('h', 'Home', 'home', null)] } });
  expect(flat.root.querySelector('.wiki-leaf')).toBeNull();
  const nested = await show();
  expect(nested.root.querySelector('.wiki-leaf')).not.toBeNull();
});

test('code in a named language is coloured in the page', async () => {
  const body = { type: 'root', children: [{ type: 'code', lang: 'ts', meta: null, value: "const a = 'x';" }, { type: 'code', lang: null, meta: null, value: 'const b' }] };
  const r = await show('/wiki/?path=travel/lisbon', { [`GET ${PAGES}/by-path`]: { ...lisbon, md: { body } } });
  const [ts, plain] = [...r.root.querySelectorAll('.wiki-text pre code')];
  expect(ts.textContent).toBe("const a = 'x';");
  expect(words(ts.querySelector('.hl-keyword'))).toBe('const');
  expect(plain.querySelector('span')).toBeNull();
});

test('a mermaid or d2 block is a diagram, other code stays code', async () => {
  const body = { type: 'root', children: [{ type: 'code', lang: 'mermaid', meta: null, value: 'flowchart LR\n  A --> B' }, { type: 'code', lang: 'd2', meta: null, value: 'a -> b' }, { type: 'code', lang: null, meta: null, value: 'const b' }] };
  const r = await show('/wiki/?path=travel/lisbon', { [`GET ${PAGES}/by-path`]: { ...lisbon, md: { body } } });
  // (its script is left out here: the text holds the place)
  expect([...r.root.querySelectorAll('.wiki-text .wiki-diagram pre code')].map((c) => c.textContent)).toEqual(['flowchart LR\n  A --> B', 'a -> b']);
  expect([...r.root.querySelectorAll('.wiki-text > pre code')].map((c) => c.textContent)).toEqual(['const b']);
});

test('formulas in a line and on their own, other code stays code', async () => {
  const body = { type: 'root', children: [
    { type: 'paragraph', children: [{ type: 'text', value: 'Area $' }, { type: 'inlineCode', value: 'a^2' }, { type: 'text', value: '$, ' }, { type: 'inlineCode', value: 'ls' }] },
    { type: 'code', lang: 'math', meta: null, value: 'a/b' },
  ] };
  const r = await show('/wiki/?path=travel/lisbon', { [`GET ${PAGES}/by-path`]: { ...lisbon, md: { body } } });
  // (its script is left out here: the text holds the place)
  expect([...r.root.querySelectorAll('.wiki-text .wiki-formula code')].map((c) => c.textContent)).toEqual(['a^2', 'a/b']);
  expect(r.root.querySelectorAll('.wiki-text .wiki-formula-block')).toHaveLength(1);
  expect(r.root.querySelector('.wiki-text p')!.textContent).not.toContain('$');
  expect([...r.root.querySelectorAll('.wiki-text p > code')].map((c) => c.textContent)).toEqual(['ls']);
});

const archive = new File(['zip'], 'notes.zip', { type: 'application/zip' });
const imported = (extra: object = {}) => ({
  created: 2, updated: 1, unchanged: 0, media: 3, skipped: [], notes: [],
  entries: [{ file: 'a.md', title: 'A', path: 'a', change: 'created' }, { file: 'travel/b.md', title: 'B', path: 'travel/b', change: 'created' }, { file: 'home.md', title: 'Home', path: 'home', change: 'updated' }],
  ...extra,
});
async function choose(r: Shown, file: File) {
  const input = r.root.querySelector<HTMLInputElement>('#wiki-import input[type=file]')!;
  Object.defineProperty(input, 'files', { value: [file], configurable: true });
  input.dispatchEvent(new Event('change', { bubbles: true }));
  await r.settle();
}

test('an import says what it would do before it does it', async () => {
  const r = await show('/wiki/?space=S1', { [`POST ${PAGES}/import`]: imported() });
  expect(r.root.querySelector('#wiki-space-menu a[download]')?.getAttribute('href')).toBe(`${PAGES}/export?space=S1`);
  await click(r, '#wiki-space-menu button', 'Import Markdown…');
  const button = () => [...r.root.querySelectorAll<HTMLButtonElement>('#wiki-import footer button')].at(-1)!;
  expect(button().disabled).toBe(true);
  await choose(r, archive);
  expect(sent(r, 'POST').map((c) => c.url)).toEqual([`${PAGES}/import?dry_run=true&space=S1`]);
  expect([...r.root.querySelectorAll('.wiki-import-counts li')].map(words)).toEqual(['New pages 2', 'Replaced pages 1', 'Images and files 3']);
  expect([...r.root.querySelectorAll('.wiki-import-files li')].map(words)).toEqual(['Home']);
  const loads = sent(r, 'GET').filter((c) => c.url.includes('/tree')).length;
  await click(r, '#wiki-import footer button', 'Import');
  expect(sent(r, 'POST').at(-1)!.url).toBe(`${PAGES}/import?space=S1`);
  expect(sent(r, 'GET').filter((c) => c.url.includes('/tree')).length).toBe(loads + 1);
  expect(r.root.querySelector<HTMLDialogElement>('#wiki-import')!.open).toBe(false);
});

test('an import that leaves files out says which, and one that cannot be read why', async () => {
  let answer: RouteResponse = { status: 400, body: { code: 'no_markdown', message: 'none' } };
  const r = await show('/wiki/', { [`POST ${PAGES}/import`]: () => answer });
  await click(r, '#wiki-space-menu button', 'Import Markdown…');
  await choose(r, archive);
  expect(words(r.root.querySelector('#wiki-import [role=alert]'))).toBe('There are no Markdown files (.md) in this archive.');
  answer = imported({ skipped: [{ file: 'big.md', message: 'the file is larger than 2 MB' }] });
  await choose(r, archive);
  expect(r.root.querySelector('#wiki-import [role=alert]')).toBeNull();
  await click(r, '#wiki-import footer button', 'Import');
  expect(r.root.querySelector<HTMLDialogElement>('#wiki-import')!.open).toBe(true);
  expect(words(r.root.querySelector('#wiki-import details li'))).toBe('big.md the file is larger than 2 MB');
  expect(words(r.root.querySelector('#wiki-import [role=status]'))).toBe('Imported.');
});

test('who only reads can export, not import', async () => {
  const r = await show('/wiki/?space=S1', { [`GET ${API}/spaces`]: { items: [home, { ...family, role: 'viewer' }], can_create: true } });
  expect(r.root.querySelector('#wiki-space-menu a[download]')).toBeTruthy();
  expect([...r.root.querySelectorAll('#wiki-space-menu button')].map(words)).not.toContain('Import Markdown…');
});

test('"Link to…" finds mails, events, contacts and tasks too, and puts in a link that names the thing itself', async () => {
  const mail = { account_id: 'a', mailbox: 'INBOX', uid: 1, message_id: '<m1@x>', subject: 'Tram tickets', from: 'Ada', sent_at: 1 };
  const r = await show('/wiki/?path=travel/lisbon', {
    'GET /api/email/search': { messages: [mail], has_more: false }, 'GET /api/search': [], 'GET /api/tasks': [],
    'GET /api/contacts': { addressbooks: [], contacts: [{ account_id: 'a', addressbook_href: '/ab/', uid: 'c1', fn_name: 'Tram Office', emails: [], phones: [], addresses: [], org: '', has_photo: false, photo_rev: null }] },
  });
  await click(r, '.wiki-toolbar button', 'Edit');
  // (chosen in the editor's menu "+")
  r.root.querySelector('.wiki-editor [data-rt-editor]')!.dispatchEvent(new CustomEvent('entry', { detail: 'page', bubbles: true }));
  await r.settle();
  expect(r.root.querySelector<HTMLDialogElement>('#wiki-link')!.open).toBe(true);
  expect(r.requests.calls.some((c) => c.path === '/api/email/search')).toBe(false);
  type(r.root.querySelector('#wiki-link input'), 'tram');
  await expect.poll(async () => { await r.settle(); return [...r.root.querySelectorAll('#wiki-link section')].map((s) => words(s.querySelector('h3')) + ': ' + words(s.querySelector('.wiki-hit span'))); })
    .toEqual(['Mail: Tram tickets', 'Contacts: Tram Office']);
  await click(r, '#wiki-link .wiki-hit');
  expect(r.root.querySelector<HTMLDialogElement>('#wiki-link')!.open).toBe(false);
});

test('a page just made opens in the editor, once', async () => {
  const r = await show('/wiki/?path=travel/lisbon&edit=1');
  expect(r.root.querySelector('.wiki-editor')).toBeTruthy();
  expect(new URL(r.url()).searchParams.has('edit')).toBe(false);
});

const deleted = (id: string, title: string, path: string, at: string, extra: object = {}) => ({
  id, entry_id: `e-${id}`, title, slug: path.split('/').pop()!, path, parent_missing: false, was_published: true, created_by: 'u', deleted_by: 'u', deleted_by_name: 'Demo User',
  deleted_at: `2026-12-20T10:${at}Z`, purge_at: `2027-01-19T10:${at}Z`, ...extra,
});
/** deleted for itself first, then the trip with the two pages below it */
const trash = [deleted('4', 'Trip', 'trip', '30:03'), deleted('3', 'Hotel', 'trip/hotel', '30:02'), deleted('2', 'Room', 'trip/hotel/room', '30:01'), deleted('1', 'Old plan', 'trip/plan', '05:00')];

async function openTrash(routes: Record<string, RouteResponse> = {}) {
  const r = await show('/wiki/', {
    [`GET ${PAGES}/trash`]: (call) => (call.url.includes('before=') ? { items: trash.slice(2), next: null } : { items: trash.slice(0, 2), next: '3' }),
    ...routes,
  });
  await click(r, 'button', 'Trash…');
  return r;
}
const rows = (r: Shown) => [...r.root.querySelectorAll('.wiki-trash-list li')];

test('the trash lists a page with those deleted with it, and brings them back parents first', async () => {
  const restored: string[] = [];
  const back = (id: string): RouteResponse => () => { restored.push(id); return entry('l', { path: id === '4' ? 'trip' : `trip/${id}` }); };
  const r = await openTrash({ [`POST ${PAGES}/trash/4/restore`]: back('4'), [`POST ${PAGES}/trash/3/restore`]: back('3'), [`POST ${PAGES}/trash/2/restore`]: back('2') });
  expect(rows(r).map((x) => words(x.querySelector('strong')))).toEqual(['Trip', 'Old plan']);
  expect(words(rows(r)[0])).toContain('With the 2 pages below it');
  await click(r, '.wiki-trash-list button', 'Restore');
  expect(restored).toEqual(['4', '3', '2']);
  expect(r.root.querySelector<HTMLDialogElement>('#wiki-trash')!.open).toBe(false);
  expect(shownPath(r)).toBe('trip');
});

test('a page in the trash is deleted for good only when asked twice', async () => {
  const r = await openTrash({ [`DELETE ${PAGES}/trash/1`]: { status: 204, body: null } });
  rows(r)[1]!.querySelectorAll('button')[1]!.click();
  await r.settle();
  expect(sent(r, 'DELETE')).toEqual([]);
  rows(r)[1]!.querySelectorAll('button')[1]!.click();
  await r.settle();
  expect(sent(r, 'DELETE').map((c) => c.url.split('?')[0])).toEqual([`${PAGES}/trash/1`]);
});

test('what could not be restored is said', async () => {
  const r = await openTrash({ [`POST ${PAGES}/trash/4/restore`]: { status: 500, body: null } });
  await click(r, '.wiki-trash-list button', 'Restore');
  expect(words(r.root.querySelector('#wiki-trash [role=alert]'))).toContain('Not everything could be restored');
  expect(rows(r).length).toBe(2);
});

const workTasks = { account_id: 'acc', href: '/cal/work/', name: 'Work', color: null, is_active: true, has_events: false, has_tasks: true, read_only: false, shared: false };
const reminder = (id: string, url: string) => ({
  key: `acc|${id}`, uid: id, account_id: 'acc', calendar_href: '/cal/work/', href: id, summary: `Task ${id}`, description: '', location: '', status: 'needs-action',
  priority: 0, percent: 0, due: { date: '2099-01-01', time: null, tz: null }, dtstart: null, completed: null, parent_uid: null, sort_order: null, categories: [], rrule: null,
  repeats: null, has_alarm: false, hide_subtasks: false, color: null, list_name: 'Work', read_only: false, days_late: 0, url, mail_mid: null,
});

test('"Remind me" makes a task that leads to the page by its id; the open ones are listed below the page', async () => {
  const r = await show('/wiki/?space=S1&path=travel/lisbon', {
    'GET /api/calendars': [workTasks],
    'GET /api/tasks': [reminder('a', 'https://c.example/de/wiki/?space=S1&id=l'), reminder('b', 'https://c.example/wiki/?id=other')],
    'POST /api/task': reminder('new', ''),
  });
  expect([...r.root.querySelectorAll('.wiki-reminders .cal-task-title')].map(words)).toEqual(['Task a']);
  await menu(r, messages.en.wiki_remind);
  const form = r.root.querySelector<HTMLDialogElement>('#task-form')!;
  expect([form.open, form.querySelector<HTMLInputElement>('input[type=text]')!.value]).toEqual([true, 'Lisbon']);
  form.querySelector('form')!.requestSubmit();
  await r.settle();
  const body = sent(r, 'POST').find((c) => c.path === '/api/task')!.body as { url: string; due: { date: string } };
  expect(new URL(body.url).pathname + new URL(body.url).search).toBe('/wiki/?space=S1&id=l');
  expect(body.due.date).toMatch(/^\d{4}-\d\d-\d\d$/);
});

test('without a task list "Remind me" is off and says why', async () => {
  const r = await show('/wiki/?path=travel/lisbon');
  const button = [...r.root.querySelectorAll<HTMLButtonElement>('#wiki-page-menu button')].find((b) => words(b) === messages.en.wiki_remind)!;
  expect([button.disabled, button.title]).toEqual([true, messages.en.mail_makeTaskNoLists]);
});

test('a link to a page by its id goes on to where it is; one that is gone says so', async () => {
  const r = await show('/wiki/?id=l');
  expect([r.url(), ...r.navigations].some((u) => u.endsWith('/wiki/?path=travel/lisbon'))).toBe(true);
  const gone = await show('/wiki/?id=x', { [`GET ${PAGES}/entries/x`]: { status: 404, body: { code: 'not_found', message: 'no' } } });
  expect(words(gone.root.querySelector('.wiki-content [role=alert]'))).toBe(messages.en.wiki_noPage);
});

test('a page is given a status, another one, and none again', async () => {
  let stage: string | null = null, rev = 3;
  const data = (e: { data: object }) => ({ ...e, rev, data: { ...e.data, stage } });
  const r = await show('/wiki/?path=travel/lisbon', {
    [`GET ${PAGES}/by-path`]: () => data(lisbon), [`GET ${PAGES}/entries/l`]: () => data(entry('l')),
    [`PATCH ${PAGES}/entries/l`]: (call) => { stage = (call.body as { data: { stage: string | null } }).data.stage; rev++; return data(entry('l')); },
  });
  expect(r.root.querySelector('.wiki-stage')).toBeNull();
  await menu(r, 'Add status');
  expect(words(r.root.querySelector('.wiki-stage'))).toBe('Open');
  await click(r, '#wiki-stage-menu button', 'Waiting');
  expect(words(r.root.querySelector('.wiki-stage'))).toBe('Waiting');
  await click(r, '#wiki-stage-menu button', 'Remove status');
  expect(r.root.querySelector('.wiki-stage')).toBeNull();
  // (the status alone is sent, over the revision just read)
  expect(sent(r, 'PATCH').map((c) => [c.body, new Headers(c.headers as HeadersInit).get('If-Match')])).toEqual([
    [{ data: { stage: 'open' } }, '"3"'], [{ data: { stage: 'waiting' } }, '"4"'], [{ data: { stage: null } }, '"5"'],
  ]);
});

const listed = (id: string, stage: string | null, day: number) => ({ ...entry(id, { updated_at: `2026-12-0${day}T10:00:00Z` }), data: { title: tree.find((n) => n.id === id)!.title, stage }, cursor: id });

test('the board shows the pages with a status, a column for each; dragging a card changes it', async () => {
  const r = await show('/wiki/?view=board', {
    [`GET ${PAGES}/entries`]: (call) => (new URL(call.url, 'http://x').searchParams.get('cursor')
      ? { items: [listed('l', 'open', 5), listed('t', null, 6)], next: 'more' } : { items: [listed('h', 'waiting', 2), listed('p', 'open', 1)], next: 'p' }),
    [`GET ${PAGES}/entries/p`]: entry('p'),
    [`PATCH ${PAGES}/entries/p`]: { status: 500, body: {} },
  });
  const cards = () => [...r.root.querySelectorAll('.wiki-card')].map((c) => words(c.querySelector('a')));
  expect(cards()).toEqual(['Lisbon', 'Packing', 'Home']); // the last changed first in each column
  expect(sent(r, 'GET').filter((c) => c.url.includes('/entries?'))).toHaveLength(2); // no further than the pages with one
  expect(words(r.root.querySelector('.wiki-card small'))).toContain('Travel');
  r.root.querySelector('alloy-board, [data-sn-component="alloy-board"], .wiki-board > :last-child')!
    .dispatchEvent(new CustomEvent('move', { bubbles: true, cancelable: true, detail: { key: 'p', group: 'open', toGroup: 'done', before: null, after: null } }));
  await r.settle();
  expect(sent(r, 'PATCH').map((c) => c.body)).toEqual([{ data: { stage: 'done' } }]);
  expect(words(r.root.querySelector('.wiki-board [role=alert]'))).toBe('The status could not be saved.');
  expect(cards()).toEqual(['Lisbon', 'Packing', 'Home']);
});

test('a board without a page says how one gets there; who only reads has nothing to move', async () => {
  const r = await show('/wiki/?view=board');
  expect(words(r.root.querySelector('.wiki-content, main'))).toContain('No page has a status yet');
  const viewer = await show('/wiki/?space=S1&view=board', { [`GET ${API}/spaces`]: { items: [home, { ...family, role: 'viewer' }] }, [`GET ${PAGES}/entries`]: { items: [listed('h', 'open', 1)], next: null } });
  expect(viewer.root.querySelector('.wiki-card a')!.getAttribute('href')).toBe('/wiki/?space=S1&path=home');
  expect(viewer.root.querySelector('.wiki-board button')).toBeNull();
});

const locked = { space: 'S9', name: 'Private', role: 'owner', key: 'message' };

test('an encrypted wiki asks for the passkey, then shows its pages; nothing of it is asked for by URL', async () => {
  let open = false;
  const sealed = { ...lisbon, id: 'a1', path: 'a1', data: { title: 'Secret plans', body: 'the text' }, breadcrumbs: [], md: { body: { type: 'root', children: [{ type: 'paragraph', children: [text('the text')] }] } } };
  const search = vi.fn(async () => [{ id: 'a1', path: 'a1', title: 'Secret plans', snippet: { parts: [{ text: 'tram', hit: true }] } }]);
  const r = await show('/wiki/?space=e.S9&path=a1', { 'GET /api/wiki/encrypted': [locked] }, memoryStorage(), {
    lockOf: async () => ({ lock: open ? 'open' : 'locked' }), unlock: async () => (open = true),
    sealedTree: async () => [{ ...node('a1', 'Secret plans', 'a1', null) }], sealedPage: async () => sealed, sealedLinks: async () => [], sealedSearch: search,
  });
  const content = () => words(r.root.querySelector('.wiki-content'));
  expect(content()).toContain(messages.en.sealed_locked);
  expect(r.root.querySelector('.wiki-title')).toBeNull();
  expect(r.root.querySelector<HTMLInputElement>('.wiki-side input[type=search]')!.disabled).toBe(true);
  await click(r, '.wiki-content .wiki-lock button');
  expect(words(r.root.querySelector('.wiki-title'))).toBe('Secret plans');
  expect(content()).toContain('the text');
  expect(document.title).not.toContain('Secret');
  // what it cannot have is not offered
  const items = (id: string) => [...r.root.querySelectorAll(`#${id} button, #${id} a`)].map(words);
  expect(items('wiki-page-menu')).not.toContain(messages.en.wiki_shareItem);
  expect(items('wiki-page-menu')).not.toContain(messages.en.wiki_templateSave);
  expect(items('wiki-page-menu')).toContain(messages.en.sealed_rename);
  for (const m of ['wiki_exportItem', 'wiki_importItem', 'agents_wikiItem'] as const) expect(items('wiki-space-menu')).not.toContain(messages.en[m]);
  expect(items('wiki-space-menu')).toContain(messages.en.wiki_spaceDeleteItem);
  // the words searched for stay in the page
  type(r.root.querySelector('.wiki-side input[type=search]'), 'tram');
  await expect.poll(async () => { await r.settle(); return words(r.root.querySelector('.wiki-hits mark')); }).toBe('tram');
  expect(search).toHaveBeenCalled();
  expect(r.requests.calls.filter((c) => c.url.startsWith('/wiki-api/') && !/\/(spaces|me)\b/.test(c.url)).map((c) => c.url)).toEqual([]);
  expect(r.requests.calls.map((c) => c.url).join()).not.toContain('tram');
});

test('an encrypted wiki this browser cannot open leads to the settings', async () => {
  const r = await show('/wiki/?space=e.S9', { 'GET /api/wiki/encrypted': [locked] }, memoryStorage(), { lockOf: async () => ({ lock: 'device' }) });
  expect(words(r.root.querySelector('.wiki-content .wiki-lock'))).toContain(messages.en.sealed_device);
  expect(r.root.querySelector('.wiki-content .wiki-lock a')?.getAttribute('href')).toBe('/settings/?tab=encryption');
  expect(r.root.querySelector('.wiki-content .wiki-lock button')).toBeNull();
});

const alices = { id: 'a|b', name: 'Alice', email: 'alice@acme.example', fingerprint: 'ABCD1234', userIds: ['Alice <alice@acme.example>'], change: false };

test('the people of an encrypted wiki: a key is confirmed before it is used, and one who left is made up for', async () => {
  let left = true;
  const people = [{ id: 'u', name: 'Demo User', role: 'owner', added_at: '' }];
  const change = vi.fn(async (_space: string, what: { do: string }, confirmed: string[]) => {
    if (what.do === 'renew') return void (left = false), [];
    if (!confirmed.length) return [alices];
    people.push({ id: 'a|b', name: 'Alice', role: 'editor', added_at: '' });
    return [];
  });
  const r = await show('/wiki/?space=e.S9', {
    'GET /api/wiki/encrypted': () => [{ ...locked, renew: left }],
    [`GET ${API}/spaces/S9/members`]: () => ({ items: [...people] }),
  }, memoryStorage(), { lockOf: async () => ({ lock: 'open' }), sealedTree: async () => [], sealedRecent: async () => [], changePeople: change });
  const dialog = () => words(r.root.querySelector('#wiki-people'));
  await click(r, '.wiki-side [role=note] button');
  await click(r, '#wiki-people [role=note] button');
  expect(change.mock.lastCall!.slice(0, 3)).toEqual(['e.S9', { do: 'renew' }, []]);
  expect(r.root.querySelector('#wiki-people [role=note]')).toBeNull();
  expect(r.root.querySelector('.wiki-side [role=note]')).toBeNull();
  // added only once their key is confirmed
  type(r.root.querySelector('#wiki-people input[type=email]'), alices.email);
  await r.settle();
  await click(r, '#wiki-people button[type=submit]');
  expect(dialog()).toContain('ABCD 1234');
  expect(r.root.querySelector('.wiki-people')).toBeNull();
  await click(r, '#wiki-people footer button', messages.en.sealed_trustAndAdd);
  expect(change.mock.lastCall!.slice(0, 3)).toEqual(['e.S9', { do: 'add', email: alices.email, role: 'editor' }, ['ABCD1234']]);
  expect(r.root.querySelectorAll('.wiki-people li').length).toBe(2);
});

test('a wiki someone gave the user opens once they trust whose key it was', async () => {
  let open = false;
  const accept = vi.fn(async (_space: string, _fingerprint: string) => (open = true, null));
  const r = await show('/wiki/?space=e.S9', { 'GET /api/wiki/encrypted': [{ ...locked, role: 'viewer' }] }, memoryStorage(), {
    lockOf: async () => (open ? { lock: 'open' } : { lock: 'offer', asked: alices }), acceptKey: accept, sealedTree: async () => [], sealedRecent: async () => [],
  });
  expect(words(r.root.querySelector('.wiki-content .wiki-lock'))).toContain('ABCD 1234');
  await click(r, '.wiki-content .wiki-lock button');
  expect(accept.mock.lastCall!.slice(0, 2)).toEqual(['e.S9', 'ABCD1234']);
  expect(r.root.querySelector('.wiki-lock')).toBeNull();
});

test('a new wiki can be an encrypted one only with a key in the vault', async () => {
  const without = await show();
  await click(without, '#wiki-space-menu button', messages.en.wiki_spaceNewItem);
  const choice = (r: Shown) => r.root.querySelector<HTMLInputElement>('#wiki-space input[value=encrypted]')!;
  expect(choice(without).disabled).toBe(true);
  expect(words(without.root.querySelector('#wiki-space'))).toContain(messages.en.sealed_needsVault);

  const make = vi.fn(async (_id: string, name: string) => ({ id: 'e.S9', name, personal: false, role: 'owner', sealed: true }));
  const vault = { revision: 1, keys: [{ fingerprint: 'f' }], devices: [], manifest: null, recovery: null };
  const r = await show('/wiki/', { 'GET /api/pgp/vault': vault }, memoryStorage(), { saveSpace: make, lockOf: async () => ({ lock: 'locked' }) });
  await click(r, '#wiki-space-menu button', messages.en.wiki_spaceNewItem);
  type(r.root.querySelector('#wiki-space input[type=text]'), 'Private');
  choice(r).click();
  await r.settle();
  expect(words(r.root.querySelector('#wiki-space [role=note]'))).toBe(messages.en.sealed_warning);
  await click(r, '#wiki-space button[type=submit]');
  expect(make.mock.calls[0].slice(0, 3)).toEqual(['', 'Private', true]);
});
