import { afterEach, beforeEach, expect, test } from 'vitest';
import { configure } from '@tiaforge-ui/sinter';
import { render, mockRequests, mockStream, type RouteResponse } from '@tiaforge-ui/sinter/testing';
import * as helpers from '../src/sinter.helpers.ts';
import '../src/islands/common.ts';                 // data-shortcut keys
import { m } from '@tiaforge-ui/sinter/messages';
import { messages } from '../src/test-messages.ts';
import page from './index.html?raw';
import { app, noteLinks } from '../src/test-components.ts';
import '../src/test-dom.ts';                 // jsdom: dialogs, popovers, commandfor


const user = { display_name: 'Demo User', has_settings: true, has_caldav: true, oidc_enabled: false, map_url: 'https://maps.example/?q={q}' };
const book = (href: string, name: string) => ({ account_id: 'acc', href, name });
const contact = (uid: string, fn_name: string, extra: object = {}) => ({
  account_id: 'acc', uid, addressbook_href: '/ab/personal/', fn_name, emails: [], phones: [], addresses: [], org: '', company: false, has_photo: false, ...extra,
});
const ada = contact('1', 'Ada Lovelace', {
  emails: [{ value: 'ada@example.com', type_label: 'work' }], phones: [{ value: '+44 1', type_label: 'mobile' }], org: 'Engines Ltd',
  addresses: [{ street: '1 Main St', city: 'London', region: '', postal: 'N1', country: 'UK', type_label: 'home' }],
});
const alan = contact('2', 'Alan Turing', { has_photo: true });
const bob = contact('3', 'Bob Babbage', { addressbook_href: '/ab/work/' });


let confirmAnswer = true;
// As src/sinter.config.ts: geo: links for addresses.
beforeEach(() => { confirmAnswer = true; configure({ confirm: () => confirmAnswer, urlSchemes: ['geo:'] }); });
afterEach(() => configure({ confirm: null as never, urlSchemes: [] }));

const list = { account_id: 'acc', href: '/cal/work/', name: 'Work', color: null, is_active: true, has_events: false, has_tasks: true, read_only: false, server_read_only: false };

/** What the page has of a contact besides the card: nothing, unless a test says so. */
const about: Record<string, RouteResponse> = {
  'GET /api/calendars': [list], 'GET /api/tasks': [], 'GET /api/linked-pages': [], 'GET /api/contact/events': { upcoming: [], past: [] },
  'GET /api/email/search': { messages: [], has_more: false },
  'GET /wiki-api/admin/api/spaces': { items: [{ id: 'home', name: '', personal: true, role: 'owner' }] },
  'GET /wiki-api/admin/api/collections/pages/tree': { items: [] },
};

async function show(routes: Record<string, RouteResponse> = {}, books = [book('/ab/personal/', 'Personal')], url?: string) {
  const calls: Array<[string, unknown[]]> = [], here = new URL(url ?? '/contacts/', 'http://localhost');
  const email = here.searchParams.get('email');
  let asked = false;
  const requests = mockRequests({
    'GET /api/notices': [], 'GET /api/user': user,
    'GET /api/contacts': { addressbooks: books, contacts: [ada, alan, bob] },
    ...about,
    ...routes,
  });
  const stream = mockStream();
  const actions = { ...noteLinks,
    notify: { status: () => ({ supported: false, permission: 'default', enabled: false }), toggle: async (s: unknown) => s },
    share: { native: () => false, prepare: async () => null, send: async () => {}, download: async () => {}, email: async () => {} },
    contacts: {
      wanted: () => { const who = !asked && email ? { email, name: here.searchParams.get('name') ?? '' } : null; asked = true; return who; },
      close: () => '?',
    },
    wikiNote: { save: async (...args: unknown[]) => { calls.push(['wikiNote.save', args.slice(0, 2)]); return { id: 'n', path: 'ada', title: 'Ada', failed: [] }; } },
    maps: { open: async (...args: unknown[]) => { calls.push(['maps.open', args.slice(0, 2)]); } },
  };
  const r = await render(page, { ...app,
    messages, requests, actions, helpers, streams: { '/api/events/stream': stream }, url,
  });
  await r.settle();
  return { ...r, requests, stream, calls };
}

const names = (root: HTMLElement) => [...root.querySelectorAll('main article strong')].map((s) => s.textContent);
const letters = (root: HTMLElement) => [...root.querySelectorAll('main section h2')].map((h) => h.textContent);

function type(input: HTMLInputElement | HTMLSelectElement, value: string) {
  input.value = value;
  input.dispatchEvent(new Event(input instanceof HTMLSelectElement ? 'change' : 'input', { bubbles: true }));
}

async function opened(dialog: HTMLDialogElement, flush: () => Promise<void>) {
  if (!dialog.open) dialog.showModal();   // what commandfor/command="show-modal" does in a browser
  await flush();
  return dialog;
}

async function openDetail(r: Awaited<ReturnType<typeof show>>, name: string) {
  const button = [...r.root.querySelectorAll<HTMLButtonElement>('main article button')].find((b) => b.textContent === name)!;
  button.click();
  await r.settle();
  return shown(r.root);
}

/** The open contact's page. */
const shown = (root: HTMLElement) => root.querySelector<HTMLElement>('.contact-page')!;
const items = (el: HTMLElement, part: string) => [...el.querySelectorAll(`.contact-${part} li`)].map((li) => li.textContent!.replace(/\s+/g, ' ').trim());
const isOpen = (el: HTMLElement) => !el.hidden;

test('lists the contacts by letter, with avatar, first email and phone, org', async () => {
  const { root } = await show();
  expect(letters(root)).toEqual(['A', 'B']);
  expect(names(root)).toEqual(['Ada Lovelace', 'Alan Turing', 'Bob Babbage']);
  const [first, second] = root.querySelectorAll('main article');
  expect(first!.querySelector('[data-tm-avatar]')!.textContent!.trim()).toBe('A');
  expect(first!.querySelector('a[href="mailto:ada@example.com"]')).not.toBeNull();
  expect(first!.querySelector('a[href="tel:+44%201"]')).not.toBeNull();
  expect(first!.querySelector('small[data-tm-muted]')!.textContent).toBe('Engines Ltd');
  expect(second!.querySelector('[data-tm-avatar] img')!.getAttribute('src')).toBe('/api/contact/photo?account_id=acc&uid=2&addressbook_href=%2Fab%2Fpersonal%2F');
  expect(root.querySelector('button[popovertarget="ab-menu"]')).toBeNull();
});

test("mailto: and tel: links encode a vCard's value whole: a ? or & in it prefills nothing", async () => {
  const eve = contact('4', 'Eve', {
    emails: [{ value: 'bob@x.org?bcc=evil@e.org&body=hi', type_label: 'work' }, { value: 'a+b@x.org', type_label: 'home' }],
    phones: [{ value: '+49 30 123;ext=9?x#1', type_label: 'mobile' }],
  });
  const r = await show({ 'GET /api/contacts': { addressbooks: [book('/ab/personal/', 'Personal')], contacts: [eve] } });
  const card = r.root.querySelector('main article')!;
  expect(card.querySelector('a')!.getAttribute('href')).toBe('mailto:bob@x.org%3Fbcc%3Devil@e.org%26body%3Dhi');
  expect(card.querySelectorAll('a')[1]!.getAttribute('href')).toBe('tel:+49%2030%20123%3Bext%3D9%3Fx%231');
  const dialog = await openDetail(r, 'Eve');
  expect([...dialog.querySelectorAll('dd a')].map((a) => a.getAttribute('href'))).toEqual([
    'mailto:bob@x.org%3Fbcc%3Devil@e.org%26body%3Dhi', 'mailto:a%2Bb@x.org', 'tel:+49%2030%20123%3Bext%3D9%3Fx%231',
  ]);
});

test('filters by name, email, org or phone', async () => {
  const { root, flush } = await show();
  const search = root.querySelector<HTMLInputElement>('main input[type=search]')!;
  type(search, 'engines');
  await flush();
  expect(names(root)).toEqual(['Ada Lovelace']);
  type(search, 'zzz');
  await flush();
  expect(names(root)).toEqual([]);
  expect(root.querySelector('main p[data-tm-muted]')!.textContent).toBe('No contacts.');
});

test('with several address books: the menu filters them', async () => {
  const { root, flush } = await show({}, [book('/ab/personal/', 'Personal'), book('/ab/work/', 'Work')]);
  const button = root.querySelector('button[popovertarget="ab-menu"]')!;
  expect(button.textContent).toBe('Address books');
  expect([...root.querySelectorAll('main article')].at(-1)!.querySelector('small[data-tm-muted]')!.textContent).toBe('Work');
  const work = root.querySelectorAll<HTMLInputElement>('#ab-menu input')[1]!;
  expect(work.checked).toBe(true);
  work.checked = false;
  work.dispatchEvent(new Event('change', { bubbles: true }));
  await flush();
  expect(names(root)).toEqual(['Ada Lovelace', 'Alan Turing']);
  expect(button.textContent).toBe('Address books (1/2)');
});

test('a contact opens on a page of its own; an address opens the map', async () => {
  const r = await show();
  const dialog = await openDetail(r, 'Ada Lovelace');
  expect(dialog.querySelector('h1')!.textContent).toBe('Ada Lovelace');
  expect(dialog.querySelector('header small')!.textContent).toBe('Engines Ltd');
  expect(r.root.querySelector<HTMLElement>('.contacts-page')!.hasAttribute('inert')).toBe(true);
  const values = [...dialog.querySelectorAll('dd')].map((d) => d.textContent!.replace(/\s+/g, ' ').trim());
  expect(values).toEqual(['Work ada@example.com', 'Mobile +44 1', 'Home 1 Main St London N1 UK']);
  expect([...dialog.querySelectorAll('dd a[rel] br')].map((br) => br.hidden)).toEqual([false, false, true]);
  const map = dialog.querySelector<HTMLAnchorElement>('dd a[rel]')!;
  expect(map.getAttribute('href')).toBe('geo:0,0?q=1%20Main%20St%2C%20London%2C%20N1%2C%20UK');
  map.click();
  await r.settle();
  expect(r.calls).toEqual([['maps.open', ['1 Main St, London, N1, UK', 'https://maps.example/?q={q}']]]);
  expect(dialog.querySelector('button[popovertarget="share-menu"]')).not.toBeNull();
});

test('the open contact is in the URL: Back leads to the list, a reload opens it again', async () => {
  const r = await show();
  const dialog = await openDetail(r, 'Alan Turing');
  expect(new URL(r.url()).searchParams.get('contact')).toBe('acc|/ab/personal/|2');
  expect(r.history()).toHaveLength(2);
  await r.back();
  await r.settle();
  expect(isOpen(dialog)).toBe(false);
  expect(r.root.querySelector<HTMLElement>('.contacts-page')!.hasAttribute('inert')).toBe(false);

  const again = await show({}, undefined, '/contacts/?contact=' + encodeURIComponent('acc|/ab/personal/|2'));
  const reopened = shown(again.root);
  expect(isOpen(reopened)).toBe(true);
  expect(reopened.querySelector('h1')!.textContent).toBe('Alan Turing');
});

test('creates a contact: empty rows are left out, then the new contact is shown', async () => {
  const r = await show({ 'POST /api/contact': (call) => ({ ...contact('9', 'contacts-Zed'), ...(call.body as object), uid: '9', has_photo: false }) });
  r.root.querySelector<HTMLButtonElement>('button[data-tm-fab]')!.click();
  const form = await opened(r.root.querySelector<HTMLDialogElement>('#contact-form')!, r.flush);
  expect(form.querySelector('h2')!.textContent).toBe('New contact');
  type(form.querySelector<HTMLInputElement>('input[required]')!, ' contacts-Zed ');
  type(form.querySelector<HTMLInputElement>('input[type=email]')!, 'zed@example.com');
  [...form.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent === 'Add address')!.click();
  await r.flush();
  type(form.querySelectorAll<HTMLInputElement>('fieldset:nth-of-type(3) input')[1]!, 'Paris');
  form.querySelector('form')!.requestSubmit();
  await r.settle();
  const post = r.requests.calls.find((c) => c.method === 'POST')!;
  expect(post.body).toEqual({
    account_id: 'acc', addressbook_href: '/ab/personal/', fn_name: 'contacts-Zed', org: '', company: false,
    emails: [{ value: 'zed@example.com', type_label: 'other' }], phones: [],
    addresses: [{ street: '', city: 'Paris', region: '', postal: '', country: '', type_label: 'home' }],
  });
  expect(names(r.root)).toContain('contacts-Zed');
  expect(form.open).toBe(false);
  expect(shown(r.root).querySelector('h1')!.textContent).toBe('contacts-Zed');
});

test('a phone number has a name of its own in place of a type', async () => {
  const ada = contact('1', 'Ada Lovelace', { phones: [{ value: '+44 1', type_label: 'mobile' }, { value: '+44 2', type_label: 'work', name: 'Front desk' }] });
  const r = await show({ 'GET /api/contacts': { addressbooks: [book('/ab/personal/', 'Personal')], contacts: [ada] }, 'POST /api/contact': (call) => ({ ...ada, ...(call.body as object) }) });
  const detail = await openDetail(r, 'Ada Lovelace');
  const numbers = () => [...detail.querySelectorAll('dd a[href^="tel:"]')].map((a) => a.parentElement!.textContent!.replace(/\s+/g, ' ').trim());
  expect(numbers()).toEqual(['Mobile +44 1', 'Front desk +44 2']);
  detail.querySelector<HTMLButtonElement>('button.contact-edit')!.click();
  const form = await opened(r.root.querySelector<HTMLDialogElement>('#contact-form')!, r.flush);
  const picks = () => [...form.querySelectorAll<HTMLSelectElement>('fieldset:nth-of-type(2) select')];
  const nameFields = () => [...form.querySelectorAll<HTMLInputElement>('.entry-name')];
  expect(picks().map((s) => s.value)).toEqual(['mobile', 'custom']);
  expect(nameFields().map((i) => i.value)).toEqual(['Front desk']);
  const pick = async (i: number, value: string) => {
    picks()[i]!.value = value;
    picks()[i]!.dispatchEvent(new Event('input', { bubbles: true }));
    picks()[i]!.dispatchEvent(new Event('change', { bubbles: true }));
    await r.flush();
  };
  await pick(1, 'home');
  expect(nameFields()).toEqual([]);
  await pick(0, 'custom');
  type(nameFields()[0]!, ' Assistant ');
  form.querySelector('form')!.requestSubmit();
  await r.settle();
  const body = r.requests.calls.find((c) => c.method === 'POST')!.body as { phones: unknown; base: { phones: unknown } };
  expect(body.phones).toEqual([{ value: '+44 1', type_label: 'mobile', name: 'Assistant' }, { value: '+44 2', type_label: 'home' }]);
  expect(body.base.phones).toEqual(ada.phones);
  expect(numbers()).toEqual(['Assistant +44 1', 'Home +44 2']);
});

test('an email address has a name of its own in place of a type', async () => {
  const ada = contact('1', 'Ada Lovelace', { emails: [{ value: 'a@x.example', type_label: 'work', name: 'Billing' }, { value: 'b@x.example', type_label: 'home' }], phones: [] });
  const r = await show({ 'GET /api/contacts': { addressbooks: [book('/ab/personal/', 'Personal')], contacts: [ada] }, 'POST /api/contact': (call) => ({ ...ada, ...(call.body as object) }) });
  const detail = await openDetail(r, 'Ada Lovelace');
  const emails = () => [...detail.querySelectorAll('.contact-card dd a[href^="mailto:"]')].map((a) => a.parentElement!.textContent!.replace(/\s+/g, ' ').trim());
  expect(emails()).toEqual(['Billing a@x.example', 'Home b@x.example']);
  detail.querySelector<HTMLButtonElement>('button.contact-edit')!.click();
  const form = await opened(r.root.querySelector<HTMLDialogElement>('#contact-form')!, r.flush);
  const picks = [...form.querySelectorAll<HTMLSelectElement>('fieldset:nth-of-type(1) select')];
  expect(picks.map((s) => s.value)).toEqual(['custom', 'home']);
  type(form.querySelector<HTMLInputElement>('.entry-name')!, 'Invoices');
  form.querySelector('form')!.requestSubmit();
  await r.settle();
  const body = r.requests.calls.find((c) => c.method === 'POST')!.body as { emails: unknown };
  expect(body.emails).toEqual([{ value: 'a@x.example', type_label: 'work', name: 'Invoices' }, { value: 'b@x.example', type_label: 'home' }]);
  expect(emails()).toEqual(['Invoices a@x.example', 'Home b@x.example']);
});

test('leaving the page is refused while the open contact form has been edited, with a note; closed, it goes', async () => {
  const r = await show();
  const root = r.root, settle = r.settle;
  const leave = async () => {
    const click = new MouseEvent('click', { bubbles: true, cancelable: true });
    root.querySelector('nav[data-tm-rail] a[href$="/mail/"]')!.dispatchEvent(click);
    await settle();
    return click.defaultPrevented;
  };
  r.root.querySelector<HTMLButtonElement>('button[data-tm-fab]')!.click();
  const form = await opened(r.root.querySelector<HTMLDialogElement>('#contact-form')!, r.flush);
  expect(await leave()).toBe(false);
  type(form.querySelector<HTMLInputElement>('input[required]')!, 'contacts-Zed');
  await settle();
  expect(await leave()).toBe(true);
  expect(form.querySelector('[role=alert]')!.textContent).toBe(m.draft_leave());
  form.close();
  await settle();
  expect(await leave()).toBe(false);
});

test("edits from the contact's page: rows can be added and removed, an error is shown", async () => {
  let fail = true;
  const r = await show({ 'POST /api/contact': (call) => (fail ? { status: 502 } : { ...ada, ...(call.body as object) }) });
  const detail = await openDetail(r, 'Ada Lovelace');
  detail.querySelector<HTMLButtonElement>('button.contact-edit')!.click();
  await r.flush();
  const form = await opened(r.root.querySelector<HTMLDialogElement>('#contact-form')!, r.flush);
  expect(form.querySelector('h2')!.textContent).toBe('Edit');
  expect(form.querySelector<HTMLInputElement>('input[required]')!.value).toBe('Ada Lovelace');
  expect(form.querySelector<HTMLSelectElement>('fieldset select')!.value).toBe('work');
  form.querySelector<HTMLButtonElement>('fieldset button[data-tm-icon=x]')!.click();   // drop the email
  await r.flush();
  expect(form.querySelectorAll('input[type=email]')).toHaveLength(0);
  form.querySelector('form')!.requestSubmit();
  await r.settle();
  expect(form.querySelector('[role=alert]')!.textContent).toBe(m.contacts_error());
  fail = false;
  form.querySelector('form')!.requestSubmit();
  await r.settle();
  expect((r.requests.calls.at(-1)!.body as { uid: string; emails: unknown[] })).toMatchObject({ uid: '1', emails: [] });
  // what the form was opened with goes along: the server changes only what differs from it
  const { fn_name, emails, phones, addresses, org } = ada as typeof ada & Record<'emails' | 'phones' | 'addresses', unknown[]>;
  expect((r.requests.calls.at(-1)!.body as { base: unknown }).base).toEqual({ fn_name, emails, phones, addresses, org, company: false });
  expect(form.open).toBe(false);
});

test('the address book is chosen for a new contact only', async () => {
  const r = await show({}, [book('/ab/personal/', 'Personal'), book('/ab/work/', 'Work')]);
  const form = r.root.querySelector<HTMLDialogElement>('#contact-form')!;
  const label = () => [...form.querySelectorAll('label > span')].some((s) => s.textContent === 'Address book');
  r.root.querySelector<HTMLButtonElement>('button[data-tm-fab]')!.click();
  await opened(form, r.flush);
  expect(label()).toBe(true);
  form.close();
  const detail = await openDetail(r, 'Bob Babbage');
  detail.querySelector<HTMLButtonElement>('button[data-tm-icon=pencil]')!.click();
  await r.flush();
  expect(label()).toBe(false);
});

test('deletes after confirmation', async () => {
  const r = await show({ 'DELETE /api/contact': { status: 204 } });
  confirmAnswer = false;
  const dialog = await openDetail(r, 'Alan Turing');
  const del = () => dialog.querySelector<HTMLButtonElement>('button.contact-delete')!;
  del().click();
  await r.settle();
  expect(r.requests.calls.some((c) => c.method === 'DELETE')).toBe(false);
  confirmAnswer = true;
  del().click();
  await r.settle();
  expect(r.requests.calls.find((c) => c.method === 'DELETE')!.body).toEqual({ account_id: 'acc', uid: '2', addressbook_href: '/ab/personal/' });
  expect(names(r.root)).toEqual(['Ada Lovelace', 'Bob Babbage']);
  expect(isOpen(dialog)).toBe(false);
});

test('server events update, remove and reload contacts; the open contact follows', async () => {
  const r = await show();
  const dialog = await openDetail(r, 'Ada Lovelace');
  r.stream.emit('contact_updated', { account_id: 'acc', uid: '1', addressbook_href: '/ab/personal/', contact: { ...ada, fn_name: 'Ada King' } });
  r.stream.emit('contact_removed', { account_id: 'acc', uid: '3', addressbook_href: '/ab/work/' });
  await r.flush();
  expect(names(r.root)).toEqual(['Ada King', 'Alan Turing']);
  expect(dialog.querySelector('h1')!.textContent).toBe('Ada King');

  const before = r.requests.calls.filter((c) => c.path === '/api/contacts').length;
  r.stream.emit('contacts_refetch', 1);
  r.stream.emit('contact_updated', { account_id: 'acc', uid: '7', addressbook_href: '/ab/personal/' });
  await r.settle();
  expect(r.requests.calls.filter((c) => c.path === '/api/contacts').length).toBeGreaterThan(before);
  expect(names(r.root)).toEqual(['Ada Lovelace', 'Alan Turing', 'Bob Babbage']);
});

test('another client removing the open contact leads back to the list', async () => {
  const r = await show();
  const dialog = await openDetail(r, 'Ada Lovelace');
  r.stream.emit('contact_removed', { account_id: 'acc', uid: '2', addressbook_href: '/ab/personal/' });   // another contact
  await r.settle();
  expect(isOpen(dialog)).toBe(true);
  r.stream.emit('contact_removed', { account_id: 'acc', uid: '1', addressbook_href: '/ab/personal/' });
  await r.settle();
  expect(isOpen(dialog)).toBe(false);
  expect(names(r.root)).toEqual(['Bob Babbage']);
});

test('keyboard: c opens a new contact, e edits the open one', async () => {
  const r = await show();
  const form = r.root.querySelector<HTMLDialogElement>('#contact-form')!;
  // the first shown control with the shortcut: the labelled New contact button (wide screens; jsdom shows both)
  const button = r.root.querySelector<HTMLButtonElement>('button[data-shortcut="c"]')!;
  let clicked = 0;
  button.addEventListener('click', () => clicked++);
  document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'c', bubbles: true }));
  expect(clicked).toBe(1);                  // the shortcut clicks the button (src/islands/common.ts)
  await opened(form, r.flush);
  expect(form.querySelector('h2')!.textContent).toBe('New contact');
  form.close();
  document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'c', ctrlKey: true, bubbles: true }));
  expect(clicked).toBe(1);                  // other modifiers: not the shortcut

  const detail = await openDetail(r, 'Ada Lovelace');
  detail.querySelector('header')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'e', bubbles: true }));
  await opened(form, r.flush);
  expect(form.querySelector<HTMLInputElement>('input[required]')!.value).toBe('Ada Lovelace');
});

test('placeholder cards until the contacts arrive; a failed load says so', async () => {
  // mockRequests holds every response until the test delivers it (settle)
  const requests = mockRequests({ 'GET /api/notices': [], 'GET /api/user': user, 'GET /api/contacts': { addressbooks: [book('/ab/personal/', 'Personal')], contacts: [ada, alan, bob] }, ...about });
  const r = await render(page, { ...app,
    messages, requests, helpers, streams: { '/api/events/stream': mockStream() },
    actions: { ...noteLinks,
      notify: { status: () => ({ supported: false, permission: 'default', enabled: false }), toggle: async (s: unknown) => s },
      share: { native: () => false, prepare: async () => null, send: async () => {}, download: async () => {}, email: async () => {} },
      maps: { open: async () => {} },
      contacts: { wanted: () => null, close: () => null },
      wikiNote: { save: async () => null },
    },
  });
  expect(requests.pending).toBeGreaterThan(0);
  expect(r.root.querySelectorAll('.contact-placeholder').length).toBeGreaterThan(0);
  expect(names(r.root)).toEqual([]);
  await r.settle();
  expect(r.root.querySelectorAll('.contact-placeholder')).toHaveLength(0);
  expect(names(r.root)).toHaveLength(3);

  const failed = await show({ 'GET /api/contacts': { status: 500 } });
  expect(failed.root.querySelector('[role=alert]')!.textContent).toBe('Failed to load contacts.');
  expect(failed.root.querySelectorAll('.contact-placeholder')).toHaveLength(0);
});

test('a link to a contact by its UID opens it, closing it clears the URL; one that is gone says so', async () => {
  const r = await show({}, undefined, '/contacts/?uid=2');
  const dialog = shown(r.root);
  expect([isOpen(dialog), dialog.querySelector('h1')!.textContent]).toEqual([true, 'Alan Turing']);
  dialog.querySelector<HTMLButtonElement>('header button')!.click();
  await r.settle();
  expect(isOpen(dialog)).toBe(false);
  expect(new URL(r.url()).searchParams.has('uid')).toBe(false);
  const gone = await show({}, undefined, '/contacts/?uid=99');
  expect(gone.root.querySelector('main [role=alert]')!.textContent).toBe(messages.en.contacts_linkNotFound);
});

test('the page gathers the notes, follow-ups, events and mail of the contact', async () => {
  const task = (href: string, summary: string, url: string | null) => ({
    key: `acc|${href}`, uid: href, account_id: 'acc', calendar_href: '/cal/work/', href, summary, description: '', location: '', status: 'needs-action',
    priority: 0, percent: 0, due: null, dtstart: null, completed: null, parent_uid: null, sort_order: null, categories: [], rrule: null, repeats: null,
    has_alarm: false, hide_subtasks: false, color: null, list_name: 'Work', read_only: false, days_late: 0, url, mail_mid: null,
  });
  const event = (uid: string, summary: string, date: string) => ({
    uid, summary, start_date: date, end_date: date, time_range: '10:00-11:00', is_all_day: false, is_recurring: false, recurrence_id: null, account_id: 'acc', calendar_href: '/cal/p/',
  });
  const mail = (uid: number, subject: string, from: string) => ({ account_id: 'm', mailbox: 'INBOX', uid, subject, from, to: '', sent_at: 1796119200, flags: [] });
  const r = await show({
    'GET /api/linked-pages': [
      { id: 'p1', space: 'home', wiki: '', title: 'Call with Ada', path: 'call', changed: '2026-12-02T10:00:00Z' },
      { id: 'p2', space: 's2', wiki: 'Family', title: 'Engine', path: 'engine', changed: '2026-12-01T10:00:00Z' },
    ],
    'GET /api/tasks': [task('a', 'Get back to Ada', 'https://c.example/de/contacts/?uid=1'), task('b', 'Someone else', 'https://c.example/contacts/?uid=2'), task('c', 'No one', null)],
    'GET /api/contact/events': { upcoming: [event('next', 'Demo', '2027-01-05')], past: [event('last', 'Kick-off', '2026-11-05')] },
    'GET /api/email/search': { messages: [mail(1, 'Hello', 'Ada <ada@example.com>'), mail(2, 'Re: Hello', 'me@example.com')], has_more: false },
  });
  const el = await openDetail(r, 'Ada Lovelace');
  expect([...el.querySelectorAll('.contact-notes a')].map((a) => [a.textContent, a.getAttribute('href')])).toEqual([
    ['Call with Ada', helpers.wikiHref('call', 'home')], ['Engine', helpers.wikiHref('engine', 's2')],
  ]);
  expect(items(el, 'notes')[1]).toContain('Family · ');
  expect(items(el, 'tasks')).toHaveLength(1);
  expect(items(el, 'tasks')[0]).toContain('Get back to Ada');
  expect([...el.querySelectorAll('.contact-events li')].map((li) => [li.querySelector('a')!.textContent, li.classList.contains('past')])).toEqual([['Demo', false], ['Kick-off', true]]);
  expect([...el.querySelectorAll('.contact-mails [role=img]')].map((i) => i.getAttribute('aria-label'))).toEqual([m.contacts_mailFrom(), m.contacts_mailTo()]);
  const asked = (path: string) => r.requests.calls.filter((c) => c.path === path).map((c) => new URL(c.url, 'http://localhost').searchParams);
  expect(asked('/api/linked-pages').at(-1)!.get('id')).toBe('1');
  expect(asked('/api/contact/events').at(-1)!.getAll('email')).toEqual(['ada@example.com']);
  expect(asked('/api/email/search').at(-1)!.get('addrs')).toBe('ada@example.com');
});

test('a contact without an address asks for no mail or events, and says why', async () => {
  const r = await show();
  const el = await openDetail(r, 'Alan Turing');
  expect(el.textContent).toContain(m.contacts_noAddress());
  expect(r.requests.calls.filter((c) => /events$|search/.test(c.path))).toEqual([]);
  expect(el.querySelector('.contact-notes')!.textContent).toContain(m.contacts_noNotes());
});

test('New note asks where it goes and links the page to the contact; Remind me makes a task that leads to them', async () => {
  const r = await show();
  const el = await openDetail(r, 'Ada Lovelace');
  el.querySelector<HTMLButtonElement>('.contact-notes button')!.click();
  await r.settle();
  const note = r.root.querySelector<HTMLDialogElement>('dialog[open]')!;
  expect(note.querySelector<HTMLInputElement>('input')!.value).toBe('Ada Lovelace');
  note.querySelector('form')!.requestSubmit();
  await r.settle();
  expect(JSON.stringify(r.calls.find(([name]) => name === 'wikiNote.save'))).toContain('/contacts/?uid=1');

  const again = await show();
  const page = await openDetail(again, 'Ada Lovelace');
  page.querySelector<HTMLButtonElement>('.contact-tasks button')!.click();
  await again.settle();
  const form = again.root.querySelector<HTMLDialogElement>('dialog[open]')!;
  expect([...form.querySelectorAll('input')].some((i) => i.value === m.contacts_followUpTitle({ name: 'Ada Lovelace' }))).toBe(true);
});

test("a mail's sender: shown when they are a contact, else the form with their name and address", async () => {
  const known = await show({}, undefined, '/contacts/?email=ADA@example.com&name=Ada');
  expect(known.navigations.at(-1)).toBe('replace http://localhost/contacts/?contact=' + encodeURIComponent('acc|/ab/personal/|1'));
  expect(known.root.querySelector<HTMLDialogElement>('#contact-form')!.open).toBe(false);

  const r = await show({}, undefined, '/contacts/?email=grace@example.com&name=Grace%20Hopper');
  const form = r.root.querySelector<HTMLDialogElement>('#contact-form')!;
  expect(form.open).toBe(true);
  expect(form.querySelector<HTMLInputElement>('input[required]')!.value).toBe('Grace Hopper');
  expect(form.querySelector<HTMLInputElement>('input[type=email]')!.value).toBe('grace@example.com');
});

const engines = contact('9', 'Engines Ltd', { company: true, org: 'Engines Ltd', emails: [{ value: 'hello@engines.example', type_label: 'work' }] });
const withCompany = { 'GET /api/contacts': { addressbooks: [book('/ab/personal/', 'Personal')], contacts: [ada, alan, engines] } };

test("a company's page lists its people and gathers what there is about them; each leads to the other", async () => {
  const r = await show(withCompany);
  const el = await openDetail(r, 'Engines Ltd');
  expect(el.querySelector('header small')!.textContent).toBe(m.contacts_company());
  expect([...el.querySelectorAll('.contact-people li a')].map((a) => a.textContent)).toEqual(['Ada Lovelace']);
  const last = (path: string) => new URL(r.requests.calls.filter((c) => c.path === path).at(-1)!.url, 'http://localhost').searchParams;
  expect(last('/api/linked-pages').getAll('id')).toEqual(['9', '1']);
  expect(last('/api/contact/events').getAll('email')).toEqual(['hello@engines.example', 'ada@example.com']);
  expect(last('/api/email/search').get('addrs')).toBe('hello@engines.example,ada@example.com');
  el.querySelector<HTMLAnchorElement>('.contact-people li a')!.click();
  await r.settle();
  expect(el.querySelector('h1')!.textContent).toBe('Ada Lovelace');
  el.querySelector<HTMLAnchorElement>('.contact-org a')!.click();
  await r.settle();
  expect(el.querySelector('h1')!.textContent).toBe('Engines Ltd');
});

test('Add person fills in the company; a person whose company is no contact offers to add it', async () => {
  const r = await show(withCompany);
  const form = r.root.querySelector<HTMLDialogElement>('#contact-form')!;
  (await openDetail(r, 'Engines Ltd')).querySelector<HTMLButtonElement>('.contact-people button')!.click();
  await r.settle();
  expect(form.open).toBe(true);
  expect(form.querySelector<HTMLInputElement>('[name=org]')!.value).toBe('Engines Ltd');

  const s = await show({ 'POST /api/contact': (call) => ({ ...engines, ...(call.body as object), uid: '9' }) });
  (await openDetail(s, 'Ada Lovelace')).querySelector<HTMLButtonElement>('.contact-company-new')!.click();
  await s.settle();
  const add = s.root.querySelector<HTMLDialogElement>('#contact-form')!;
  expect(add.querySelector<HTMLInputElement>('input[required]')!.value).toBe('Engines Ltd');
  expect(add.querySelector<HTMLInputElement>('[name=company]')!.checked).toBe(true);
  expect(add.querySelector('[name=org]')).toBeNull();
  add.querySelector('form')!.requestSubmit();
  await s.settle();
  expect(s.requests.calls.find((c) => c.method === 'POST')!.body).toMatchObject({ fn_name: 'Engines Ltd', org: 'Engines Ltd', company: true });
  expect(shown(s.root).querySelector('h1')!.textContent).toBe('Engines Ltd');
});

test('the list can be sorted by when the user was last in touch', async () => {
  const day = new Date().toISOString().slice(0, 10);
  const { root, settle, requests } = await show({ 'GET /api/contacts/last-touch': [{ email: 'ada@example.com', day }] });
  const asked = () => requests.calls.filter((c) => c.url.includes('/last-touch'));
  expect(letters(root)).toEqual(['A', 'B']);
  expect(asked()).toEqual([]); // only when it is sorted by it
  const sort = root.querySelector<HTMLSelectElement>(`select[aria-label="${m.contacts_sort()}"]`)!;
  sort.value = 'quiet';
  sort.dispatchEvent(new Event('change', { bubbles: true }));
  await settle();
  expect(asked()).toHaveLength(1);
  expect(letters(root)).toEqual([m.contacts_touchWeek(), m.contacts_touchNever()]);
  expect(names(root)).toEqual(['Ada Lovelace', 'Alan Turing', 'Bob Babbage']);
});
