import { expect, test } from 'vitest';
import { render, mockRequests, memoryStorage, type RouteResponse } from '@tiaforge-ui/sinter/testing';
import * as helpers from '../src/sinter.helpers.ts';
import { messages } from '../src/test-messages.ts';
import page from './index.html?raw';
import { app } from '../src/test-components.ts';
import '../src/test-dom.ts';

const ask = {
  client_id: 'https://claude.ai/client.json', redirect_uri: 'http://localhost:4711/callback', response_type: 'code',
  code_challenge: 'abc', code_challenge_method: 'S256', state: 's&1', resource: 'http://localhost:3000/mcp',
};
const asking = { name: 'Claude Code', client_host: 'claude.ai', returns_to: 'localhost', local: true, cancel: 'http://localhost:4711/callback?error=access_denied' };
const wikis = { can_create: true, items: [{ id: 'home', name: '', personal: true, role: 'owner' }, { id: 'fam', name: 'Family', personal: false, role: 'editor' }] };

const calendar = { account_id: 'acc', color: null, is_active: true, has_events: true, has_tasks: false, read_only: false, server_read_only: false, shared: false };
const calendars = [{ ...calendar, href: '/work/', name: 'Work' }, { ...calendar, href: '/club/', name: 'Club', shared: true }];

async function show(routes: Record<string, RouteResponse> = {}) {
  const requests = mockRequests({
    'GET /api/user': { display_name: 'Ada' },
    'GET /api/agents/request': asking,
    'GET /wiki-api/admin/api/spaces': wikis,
    'GET /api/calendars': calendars,
    'GET /api/email/accounts': { accounts: [{ account_id: 'm1', display_name: 'Work mail' }] },
    ...routes,
  });
  const r = await render(page, { ...app, messages, requests, helpers, locale: 'en', url: `/connect/?${new URLSearchParams(ask)}`, storage: memoryStorage() });
  await r.settle();
  return { ...r, requests };
}
const box = (root: HTMLElement, label: string) => root.querySelector<HTMLInputElement>(`[aria-label="${label}"]`)!;
const submit = (root: HTMLElement) => root.querySelector<HTMLButtonElement>('button[type=submit]')!;

test('the user sees who asks, chooses, and goes back to the agent', async () => {
  const r = await show({ 'POST /api/agents/connect': { redirect: 'http://localhost:4711/callback?code=c' } });
  expect(r.root.querySelector('h1')!.textContent).toBe('Connect Claude Code to Caley?');
  expect(r.root.textContent).toContain('It says it is from claude.ai.');
  expect(r.root.querySelector('[data-tm-tone=warning]')!.textContent).toContain('any program here');
  expect(r.root.querySelector('a[role=button]')!.getAttribute('href')).toBe(asking.cancel);
  // nothing is chosen for the user, and nothing chosen is nothing to connect
  expect([...r.root.querySelectorAll<HTMLInputElement>('input')].some((i) => i.checked)).toBe(false);
  expect(submit(r.root).disabled).toBe(true);

  box(r.root, 'May read Family').click();
  await r.settle();
  box(r.root, 'May add to My wiki').click();
  await r.settle();
  box(r.root, 'May add to Work').click();
  await r.settle();
  box(r.root, 'May add to Work mail').click();
  await r.settle();
  const period = r.root.querySelector('select')!;
  expect(period.value).toBe('30');
  period.value = '7';
  period.dispatchEvent(new Event('change', { bubbles: true }));
  await r.settle();
  expect(r.root.textContent).toContain(messages.en.agents_mailWarning);
  // the club's can only be read; the family's is off, since it reads a calendar, until chosen with the warning
  expect(box(r.root, 'May add to Club')).toBeNull();
  expect(box(r.root, 'May add to Family').checked).toBe(false);
  expect(r.root.textContent).toContain(messages.en.agents_offUnlessChosen);
  expect(r.root.textContent).not.toContain(messages.en.agents_sharedWarning);
  box(r.root, 'May add to Family').click();
  await r.settle();
  expect(r.root.textContent).toContain(messages.en.agents_sharedWarning);
  submit(r.root).click();
  await r.settle();
  expect(r.requests.calls.find((c) => c.method === 'POST')!.body).toEqual({
    ask, timezone: helpers.userTz(), access: {
      all_wikis: false, wikis: [{ space: 'home', add: true }, { space: 'fam', add: true, on_purpose: true }],
      all_calendars: false, calendars: [{ account_id: 'acc', href: '/work/', add: true }], all_task_lists: false, task_lists: [],
      all_mail: false, mail: [{ account_id: 'm1', add: true }], mail_days: 7, mail_contacts_only: false, contacts: false,
    },
  });
  expect(r.navigations).toEqual(['http://localhost:4711/callback?code=c']);
});

test('everything at once, which is reading only', async () => {
  const r = await show({ 'POST /api/agents/connect': { redirect: 'http://localhost:4711/callback?code=c' } });
  r.root.querySelector<HTMLInputElement>('agent-access input, form input')!.click();
  await r.settle();
  submit(r.root).click();
  await r.settle();
  expect(r.requests.calls.find((c) => c.method === 'POST')!.body).toMatchObject({ access: {
    all_wikis: true, wikis: [], all_calendars: true, calendars: [], all_task_lists: true, task_lists: [], all_mail: true, mail: [],
    mail_days: null, mail_contacts_only: false, contacts: true,
  } });
});

test('an agent that cannot be checked is not connected', async () => {
  const r = await show({ 'GET /api/agents/request': { status: 400, body: { error: 'redirect' } } });
  expect(r.root.querySelector('[role=alert]')!.textContent).toBe(messages.en.connect_errorRedirect);
  expect(r.root.querySelector('form')).toBeNull();
});
