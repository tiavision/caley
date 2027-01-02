import { keyFile } from '../src/actions/pgp-keys.ts';
import { afterEach, beforeEach, expect, test } from 'vitest';
import { configure } from '@tiaforge-ui/sinter';
import { render, mockRequests, mockStream, memoryStorage, type RouteResponse } from '@tiaforge-ui/sinter/testing';
import { calendarValue, importEventDate, importDraft, importSummary } from '../src/lib/import.ts';
import { caldavDraft, caldavBody, caldavPasswordAgain, caldavSaveError, withCalendarActive, withCalendarReadOnly, keyImportError, enrollErrorText, recoveryDate } from '../src/lib/settings.ts';
import { loadErrorOr } from '../src/lib/errors.ts';
import { fingerprintText, keyChanges, keyState, keyStateLabel, signaturesTitle, signatureLabel, signerName } from '../src/lib/pgp-keys.ts';
import { localeUrl, pagePath } from '../src/lib/locale-path.ts';
import { SinterError } from '@tiaforge-ui/sinter';
import { eventCalendars, newCalendarDraft, newCalendarBody } from '../src/lib/events.ts';
import { m } from '@tiaforge-ui/sinter/messages';
import { messages } from '../src/test-messages.ts';
import * as ics from '../src/actions/ics.ts';
import * as agentHelpers from '../src/lib/agents.ts';
import * as storageHelpers from '../src/lib/storage.ts';
import { humanSize } from '../src/lib/mailUtils.ts';
import { userTz } from '../src/lib/date-format.ts';
import page from './index.html?raw';
import { app, scripts } from '../src/test-components.ts';
import type { VaultView } from '../src/actions/pgp-vault.ts';
import type { KeySignatures } from '../src/lib/pgp/key-signatures.ts';
import type { StoredPublicKey } from '../src/lib/pgp/public-keys.ts';
import { sortableText } from '../src/lib/alloy-text.ts';
import * as alloy from '@tiavision/sinter-alloy';
import '../src/test-dom.ts';                 // jsdom: dialogs, popovers, commandfor, Blob.stream

import { toEdit } from '../src/actions/notify.ts';
import { noticeFix, noticeHoldsMail, noticeRetries, noticeTried, noticeWhat, noticeWhy } from '../src/lib/notices.ts';
// The helpers the page and its components use (not the whole helpers module: other pages' helpers load more).
const helpers = { noticeFix, noticeHoldsMail, noticeRetries, noticeTried, noticeWhat, noticeWhy, calendarValue, eventCalendars, importEventDate, importDraft, importSummary, newCalendarDraft, newCalendarBody, caldavDraft, caldavBody, caldavPasswordAgain, caldavSaveError, withCalendarActive, withCalendarReadOnly, keyImportError, enrollErrorText, recoveryDate, loadErrorOr, localeUrl, pagePath,
  fingerprintText, keyChanges, keyState, keyStateLabel, signerName, signatureLabel, signaturesTitle, sortableText, alloy, userTz, humanSize, ...agentHelpers, ...storageHelpers };

const user = { display_name: 'Demo User', has_settings: true, has_caldav: true, oidc_enabled: false, map_url: '', wiki_max_file_mb: 1024 };
const cal = (href: string, name: string, extra: object = {}) => ({ account_id: 'acc', href, name, color: '#ff0000', is_active: true, has_events: true, has_tasks: true, read_only: false, server_read_only: false, ...extra });
const account = (extra: object = {}) => ({
  account_id: 'acc', display_name: 'Home', caldav_base_url: 'https://dav.example/', caldav_username: 'ada', has_password: true, sort_order: 0,
  calendars: [cal('/cal/work/', 'Work'), cal('/cal/private/', 'Private', { color: null, is_active: false })],
  addressbooks: [{ account_id: 'acc', href: '/ab/', name: 'Contacts' }],
  ...extra,
});


let confirmAnswer = true;
// what pgpKeys.signatures finds on the stored keys
let signatures: Record<string, KeySignatures> = {};
// localStorage of each render: `sn:event-default-calendar` is the default calendar shared with the event form.
let storage = memoryStorage();
beforeEach(() => { confirmAnswer = true; signatures = {}; storage = memoryStorage(); configure({ confirm: () => confirmAnswer }); });
afterEach(() => configure({ confirm: null as never }));

const lockedVault: VaultView = {
  exists: true, unlocked: false, hasCredentials: true, pairingSas: '', recovery: null, recoveryQuantum: true,
  keys: [{ fingerprint: 'AAAA1111', identities: [{ userID: 'Ada <ada@example.com>', revoked: false }], exportable: true }],
  active: [{ cred_id: 'c1', label: 'Laptop', status: 'active', local: true, sas: '', quantum: true }],
  pending: [{ cred_id: 'c2', label: 'Phone', status: 'pending', local: false, sas: '123 456' }],
};

/** A stand-in for src/actions/pgp-vault.ts: records calls, answers with `next` views. */
function fakeVault(initial: VaultView | null, failUnlock = false) {
  const calls: Array<[string, unknown[]]> = [];
  let current: VaultView = initial ?? { exists: false, unlocked: false, hasCredentials: false, keys: [], active: [], pending: [], pairingSas: '', recovery: null, recoveryQuantum: true };
  const step = (name: string, change: (v: VaultView, ...args: never[]) => VaultView) => async (...args: unknown[]) => {
    calls.push([name, args.slice(0, -1)]);
    current = change(current, ...(args as never[]));
    return current;
  };
  return {
    calls,
    ns: {
      status: step('status', (v) => v),
      unlock: failUnlock ? async () => { throw new Error('NotAllowedError'); } : step('unlock', (v) => ({ ...v, unlocked: true })),
      lock: step('lock', (v) => ({ ...v, unlocked: false })),
      rotate: step('rotate', (v) => v),
      reset: step('reset', () => ({ exists: false, unlocked: false, hasCredentials: false, keys: [], active: [], pending: [], pairingSas: '', recovery: null, recoveryQuantum: true })),
      readKey: async (armored: string, passphrase: string) => {
        calls.push(['readKey', [armored, passphrase]]);
        if (passphrase !== 'right') throw new Error('Incorrect key passphrase');
        return { fingerprint: 'BBBB2222' };
      },
      generateKey: async (name: string, email: string) => {
        calls.push(['generateKey', [name, email]]);
        return { fingerprint: 'BBBB2222' };
      },
      forgetKey: () => { calls.push(['forgetKey', []]); },
      store: step('store', (v) => ({
        ...v, exists: true, unlocked: true,
        keys: [...v.keys, { fingerprint: 'BBBB2222', identities: [], exportable: true, quantum: true }],
        active: v.active.length ? v.active : [{ cred_id: 'c9', label: 'New', status: 'active', local: true, sas: '', quantum: true }],
      })),
      addIdentity: step('addIdentity', (v) => v),
      revokeIdentity: step('revokeIdentity', (v, _fp: string, userID: string) => ({ ...v, keys: v.keys.map((k) => ({ ...k, identities: k.identities.map((i) => (i.userID === userID ? { ...i, revoked: true } : i)) })) })),
      makeQuantumSafe: step('makeQuantumSafe', (v) => ({ ...v, keys: v.keys.map((k) => ({ ...k, quantum: true })) })),
      updatePublic: step('updatePublic', (v) => v),
      exportPublic: async (...args: unknown[]) => { calls.push(['exportPublic', args.slice(0, -1)]); },
      register: step('register', (v) => v),
      approve: step('approve', (v) => ({ ...v, active: [...v.active, { ...v.pending[0]!, status: 'active' }], pending: [] })),
      removeKey: step('removeKey', (v) => v),
      removeDevice: step('removeDevice', (v) => v),
      newRecovery: async () => ({ text: 'AAAA-BBBB', address: 'https://caley.example' }),
      storeRecovery: step('storeRecovery', (v) => ({ ...v, recovery: '2026-12-28T10:00:00Z' })),
      removeRecovery: step('removeRecovery', (v) => ({ ...v, recovery: null })),
      restore: async (text: string, label: string) => {
        calls.push(['restore', [text, label]]);
        if (text !== 'AAAA-BBBB') throw new Error('wrong');
        return (current = { ...current, unlocked: true });
      },
      saveRecoveryFile: async (text: string) => { calls.push(['saveRecoveryFile', [text]]); },
      printRecovery: async () => { calls.push(['printRecovery', []]); },
    },
  };
}

type ReadPublicKey = (armored: string, all?: StoredPublicKey[]) => Promise<unknown>;
// as pgpKeys.publicKey: the key's addresses another sender's trusted key is stored for are its key changes
const readKey: ReadPublicKey = async (armored, all = []) => {
  const emails = [armored, 'carol@work.example'];
  return {
    body: { fingerprint: 'FFFF0000', email: armored, armored, is_own: false, source: 'imported' },
    facts: { fingerprint: 'FFFF0000', userIds: [`Carol <${armored}>`, 'Carol <carol@work.example>'], emails },
    claimsAddress: true,
    changes: emails.filter((email) => keyChanges({ fingerprint: 'FFFF0000', email }, all)),
  };
};
// what pgpKeys.storedKeyFacts reads of a stored key (the accept dialog)
const storedKeyFacts = async (key: { fingerprint: string; email: string }) => ({ fingerprint: key.fingerprint, userIds: [`Bob <${key.email}>`], emails: [key.email] });

async function show(routes: Record<string, RouteResponse> = {}, vault: VaultView | null = lockedVault, failUnlock = false, publicKey = readKey, url = '/settings/') {
  const requests = mockRequests({
    'GET /api/storages': [],
    'GET /api/app-sign-ins': [],
    'GET /api/storage/links': [],
    'GET /api/notices': [], 'GET /api/user': user,
    'GET /api/caldav/accounts': { accounts: [account()] },
    'GET /api/pgp/keys': [
      { fingerprint: 'AAAA1111', email: 'ada@example.com', armored: '', is_own: true, source: 'imported', trust: 'trusted' },
      { fingerprint: 'CCCC3333DDDD4444EEEE', email: 'bob@example.com', armored: '', is_own: false, source: 'harvested_autocrypt', trust: 'unverified' },
    ],
    ...routes,
  });
  const stream = mockStream();
  const pgp = fakeVault(vault, failUnlock);
  const actions = {
    notify: { status: () => ({ supported: false, permission: 'default', enabled: false }), toggle: async (s: unknown) => s, toEdit },
    ics,
    pgpVault: pgp.ns,
    pgpKeys: { keyFile, publicKey, storedKeyFacts, signatures: async () => signatures, quantumSafe: async (keys: StoredPublicKey[]) => keys.filter((k) => k.armored === 'quantum').map((k) => k.fingerprint) },
    share: { copy: async () => {} },
  };
  const r = await render(page, { ...app, scripts: { ...app.scripts, 'close-after': scripts['close-after'], 'dialog-open': scripts['dialog-open'] }, messages, requests, actions, helpers, storage, url, streams: { '/api/events/stream': stream } });
  await r.settle();
  return { ...r, requests, stream, pgp };
}

function type(el: HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement, value: string) {
  el.value = value;
  el.dispatchEvent(new Event(el instanceof HTMLSelectElement ? 'change' : 'input', { bubbles: true }));
}

/** Text fields of a multipart body: the mock's FormData (Node's, so not `instanceof` the page's jsdom FormData) where
 *  Node parses it, else the encoded text. */
function multipart(body: unknown): Record<string, string> {
  const form = body as FormData | null;
  if (typeof form?.getAll === 'function') return Object.fromEntries([...form].map(([k, v]) => [k, String(v)]));
  return Object.fromEntries([...String(body).matchAll(/name="([^"]+)"\r\n\r\n([^\r]*)\r\n/g)].map((x) => [x[1]!, x[2]!]));
}

const button = (root: HTMLElement, text: string) =>
  [...root.querySelectorAll('button')].find((b) => b.textContent === text || b.getAttribute('aria-label') === text)!;

test('a notice\'s link opens the dialog of its account, once; an unknown one opens none', async () => {
  const { root } = await show({}, lockedVault, false, readKey, `/settings/?edit=${account().account_id}`);
  const dialog = root.querySelector<HTMLDialogElement>('#caldav-account-dialog')!;
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector<HTMLInputElement>('input[autocomplete="username"]')!.value).toBe('ada');
  const other = await show({}, lockedVault, false, readKey, '/settings/?edit=gone');
  expect(other.root.querySelector<HTMLDialogElement>('#caldav-account-dialog')!.open).toBe(false);
});

test('lists the CalDAV accounts with their calendars and address books', async () => {
  const { root } = await show();
  const article = root.querySelector('main article')!;
  expect(article.querySelector('h4')!.textContent).toBe('Home');
  expect(article.querySelector('small')!.textContent).toBe('ada');
  const labels = [...article.querySelectorAll('.settings-calendar > label[data-tm-grow]')];
  expect(labels.map((l) => l.textContent!.trim())).toEqual(['Work', 'Private']);
  expect(labels.map((l) => l.querySelector('input')!.hasAttribute('checked'))).toEqual([true, false]);
  const dots = labels.map((l) => l.querySelector<HTMLElement>('.event-color-dot')!);
  expect(dots[0]!.hidden).toBe(false);
  expect(dots[0]!.style.getPropertyValue('--tm-tone')).toBe('#ff0000');
  expect(dots[1]!.hidden).toBe(true);
  expect(article.querySelector('li')!.textContent).toBe('Contacts');
  expect(root.querySelector('[role=tab][aria-selected=true]')!.textContent).toBe('General');
});

test('the accounts are reordered with a handle\'s keys; the order is saved', async () => {
  const two = { accounts: [account(), { ...account(), account_id: 'acc2', display_name: 'Work', sort_order: 1 }] };
  const saved = { accounts: [{ ...two.accounts[1]!, sort_order: 0 }, { ...two.accounts[0]!, sort_order: 1 }] }; // renumbered
  const { root, requests, settle } = await show({ 'GET /api/caldav/accounts': two, 'PUT /api/caldav/accounts/order': saved });
  const names = () => [...root.querySelectorAll('main article header h4')].map((h) => h.textContent);
  expect(names()).toEqual(['Home', 'Work']);
  const handle = root.querySelector<HTMLButtonElement>('button.al-handle[aria-label="Move Work"]')!;
  handle.click();                                                            // Space or Enter: picked up
  handle.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true, cancelable: true }));
  root.querySelector<HTMLButtonElement>('button.al-handle[aria-label="Move Work"]')!.click(); // dropped
  await settle();
  const put = requests.calls.find((c) => c.method === 'PUT' && c.path === '/api/caldav/accounts/order')!;
  expect(put.body).toEqual({ order: ['acc2', 'acc'] });
  expect(names()).toEqual(['Work', 'Home']);
});

test('mails as conversations: a switch, on until the user says otherwise, back when it cannot be saved', async () => {
  let fail = false;
  const { root, settle, requests } = await show({ 'PUT /api/email/conversations': () => { if (fail) throw { status: 500, body: '' }; return { status: 'ok' }; } });
  const box = root.querySelector<HTMLInputElement>('label:has([data-tm-icon="messages-square"]) input')!;
  expect(box.checked).toBe(true);
  box.click();
  await settle();
  expect(requests.calls.at(-1)).toMatchObject({ method: 'PUT', body: { on: false } });
  expect(box.checked).toBe(false);
  fail = true;
  box.click();
  await settle();
  expect(box.checked).toBe(false);
});

test('no accounts: the hint', async () => {
  const { root } = await show({ 'GET /api/caldav/accounts': { accounts: [] } });
  expect(root.querySelector('main article')).toBeNull();
  expect(root.querySelector('.settings-general p[data-tm-muted]')!.textContent).toBe(m.settings_subtitle());
});

test('toggles a calendar', async () => {
  const { root, requests, settle } = await show({ 'POST /api/calendar/toggle': null });
  const box = root.querySelector<HTMLInputElement>('main article label input')!;
  box.checked = false;
  box.dispatchEvent(new Event('change', { bubbles: true }));
  await settle();
  const call = requests.calls.at(-1)!;
  expect(call.path).toBe('/api/calendar/toggle');
  expect(String(call.body)).toBe('account_id=acc&href=%2Fcal%2Fwork%2F&active=false');
  expect(root.querySelector<HTMLInputElement>('main article label input')!.checked).toBe(false);
});

test('a failed toggle puts the calendar back', async () => {
  const { root, settle } = await show({ 'POST /api/calendar/toggle': { status: 500 } });
  const box = root.querySelector<HTMLInputElement>('main article label input')!;
  box.checked = false;
  box.dispatchEvent(new Event('change', { bubbles: true }));
  await settle();
  expect(root.querySelector<HTMLInputElement>('main article label input')!.checked).toBe(true);
});

test('a calendar is made read-only by its switch; one the server makes read-only has it on, disabled, with a note', async () => {
  const { root, requests, settle } = await show({
    'GET /api/caldav/accounts': { accounts: [account({ calendars: [cal('/cal/work/', 'Work'), cal('/cal/birthdays/', 'Birthdays', { read_only: true, server_read_only: true })] })] },
    'POST /api/calendar/read-only': { status: 'ok' },
  });
  const rows = [...root.querySelectorAll<HTMLElement>('main article .settings-calendar')];
  const switches = rows.map((r) => r.querySelector<HTMLInputElement>('input[role=switch]')!);
  expect(switches.map((s) => [s.getAttribute('aria-label'), s.checked, s.disabled])).toEqual([
    ['Work: read only', false, false],
    ['Birthdays: read only', true, true],
  ]);
  expect(rows[1]!.textContent).toContain('Read-only on the server');
  expect(rows[1]!.querySelector('[data-tm-icon="lock"]')!.getAttribute('aria-label')).toBe('Read-only');
  expect(rows[0]!.querySelector('[data-tm-icon="lock"]')).toBeNull();

  switches[0]!.checked = true;
  switches[0]!.dispatchEvent(new Event('change', { bubbles: true }));
  await settle();
  const call = requests.calls.at(-1)!;
  expect(call.path).toBe('/api/calendar/read-only');
  expect(String(call.body)).toBe('account_id=acc&href=%2Fcal%2Fwork%2F&read_only=true');
  expect(root.querySelector('main article .settings-calendar [data-tm-icon="lock"]')).not.toBeNull();
});

test('adds a CalDAV account; the server message shows on failure', async () => {
  let fail = true;
  const { root, requests, settle } = await show({
    'POST /api/caldav/account': () => (fail ? { status: 400, body: { error: 'Connection test failed: 401' } } : { status: 'ok', account_id: 'acc2' }),
  });
  button(root, m.mail_addAccount()).click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#caldav-account-dialog')!;
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector('h2')!.textContent).toBe(m.settings_addAccountHeading());
  const [name, url, username, password] = dialog.querySelectorAll('input');
  type(name!, 'Work');
  type(url!, 'https://dav.work/');
  type(username!, 'bob');
  type(password!, 'pw');
  expect(password!.placeholder).toBe(m.settings_passwordPlaceholder());
  dialog.querySelector('form')!.requestSubmit();
  await settle();
  expect(String(requests.calls.filter((c) => c.method === 'POST').at(-1)!.body)).toBe('display_name=Work&caldav_base_url=https%3A%2F%2Fdav.work%2F&caldav_username=bob&caldav_password=pw');
  expect(dialog.querySelector('[role=alert]')!.textContent).toBe('Connection test failed: 401');
  expect(dialog.open).toBe(true);

  fail = false;
  dialog.querySelector('form')!.requestSubmit();
  await settle();
  expect(dialog.open).toBe(false);
  expect(requests.calls.filter((c) => c.path === '/api/caldav/accounts')).toHaveLength(2);
});

test('edits an account: prefilled, keeps the password when left empty', async () => {
  const { root, requests, settle } = await show({ 'POST /api/caldav/account': { status: 'ok', account_id: 'acc' } });
  button(root, m.contacts_edit()).click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#caldav-account-dialog')!;
  expect(dialog.querySelector('h2')!.textContent).toBe(m.mail_editAccountHeading());
  const inputs = [...dialog.querySelectorAll('input')];
  expect(inputs.map((i) => i.value)).toEqual(['Home', 'https://dav.example/', 'ada', '']);
  expect(inputs[3]!.placeholder).toBe(m.settings_passwordHint());
  dialog.querySelector('form')!.requestSubmit();
  await settle();
  expect(String(requests.calls.find((c) => c.method === 'POST')!.body)).toBe('account_id=acc&display_name=Home&caldav_base_url=https%3A%2F%2Fdav.example%2F&caldav_username=ada&caldav_password=');
});

test('edits an account: another server or username asks for the password again, and the server\'s refusal says so', async () => {
  const { root, settle } = await show({ 'POST /api/caldav/account': { status: 400, body: { error: 'password_required' } } });
  button(root, m.contacts_edit()).click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#caldav-account-dialog')!;
  const [, url, username, password] = [...dialog.querySelectorAll('input')];
  // another path on the same server: still kept
  type(url!, 'https://dav.example/other/');
  await settle();
  expect([password!.required, dialog.querySelector('#caldav-password-again')]).toEqual([false, null]);
  type(url!, 'https://evil.example/');
  await settle();
  expect(dialog.querySelector('#caldav-password-again')!.textContent).toBe(m.settings_passwordAgain());
  expect([password!.required, password!.placeholder]).toEqual([true, m.settings_passwordPlaceholder()]);
  type(url!, 'https://dav.example/');
  type(username!, 'eve');
  await settle();
  expect(password!.required).toBe(true);
  type(username!, 'ada');
  await settle();
  expect([password!.required, dialog.querySelector('#caldav-password-again')]).toEqual([false, null]);

  // the server refuses anyway (the account changed elsewhere): its refusal is the same sentence, not its code
  dialog.querySelector('form')!.requestSubmit();
  await settle();
  expect(dialog.querySelector('[role=alert]')!.textContent).toBe(m.settings_passwordAgain());
});

test('removes an account after confirmation', async () => {
  const { root, requests, settle } = await show({ 'DELETE /api/caldav/account': { status: 'ok' } });
  confirmAnswer = false;
  button(root, m.contacts_delete()).click();
  await settle();
  expect(requests.calls.some((c) => c.method === 'DELETE')).toBe(false);
  confirmAnswer = true;
  button(root, m.contacts_delete()).click();
  await settle();
  expect(requests.calls.find((c) => c.method === 'DELETE')!.url).toBe('/api/caldav/account?account_id=acc');
  expect(root.querySelector('main article')).toBeNull();
});

test('a failed account removal brings the account back', async () => {
  const { root, settle } = await show({ 'DELETE /api/caldav/account': { status: 500 } });
  confirmAnswer = true;
  button(root, m.contacts_delete()).click();
  await settle();
  expect(root.querySelector('main article h4')!.textContent).toBe('Home');
});

test('creates a calendar, with a color when chosen', async () => {
  const { root, requests, settle } = await show({ 'POST /api/calendar': cal('/cal/new/', 'Trips') });
  button(root, m.cal_createCalendar()).click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#create-calendar-dialog')!;
  expect(dialog.open).toBe(true);
  type(dialog.querySelector<HTMLInputElement>('input[type=text]')!, 'Trips');
  expect(dialog.querySelector('input[type=color]')).toBeNull();
  const useColor = dialog.querySelector<HTMLInputElement>('input[type=checkbox]')!;
  useColor.checked = true;
  useColor.dispatchEvent(new Event('change', { bubbles: true }));
  await settle();
  type(dialog.querySelector<HTMLInputElement>('input[type=color]')!, '#00ff00');
  dialog.querySelector('form')!.requestSubmit();
  await settle();
  expect(String(requests.calls.find((c) => c.path === '/api/calendar')!.body)).toBe('name=Trips&account_id=acc&color=%2300ff00');
  expect(dialog.open).toBe(false);

  // opens empty again
  button(root, m.cal_createCalendar()).click();
  await settle();
  expect(dialog.querySelector<HTMLInputElement>('input[type=text]')!.value).toBe('');
  expect(dialog.querySelector('input[type=color]')).toBeNull();
});

test('imports an ICS file into the remembered calendar, after a preview', async () => {
  storage.setItem('sn:event-default-calendar', JSON.stringify({ defaultCal: 'acc\0/cal/private/' }));
  const { root, requests, settle } = await show({
    'GET /api/caldav/accounts': { accounts: [account({ calendars: [cal('/cal/work/', 'Work'), cal('/cal/private/', 'Private')] })] },
    'POST /api/import/preview': [{ uid: 'e1', summary: 'Standup', dtstart: '2026-11-09T09:00', dtend: '2026-11-09T09:15', is_all_day: false, location: 'Room 1', replaces: false }],
    'POST /api/import': { account_id: 'acc', calendar_href: '/cal/work/', imported: 1, errors: 0 },
  });
  button(root, m.cal_import()).click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#import-ics')!;
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector<HTMLSelectElement>('select')!.value).toBe('acc\0/cal/private/');   // the event form's default
  type(dialog.querySelector('select')!, 'acc\0/cal/work/');

  const input = dialog.querySelector<HTMLInputElement>('input[type=file]')!;
  expect(input.required).toBe(true);
  Object.defineProperty(input, 'files', { value: [new File(['BEGIN:VCALENDAR'], 'standup.ics')], configurable: true });
  input.dispatchEvent(new Event('change', { bubbles: true }));
  await settle();
  expect(dialog.querySelector('small[data-tm-truncate]')!.textContent).toBe('standup.ics');

  button(root, m.cal_importPreview()).click();
  await settle();
  const row = dialog.querySelector('ul[data-tm-list] li')!;
  expect([...row.children].filter((c) => c.localName !== 'template').map((c) => c.textContent)).toEqual(['Standup', '2026-11-09 09:00 - 2026-11-09 09:15', 'Room 1']);

  dialog.querySelector('form')!.requestSubmit();
  await settle();
  const body = multipart(requests.calls.find((c) => c.path === '/api/import')!.body);
  expect([body.account_id, body.calendar_href]).toEqual(['acc', '/cal/work/']);
  expect(dialog.querySelector('[role=status]')!.textContent!.trim()).toBe(m.cal_importSuccess({ n: 1 }));
  expect(JSON.parse(storage.getItem('sn:event-default-calendar')!)).toEqual({ defaultCal: 'acc\0/cal/work/' });
  await new Promise((resolve) => setTimeout(resolve, 1600));
  expect(dialog.open).toBe(false);
});

test('imports into a new calendar, which the import creates (one request)', async () => {
  const { root, requests, settle } = await show({
    'POST /api/import': { account_id: 'acc', calendar_href: '/cal/new/', imported: 2, errors: 1 },
  });
  button(root, m.cal_import()).click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#import-ics')!;
  const input = dialog.querySelector<HTMLInputElement>('input[type=file]')!;
  Object.defineProperty(input, 'files', { value: [new File(['x'], 'trips.ics')], configurable: true });
  input.dispatchEvent(new Event('change', { bubbles: true }));
  type(dialog.querySelector('select')!, '__new__');
  await settle();
  type(dialog.querySelector<HTMLInputElement>('input[type=text]')!, 'Trips');
  dialog.querySelector('form')!.requestSubmit();
  await settle();
  expect(requests.calls.some((c) => c.path === '/api/calendar')).toBe(false);
  const body = multipart(requests.calls.find((c) => c.path === '/api/import')!.body);
  expect([body.account_id, body.new_calendar_name, body.calendar_href]).toEqual(['acc', 'Trips', undefined]);
  expect(JSON.parse(storage.getItem('sn:event-default-calendar') ?? '{}').defaultCal ?? '').toBe('');   // not remembered after errors
  expect(dialog.querySelector('[role=status]')!.textContent!.trim()).toBe(`${m.cal_importSuccess({ n: 2 })} · ${m.cal_importPartial({ n: 1 })}`);
  expect(dialog.open).toBe(true);
});

test('reopening the import dialog shows the new draft: empty form, remembered calendar, no old messages', async () => {
  storage.setItem('sn:event-default-calendar', JSON.stringify({ defaultCal: 'acc\0/cal/private/' }));
  const { root, settle } = await show({
    'GET /api/caldav/accounts': { accounts: [account({ calendars: [cal('/cal/work/', 'Work'), cal('/cal/private/', 'Private')] })] },
    'POST /api/import/preview': { status: 400, body: 'No events found in ICS file' },
  });
  const dialog = root.querySelector<HTMLDialogElement>('#import-ics')!;
  const select = () => dialog.querySelector<HTMLSelectElement>('select')!;
  button(root, m.cal_import()).click();
  await settle();
  expect(select().value).toBe('acc\0/cal/private/');
  const input = dialog.querySelector<HTMLInputElement>('input[type=file]')!;
  Object.defineProperty(input, 'files', { value: [new File(['x'], 'empty.ics')], configurable: true });
  input.dispatchEvent(new Event('change', { bubbles: true }));
  await settle();
  button(root, m.cal_importPreview()).click();
  await settle();
  expect(dialog.querySelector('[role=alert]')!.textContent).toBe('No events found in ICS file');
  type(select(), '__new__');
  await settle();
  type(dialog.querySelector<HTMLInputElement>('input[type=text]')!, 'Half typed');

  let resets = 0;
  dialog.querySelector('form')!.addEventListener('reset', () => resets++);
  button(dialog, m.event_cancel()).click();                     // closing resets the form: that empties the file input
  await settle();
  expect(dialog.open).toBe(false);
  expect(resets).toBe(1);
  delete (input as { files?: unknown }).files;               // what the reset did to the real input

  button(root, m.cal_import()).click();
  await settle();
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector('input[type=file]')).toBe(input);   // the same form, updated in place
  expect(select().value).toBe('acc\0/cal/private/');           // the new draft's calendar, though reset() had moved the select
  expect(input.required).toBe(true);
  expect(dialog.querySelector('small[data-tm-truncate]')).toBeNull();
  expect(dialog.querySelector('[role=alert]')).toBeNull();
  expect(dialog.querySelector('input[type=text]')).toBeNull();
  expect(dialog.querySelector('ul[data-tm-list]')).toBeNull();
});

test('deleting the whole account goes where the server says', async () => {
  const { root, settle, navigations } = await show({ 'DELETE /api/account': { redirect: '/' } });
  button(root, m.settings_deleteAccount()).click();
  await settle();
  expect(navigations).toEqual(['http://localhost/']);
});

test('server events refetch the accounts', async () => {
  const { requests, stream, settle } = await show();
  stream.emit('calendars_changed', 1);
  await settle();
  expect(requests.calls.filter((c) => c.path === '/api/caldav/accounts')).toHaveLength(2);
});

async function encryptionTab(vault: VaultView | null = lockedVault, routes: Record<string, RouteResponse> = {}, failUnlock = false) {
  const r = await show(routes, vault, failUnlock);
  expect(r.pgp.calls).toEqual([]);                       // nothing loads before the tab opens
  button(r.root, m.pgp_tabEncryption()).click();
  await r.settle();
  return r;
}

test('encryption tab: a locked vault, unlocked with this browser\'s passkey, then locked again', async () => {
  const { root, settle, pgp } = await encryptionTab();
  const panel = root.querySelector<HTMLElement>('.settings-encryption')!;
  expect(panel.closest<HTMLElement>('[role=tabpanel]')!.hidden).toBe(false);
  expect(panel.querySelector('[data-tm-badge]')!.textContent).toBe(m.pgp_vaultLocked());
  expect(panel.querySelector('code')!.textContent).toBe('AAAA1111');
  expect([...panel.querySelectorAll('li span[data-tm-grow]:not(.key-identity)')].map((s) => s.textContent!.replace(/\s+/g, ''))).toEqual(['Laptop' + m.pgp_thisBrowser().replace(/\s+/g, ''), 'Phone']);
  expect(button(root, m.pgp_approveDevice())).toBeUndefined();         // only while unlocked
  expect(button(root, m.pgp_importUnlockFirst()).disabled).toBe(true);

  button(root, m.pgp_unlockVaultButton()).click();
  await settle();
  expect(pgp.calls.at(-1)).toEqual(['unlock', ['c1']]);
  expect(panel.querySelector('[data-tm-badge]')!.textContent).toBe(m.pgp_vaultUnlocked());
  expect(button(root, m.pgp_importPrivateKeyButton()).disabled).toBe(false);

  button(root, m.pgp_lockVault()).click();
  await settle();
  expect(panel.querySelector('[data-tm-badge]')!.textContent).toBe(m.pgp_vaultLocked());
});

test('encryption tab: switching away and back keeps its data (no new load, no empty panel)', async () => {
  const { root, settle, pgp, requests } = await encryptionTab();
  const keyLoads = () => requests.calls.filter((c) => c.path === '/api/pgp/keys').length;
  const loads = keyLoads();
  expect(pgp.calls.filter(([name]) => name === 'status')).toHaveLength(1);
  button(root, m.settings_tabGeneral()).click();
  await settle();
  button(root, m.pgp_tabEncryption()).click();
  await settle();
  expect(pgp.calls.filter(([name]) => name === 'status')).toHaveLength(1);
  expect(keyLoads()).toBe(loads);
  expect(root.querySelector('.settings-encryption code')!.textContent).toBe('AAAA1111');
});

test('the open tab is in the URL: a link or a reload opens it with its data, and it is kept after switching away', async () => {
  const { root, settle, pgp } = await show({}, lockedVault, false, readKey, '/settings/?tab=encryption');
  const selected = () => root.querySelector('[role=tab][aria-selected=true]')!.textContent;
  const panel = root.querySelector('.settings-encryption')!;
  expect(selected()).toBe(m.pgp_tabEncryption());
  expect(panel.closest<HTMLElement>('[role=tabpanel]')!.hidden).toBe(false);
  expect(panel.querySelector('code')!.textContent).toBe('AAAA1111');
  button(root, m.settings_tabGeneral()).click();
  await settle();
  expect(selected()).toBe('General');
  expect(panel.querySelector('code')!.textContent).toBe('AAAA1111');
  expect(pgp.calls.filter(([name]) => name === 'status')).toHaveLength(1);
});

test('the tabs move with the arrow keys', async () => {
  const { root, settle } = await show();
  const tabs = [...root.querySelectorAll<HTMLElement>('[role=tab]')];
  tabs[0]!.focus();
  tabs[0]!.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true, cancelable: true }));
  await settle();
  expect(tabs.map((t) => t.getAttribute('aria-selected'))).toEqual(['false', 'true', 'false']);
  expect(document.activeElement).toBe(tabs[1]);
});

test('encryption tab: approving a pending device asks with its pairing code, and only for a device the user is adding now', async () => {
  const { root, settle, pgp } = await encryptionTab({ ...lockedVault, unlocked: true });
  const questions: string[] = [];
  configure({ confirm: (q: string) => { questions.push(q); return true; } });
  button(root, m.pgp_approveDevice()).click();
  await settle();
  expect(questions[0]).toBe(m.pgp_confirmApprove({ sas: '123 456' }));
  expect(pgp.calls.at(-1)).toEqual(['approve', ['c2']]);
  expect(button(root, m.pgp_approveDevice())).toBeUndefined();
});

test('encryption tab: an unlock failure shows the error', async () => {
  const { root, settle } = await encryptionTab(lockedVault, {}, true);
  button(root, m.pgp_unlockVaultButton()).click();
  await settle();
  expect(root.querySelector('.settings-encryption [role=alert]')!.textContent).toBe(`${m.pgp_unlockError()} NotAllowedError`);
});

test('encryption tab: a recovery key is stored only once the user says they have it, and is gone from the page after', async () => {
  const { root, settle, pgp } = await encryptionTab({ ...lockedVault, unlocked: true });
  const panel = root.querySelector<HTMLElement>('.settings-encryption')!;
  expect(panel.textContent).toContain(m.pgp_recoveryNone());
  button(root, m.pgp_recoveryCreate()).click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#pgp-recovery-dialog')!;
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector('.recovery-key')!.textContent).toBe('AAAA-BBBB');
  expect(dialog.textContent).toContain('https://caley.example');
  button(dialog, m.pgp_recoverySave()).click();
  button(dialog, m.pgp_recoveryPrint()).click();
  await settle();
  expect(pgp.calls.slice(-2)).toEqual([['saveRecoveryFile', ['AAAA-BBBB']], ['printRecovery', []]]);
  const submit = dialog.querySelector<HTMLButtonElement>('button[type=submit]')!;
  expect(submit.disabled).toBe(true);
  dialog.querySelector<HTMLInputElement>('input[type=checkbox]')!.click();
  await settle();
  submit.click();
  await settle();
  expect(pgp.calls.at(-1)).toEqual(['storeRecovery', ['AAAA-BBBB']]);
  expect(root.querySelector('#pgp-recovery-dialog')).toBeNull();
  expect(root.innerHTML).not.toContain('AAAA-BBBB');
  expect(panel.textContent).not.toContain(m.pgp_recoveryNone());
  button(root, m.pgp_recoveryRemove()).click();
  await settle();
  expect(panel.textContent).toContain(m.pgp_recoveryNone());
});

test('encryption tab: a recovery key whose dialog is closed while it is stored still counts', async () => {
  const { root, settle, pgp } = await encryptionTab({ ...lockedVault, unlocked: true });
  let stored = () => {};
  const store = pgp.ns.storeRecovery;
  pgp.ns.storeRecovery = async (text: string) => { await new Promise<void>((done) => { stored = done; }); return store(text); };
  button(root, m.pgp_recoveryCreate()).click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#pgp-recovery-dialog')!;
  dialog.querySelector<HTMLInputElement>('input[type=checkbox]')!.click();
  await settle();
  dialog.querySelector<HTMLButtonElement>('button[type=submit]')!.click();
  await settle();
  dialog.close();
  await settle();
  stored();
  await settle();
  expect(root.querySelector('.settings-encryption')!.textContent).not.toContain(m.pgp_recoveryNone());
});

test('encryption tab: under each key who signed it, trusted signers by address, others by key ID only', async () => {
  signatures = {
    AAAA1111: { list: [
      { keyId: '0123456789ABCDEF', identity: 'Ada <ada@example.com>', state: 'verified', signer: ['bob@example.com'], own: false },
      { keyId: 'FEDCBA9876543210', identity: 'Ada <ada@example.com>', state: 'unknown', signer: [], own: false },
    ], more: 3 },
    CCCC3333DDDD4444EEEE: { list: [{ keyId: '1111222233334444', identity: 'Bob <bob@example.com>', state: 'verified', signer: ['ada@example.com'], own: true }], more: 0 },
  };
  const { root } = await encryptionTab({ ...lockedVault, unlocked: true });
  const [mine, bobs] = [...root.querySelectorAll('.key-signatures')].map((d) => d.textContent!.replace(/\s+/g, ' '));
  expect(mine).toContain('Signatures by others: 5 (1 verified)');
  expect(mine).toContain('bob@example.com Verified');
  expect(mine).toContain('Key ID FEDC BA98 7654 3210 No trusted key');
  expect(mine).toContain('And 3 more');
  expect(bobs).toContain('You Verified');
  expect(bobs).toContain('confirms Bob <bob@example.com>');
});

test('encryption tab: an identity is revoked after a question, never the last one', async () => {
  const identities = [{ userID: 'Ada <ada@example.com>', revoked: false }, { userID: 'Ada <ada@old.example>', revoked: false }];
  const locked = await encryptionTab({ ...lockedVault, keys: [{ ...lockedVault.keys[0]!, identities }] });
  const label = m.pgp_revokeIdentity({ identity: 'Ada <ada@old.example>' });
  expect(button(locked.root, label)).toBeUndefined();
  const { root, settle, pgp } = await encryptionTab({ ...lockedVault, unlocked: true, keys: [{ ...lockedVault.keys[0]!, identities }] });
  confirmAnswer = false;
  button(root, label).click();
  await settle();
  expect(pgp.calls.map(([name]) => name)).not.toContain('revokeIdentity');
  confirmAnswer = true;
  button(root, label).click();
  await settle();
  expect(pgp.calls.at(-1)).toEqual(['revokeIdentity', ['AAAA1111', 'Ada <ada@old.example>']]);
  expect(root.querySelector('.settings-encryption')!.textContent).toContain(m.pgp_identityRevoked());
  expect(button(root, label)).toBeUndefined();
  expect(button(root, m.pgp_revokeIdentity({ identity: 'Ada <ada@example.com>' }))).toBeUndefined();
});

test('encryption tab: a key becomes post-quantum safe once every way into the vault is', async () => {
  const open: VaultView = { ...lockedVault!, unlocked: true, recovery: '2026-12-28T10:00:00Z', recoveryQuantum: false };
  const old = { ...open, keys: open.keys.map((k) => ({ ...k, quantum: false })), active: open.active.map((d, i) => ({ ...d, label: `Laptop ${i}`, quantum: i > 0 })) };
  const before = await show({}, old, false, readKey, '/settings/?tab=encryption');
  expect(button(before.root, 'Make post-quantum safe').disabled).toBe(true);
  expect(before.root.textContent).toContain('Still missing: Laptop 0, Recovery key.');
  const { root, pgp, settle } = await show({
    'GET /api/pgp/keys': [{ fingerprint: 'CCCC', email: 'bob@example.com', armored: 'quantum', is_own: false, source: 'imported', trust: 'trusted' }],
  }, { ...old, recoveryQuantum: true, active: old.active.map((d) => ({ ...d, quantum: true })) }, false, readKey, '/settings/?tab=encryption');
  expect(root.querySelector('.sender-keys')!.textContent).toContain('Post-quantum');
  button(root, 'Make post-quantum safe').click();
  await settle();
  expect(pgp.calls).toContainEqual(['makeQuantumSafe', [old.keys[0]!.fingerprint]]);
  expect(button(root, 'Make post-quantum safe')).toBeUndefined();
});

test('encryption tab: a locked vault opens with the recovery key', async () => {
  const { root, settle, pgp } = await encryptionTab({ ...lockedVault, active: [{ ...lockedVault.active[0]!, local: false }], recovery: '2026-12-28T10:00:00Z' });
  button(root, m.pgp_recoveryUse()).click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#pgp-restore-dialog')!;
  type(dialog.querySelector('textarea')!, 'AAAA');
  type(dialog.querySelector('input')!, 'New laptop');
  await settle();
  dialog.querySelector('form')!.requestSubmit();
  await settle();
  expect(dialog.querySelector('[role=alert]')!.textContent).toBe('wrong');
  type(dialog.querySelector('textarea')!, 'AAAA-BBBB');
  await settle();
  dialog.querySelector('form')!.requestSubmit();
  await settle();
  expect(pgp.calls.at(-1)).toEqual(['restore', ['AAAA-BBBB', 'New laptop']]);
  expect(root.querySelector('#pgp-restore-dialog')).toBeNull();
  expect(root.querySelector('.settings-encryption [data-tm-badge]')!.textContent).toBe(m.pgp_vaultUnlocked());
});

test('encryption tab, no vault: import a private key and create the vault with a passkey', async () => {
  const { root, settle, pgp } = await encryptionTab(null);
  const panel = root.querySelector<HTMLElement>('.settings-encryption')!;
  expect(panel.querySelector('p')!.textContent).toBe(m.pgp_setupHint());
  button(root, m.pgp_importPrivateKeyButton()).click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#pgp-private-key-dialog')!;
  expect(dialog.open).toBe(true);
  const submit = dialog.querySelector<HTMLButtonElement>('button[type=submit]')!;
  expect(submit.disabled).toBe(true);
  type(dialog.querySelector('textarea')!, '-----BEGIN PGP PRIVATE KEY BLOCK-----');
  type(dialog.querySelector('input[type=password]')!, 'wrong');
  await settle();
  dialog.querySelector('form')!.requestSubmit();
  await settle();
  expect(dialog.querySelector('[role=alert]')!.textContent).toBe(`${m.pgp_importError()}: Incorrect key passphrase`);

  type(dialog.querySelector('input[type=password]')!, 'right');
  dialog.querySelector('form')!.requestSubmit();
  await settle();
  expect(dialog.querySelector('code')!.textContent).toBe('BBBB2222');
  expect(dialog.querySelector('[role=alert]')).toBeNull();
  type(dialog.querySelector('input[type=text]')!, 'Laptop');
  expect(dialog.querySelector('button[type=submit]')!.textContent).toBe(m.pgp_createVaultButton());
  dialog.querySelector('form')!.requestSubmit();
  await settle();
  expect(pgp.calls.find((c) => c[0] === 'store')).toEqual(['store', ['Laptop']]);
  expect(dialog.open).toBe(false);
  expect(pgp.calls.at(-1)).toEqual(['forgetKey', []]);
  expect(panel.querySelector('[data-tm-badge]')!.textContent).toBe(m.pgp_vaultUnlocked());
  expect(panel.querySelector('small[data-tm-tone=success]')!.textContent).toBe(m.pgp_enrolled());
});

test('encryption tab: create a private key in the unlocked vault', async () => {
  const { root, settle, pgp } = await encryptionTab(lockedVault);
  expect(button(root, m.pgp_createUnlockFirst()).disabled).toBe(true);
  button(root, m.pgp_unlockVaultButton()).click();
  await settle();
  button(root, m.pgp_createPrivateKeyButton()).click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#pgp-private-key-dialog')!;
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector('h2')!.textContent).toBe(m.pgp_createHeading());
  expect(dialog.querySelector('textarea')).toBeNull();
  expect(dialog.querySelector<HTMLInputElement>('input[type=text]')!.value).toBe('Demo User');   // prefilled from the user
  const submit = dialog.querySelector<HTMLButtonElement>('button[type=submit]')!;
  expect(submit.disabled).toBe(true);
  type(dialog.querySelector('input[type=email]')!, 'demo@example.com');
  await settle();
  expect(submit.disabled).toBe(false);
  dialog.querySelector('form')!.requestSubmit();
  await settle();
  expect(pgp.calls.find((c) => c[0] === 'generateKey')).toEqual(['generateKey', ['Demo User', 'demo@example.com']]);
  expect(dialog.querySelector('code')!.textContent).toBe('BBBB2222');
  expect(dialog.querySelector('button[type=submit]')!.textContent).toBe(m.pgp_addToVaultButton());
  dialog.querySelector('form')!.requestSubmit();
  await settle();
  expect(pgp.calls.find((c) => c[0] === 'store')).toEqual(['store', ['']]);
  expect(dialog.open).toBe(false);
  expect(root.querySelector('.settings-encryption small[data-tm-tone=success]')!.textContent).toBe(m.pgp_enrolled());
});

test('encryption tab: a key file fills the import dialog; a file without a key says so', async () => {
  const { root, settle } = await encryptionTab({ ...lockedVault, unlocked: true });
  button(root, m.pgp_importPrivateKeyButton()).click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#pgp-private-key-dialog')!;
  const input = dialog.querySelector<HTMLInputElement>('input[type=file]')!;
  const choose = async (file: File) => {
    Object.defineProperty(input, 'files', { value: [file], configurable: true });
    input.dispatchEvent(new Event('change', { bubbles: true }));
    await settle();
  };
  const armored = '-----BEGIN PGP PRIVATE KEY BLOCK-----\n\nxyz\n-----END PGP PRIVATE KEY BLOCK-----';
  await choose(new File([armored + '\n'], 'key.asc'));
  expect(dialog.querySelector('textarea')!.value).toBe(armored);
  expect(dialog.querySelector<HTMLButtonElement>('button[type=submit]')!.disabled).toBe(false);

  await choose(new File([new Uint8Array([1, 2, 3])], 'photo.gpg'));
  expect(dialog.querySelector('[role=alert]')!.textContent).toBe(m.pgp_keyFileError());
  expect(dialog.querySelector('textarea')!.value).toBe(armored);           // the key read before stays
});

test('encryption tab: sender keys with their full fingerprint and state; an import shows the key before it is stored', async () => {
  const { root, settle, requests } = await encryptionTab(lockedVault, {
    'DELETE /api/pgp/key': null,
    'POST /api/pgp/key': (call) => ({ ...(call.body as object), trust: 'trusted' }),
  });
  const panel = root.querySelector('.settings-encryption')!;
  const trusted = () => [...panel.querySelectorAll('.sender-keys li span[data-tm-truncate]')].map((s) => s.textContent);
  expect(trusted()).toEqual(['bob@example.com']);           // own keys are not listed here
  expect(panel.querySelector('.sender-keys li code')!.textContent).toBe('CCCC 3333 DDDD 4444 EEEE');   // the whole fingerprint
  expect(panel.querySelector('.sender-keys li [data-tm-badge]')!.textContent).toBe(m.pgp_keyWaiting());

  button(root, m.pgp_importPublicKeyButton()).click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#pgp-public-key-dialog')!;
  type(dialog.querySelector('textarea')!, 'carol@example.com');
  await settle();
  const posts = () => requests.calls.filter((c) => c.method === 'POST').length;
  dialog.querySelector('form')!.requestSubmit();
  await settle();
  // read, not stored: the dialog shows what the key says of itself first
  expect(posts()).toBe(0);
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector('.key-fingerprint')!.textContent).toBe('FFFF 0000');
  expect(dialog.querySelector('.key-facts')!.textContent).toContain('Carol <carol@work.example>');
  const address = dialog.querySelector<HTMLSelectElement>('select')!;   // the key names two addresses: the user picks one
  address.value = 'carol@work.example';
  address.dispatchEvent(new Event('change', { bubbles: true }));
  await settle();
  button(dialog, m.pgp_trustImportButton()).click();
  await settle();
  expect(dialog.open).toBe(false);
  expect(requests.calls.at(-1)).toMatchObject({ method: 'POST', path: '/api/pgp/key' });
  expect(requests.calls.at(-1)!.body).toEqual({ fingerprint: 'FFFF0000', email: 'carol@work.example', armored: 'carol@example.com', is_own: false, source: 'imported', replace: false });
  expect(trusted()).toEqual(['bob@example.com', 'carol@work.example']);
  expect(panel.querySelector('[role=status] [data-tm-tone=success]')!.textContent).toBe(m.pgp_publicKeyImported());

  const remove = panel.querySelectorAll<HTMLButtonElement>('li button[data-tm-tone=danger]');
  remove[remove.length - 2]!.click();
  await settle();
  expect(requests.calls.at(-1)!.body).toEqual({ fingerprint: 'CCCC3333DDDD4444EEEE' });
  expect(trusted()).toEqual(['carol@work.example']);
});

test('encryption tab: a key found in mail is trusted only once accepted in a dialog that shows its fingerprint and user IDs', async () => {
  let accepted = false;
  const keys = () => [
    { fingerprint: 'CCCC3333DDDD4444EEEE', email: 'bob@example.com', armored: '', is_own: false, source: 'harvested_autocrypt', trust: accepted ? 'trusted' : 'unverified' },
  ];
  const { root, settle, requests } = await encryptionTab(lockedVault, {
    'GET /api/pgp/keys': () => keys(),
    'POST /api/pgp/key/accept': () => { accepted = true; return keys()[0]; },
  });
  const panel = root.querySelector('.settings-encryption')!;
  button(root, m.pgp_reviewKey()).click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#pgp-accept-dialog')!;
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector('.key-fingerprint')!.textContent).toBe('CCCC 3333 DDDD 4444 EEEE');
  expect(dialog.querySelector('.key-facts')!.textContent).toContain('Bob <bob@example.com>');
  expect(requests.calls.some((c) => c.path === '/api/pgp/key/accept')).toBe(false);
  button(dialog, m.pgp_acceptKey()).click();
  await settle();
  expect(requests.calls.find((c) => c.path === '/api/pgp/key/accept')!.body).toEqual({ fingerprint: 'CCCC3333DDDD4444EEEE', replace: false });
  expect(dialog.open).toBe(false);
  expect(panel.querySelector('.sender-keys li [data-tm-badge]')!.textContent).toBe(m.pgp_keyTrusted());
  expect(button(root, m.pgp_reviewKey())).toBeUndefined();
});

test('encryption tab: a key found in mail for an address with a trusted key is a key change, which accepting replaces', async () => {
  const { root, settle, requests } = await encryptionTab(lockedVault, {
    'GET /api/pgp/keys': [
      { fingerprint: 'AAAA', email: 'bob@example.com', armored: '', is_own: false, source: 'imported', trust: 'trusted' },
      { fingerprint: 'BBBB', email: 'Bob@example.com', armored: '', is_own: false, source: 'harvested_autocrypt', trust: 'unverified' },
    ],
    'POST /api/pgp/key/accept': (call) => ({ fingerprint: 'BBBB', email: 'bob@example.com', armored: '', is_own: false, source: 'harvested_autocrypt', trust: 'trusted', ...(call.body as object) }),
  });
  const panel = root.querySelector('.settings-encryption')!;
  expect([...panel.querySelectorAll('.sender-keys li [data-tm-badge]')].map((b) => b.textContent)).toEqual([m.pgp_keyTrusted(), m.pgp_keyChanged()]);
  button(root, m.pgp_reviewKey()).click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#pgp-accept-dialog')!;
  // what is known: a mail that claims the address carried the key, its fingerprint to compare first
  expect(dialog.textContent).toContain(m.pgp_acceptHint({ email: 'Bob@example.com' }));
  expect(dialog.textContent).toContain(m.pgp_acceptFoundChangeHint({ email: 'Bob@example.com' }));
  expect(dialog.querySelector('.key-fingerprint')!.textContent).toBe('BBBB');
  button(dialog, m.pgp_acceptNewKey()).click();
  await settle();
  expect(requests.calls.find((c) => c.path === '/api/pgp/key/accept')!.body).toEqual({ fingerprint: 'BBBB', replace: true });
});

const carolsKey = { fingerprint: 'DDDD5555', email: 'Carol@Work.example', armored: '', is_own: false, source: 'imported', trust: 'trusted' };

async function importCarol(routes: Record<string, RouteResponse>) {
  const r = await encryptionTab(lockedVault, routes);
  button(r.root, m.pgp_importPublicKeyButton()).click();
  await r.settle();
  const dialog = r.root.querySelector<HTMLDialogElement>('#pgp-public-key-dialog')!;
  type(dialog.querySelector('textarea')!, 'carol@example.com');
  await r.settle();
  dialog.querySelector('form')!.requestSubmit();
  await r.settle();
  return { ...r, dialog };
}

test('encryption tab: importing a key for an address another sender\'s key is trusted for warns of the key change, and replaces it in one request', async () => {
  let keys = [carolsKey];
  const { dialog, settle, requests, root } = await importCarol({
    'GET /api/pgp/keys': () => keys,
    'POST /api/pgp/key': (call) => { keys = [{ ...(call.body as typeof carolsKey), trust: 'trusted' }]; return keys[0]!; },
  });
  // the key's first address has no other key: no warning, the usual button
  expect(dialog.textContent).not.toContain(m.pgp_acceptChangeHint({ email: 'carol@example.com' }));
  expect(button(dialog, m.pgp_acceptNewKey())).toBeUndefined();
  type(dialog.querySelector('select')!, 'carol@work.example');
  await settle();
  expect(dialog.textContent).toContain(m.pgp_acceptChangeHint({ email: 'carol@work.example' }));
  expect(requests.calls.some((c) => c.method === 'POST')).toBe(false);
  button(dialog, m.pgp_acceptNewKey()).click();
  await settle();
  const posts = requests.calls.filter((c) => c.method === 'POST');
  expect(posts.map((c) => [c.path, c.body])).toEqual([
    ['/api/pgp/key', { fingerprint: 'FFFF0000', email: 'carol@work.example', armored: 'carol@example.com', is_own: false, source: 'imported', replace: true }],
  ]);
  expect(dialog.open).toBe(false);
  // the list as the server has it now: the old key is gone
  const panel = root.querySelector('.settings-encryption')!;
  expect([...panel.querySelectorAll('.sender-keys li code')].map((c) => c.textContent)).toEqual(['FFFF 0000']);
});

test('encryption tab: a key change the dialog did not know of (409) says so and goes back to reading the key', async () => {
  let keys: (typeof carolsKey)[] = [];
  const { dialog, settle, requests } = await importCarol({
    'GET /api/pgp/keys': () => keys,
    'POST /api/pgp/key': () => { keys = [{ ...carolsKey, email: 'carol@example.com' }]; return { status: 409, body: { error: 'key_change' } }; },
  });
  button(dialog, m.pgp_trustImportButton()).click();
  await settle();
  expect(requests.calls.filter((c) => c.method === 'POST').map((c) => (c.body as { replace: boolean }).replace)).toEqual([false]);
  expect(dialog.querySelector('[role=alert]')!.textContent).toBe(m.pgp_keyChangeConflict());
  expect(dialog.querySelector('textarea')).not.toBeNull();
  // read again: now the change is shown
  dialog.querySelector('form')!.requestSubmit();
  await settle();
  expect(dialog.textContent).toContain(m.pgp_acceptChangeHint({ email: 'carol@example.com' }));
});

test('encryption tab: a failed key removal brings the key back with the error', async () => {
  const { root, settle } = await encryptionTab(lockedVault, { 'DELETE /api/pgp/key': { status: 500 } });
  const trusted = () => [...root.querySelectorAll('.settings-encryption li span[data-tm-truncate]')].map((s) => s.textContent);
  const remove = root.querySelectorAll<HTMLButtonElement>('.settings-encryption li button[data-tm-tone=danger]');
  remove[remove.length - 1]!.click();
  await settle();
  expect(trusted()).toEqual(['bob@example.com']);
  expect(root.querySelector('.settings-encryption')!.textContent).toContain(m.pgp_publicKeyRemoveError());
});

test('encryption tab: a key import whose openpgp is gone from the server (a deploy) says to reload, not that the key failed', async () => {
  // what sinter's stub rejects with when the chunk is 404: a stale SinterError
  const stale: ReadPublicKey = async () => { throw new SinterError(404, null, 'this page is out of date: reload it', null, true); };
  const r = await show({}, lockedVault, false, stale);
  button(r.root, m.pgp_tabEncryption()).click();
  await r.settle();
  button(r.root, m.pgp_importPublicKeyButton()).click();
  await r.settle();
  const dialog = r.root.querySelector<HTMLDialogElement>('#pgp-public-key-dialog')!;
  type(dialog.querySelector('textarea')!, 'carol@example.com');
  await r.settle();
  dialog.querySelector('form')!.requestSubmit();
  await r.settle();
  expect(dialog.querySelector('[role=alert]')!.textContent).toBe(m.pgp_loadError());
});

const agent = {
  id: 'a1', name: 'Claude', client_host: 'claude.ai', returns_to: 'localhost', created_at: 0, last_used_at: null,
  access: { all_wikis: false, wikis: [{ space: 'home', add: true }, { space: 'fam', add: false }], all_task_lists: true },
};
const wikis = { can_create: true, items: [{ id: 'home', name: '', personal: true, role: 'owner' }, { id: 'fam', name: 'Family', personal: false, role: 'editor' }] };
const calendars = [{ account_id: 'a', href: '/tasks/', name: 'Home', color: null, is_active: true, has_events: false, has_tasks: true, read_only: false, server_read_only: false, shared: false }];
const agentsTab = (routes: Record<string, RouteResponse>) =>
  show({ 'GET /api/agents': [agent], 'GET /wiki-api/admin/api/spaces': wikis, 'GET /api/calendars': calendars,
    'GET /api/email/accounts': { accounts: [{ account_id: 'm1', display_name: 'Work mail' }] }, ...routes }, lockedVault, false, readKey, '/settings/?tab=agents');

test('AI agents: what each may do, changed in a dialog', async () => {
  const changed = { ...agent, access: { all_wikis: false, all_task_lists: true, wikis: [{ space: 'home', add: false }, { space: 'fam', add: false }] } };
  const { root, requests, settle } = await agentsTab({ 'PUT /api/agent': changed });
  const lines = () => [...root.querySelectorAll('.settings-agent-list li li')].map((li) => li.textContent);
  expect(root.querySelector('.settings-agent-list h4')!.textContent).toBe('Claude');
  expect(root.querySelector('.settings-agent-list small')!.textContent).toBe('claude.ai · Not used yet');
  expect(lines()).toEqual(['Wikis: reads My wiki, Family; adds to My wiki', 'Task lists: reads all']);
  expect(root.querySelector<HTMLInputElement>('.settings-agents input[readonly]')!.value).toBe(`${location.origin}/mcp`);

  button(root, m.agents_edit()).click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#agent-dialog')!;
  expect(dialog.open).toBe(true);
  dialog.querySelector<HTMLInputElement>('[aria-label="May add to My wiki"]')!.click();
  await settle();
  button(dialog, m.tasks_save()).click();
  await settle();
  expect(requests.calls.find((c) => c.method === 'PUT')!.body).toEqual({ id: 'a1', timezone: userTz(), access: { all_wikis: false, all_task_lists: true, wikis: [{ space: 'fam', add: false }, { space: 'home', add: false }] } });
  expect(dialog.open).toBe(false);
  expect(lines()).toEqual(['Wikis: reads My wiki, Family', 'Task lists: reads all']);
});

test('AI agents: what one did, with links to it', async () => {
  const log = [{ id: 2, at: 1_700_000_000, tool: 'mail_read', url: '/mail/?mid=a%40b', times: 1 }, { id: 1, at: 1_700_000_000, tool: 'mail_search', url: null, times: 4 }];
  const { root, requests, settle } = await agentsTab({ 'GET /api/agent/log': log });
  expect(requests.calls.some((c) => c.url.includes('/log'))).toBe(false);
  button(root, m.agents_log()).click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#agent-log-dialog')!;
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector('h2')!.textContent).toBe('What Claude did');
  expect(requests.calls.some((c) => c.url === '/api/agent/log?id=a1')).toBe(true);
  expect(dialog.querySelector('li a')!.getAttribute('href')).toBe('/mail/?mid=a%40b');
  expect(dialog.querySelectorAll('li')[1]!.querySelector('span')!.textContent).toBe('Searched mail (4×)');
});

test('AI agents: one is disconnected after a question; a refusal brings it back', async () => {
  const { root, requests, settle } = await agentsTab({ 'DELETE /api/agent': { status: 500, body: 'no' } });
  const names = () => [...root.querySelectorAll('.settings-agent-list h4')].map((h) => h.textContent);
  confirmAnswer = false;
  button(root, m.agents_disconnect()).click();
  await settle();
  expect(requests.calls.some((c) => c.method === 'DELETE')).toBe(false);
  confirmAnswer = true;
  button(root, m.agents_disconnect()).click();
  await settle();
  expect(requests.calls.find((c) => c.method === 'DELETE')!.url).toBe('/api/agent?id=a1');
  expect(names()).toEqual(['Claude']);
  expect(root.querySelector('.settings-agents [role=alert]')!.textContent).toBe(m.agents_actionError());
});

const cloud = { storage_id: 's1', display_name: 'Cloud', base_url: 'https://cloud.example/dav/', username: 'ada', link_folder: 'Mail' };
const shared = { id: 'f1', url: 'https://caley.example/f/f1', name: 'Film.mp4', size: 3 * 1024 ** 3, created_at: 1_700_000_000, expires_at: 1_800_000_000, password: 'pw', storage: 'Cloud' };

test('a file storage is added; one that is there keeps its password for its own server only', async () => {
  const { root, requests, settle } = await show({ 'GET /api/storages': [cloud], 'POST /api/storage': cloud });
  const form = () => root.querySelector<HTMLFormElement>('#storage-dialog form')!;
  const password = () => form().querySelector<HTMLInputElement>('input[type="password"]')!;
  root.querySelector<HTMLButtonElement>('.settings-storages button[data-tm-variant="secondary"]')!.click();
  await settle();
  expect(password().required).toBe(false);
  const url = form().querySelector<HTMLInputElement>('input[type="url"]')!;
  url.value = 'https://other.example/dav/';
  url.dispatchEvent(new Event('input', { bubbles: true }));
  await settle();
  expect(password().required).toBe(true);
  expect(form().textContent).toContain(m.settings_passwordAgain());
  password().value = 'new';
  password().dispatchEvent(new Event('input', { bubbles: true }));
  form().requestSubmit();
  await settle();
  expect(requests.calls.find((c) => c.method === 'POST')!.body).toEqual({
    storage_id: 's1', display_name: 'Cloud', base_url: 'https://other.example/dav/', username: 'ada', password: 'new', link_folder: 'Mail',
  });
  expect(root.querySelector<HTMLDialogElement>('#storage-dialog')!.open).toBe(false);
});

test('files sent as links are listed, and withdrawn', async () => {
  const { root, requests, settle } = await show({ 'GET /api/storages': [cloud], 'GET /api/storage/links': [shared], 'DELETE /api/storage/link': { status: 'ok' } });
  const row = root.querySelector('.settings-link')!;
  expect(row.textContent).toContain('Film.mp4');
  expect(row.textContent).toContain('3.0 GB');
  expect(row.textContent).toContain(m.storage_withPassword());
  row.parentElement!.querySelector<HTMLButtonElement>('button[data-tm-tone="danger"]')!.click();
  await settle();
  expect(requests.calls.some((c) => c.method === 'DELETE' && c.url.includes('id=f1'))).toBe(true);
  expect(root.querySelector('.settings-link')).toBeNull();
});

test('phones signed in with the app are listed and can be signed out', async () => {
  const phone = { id: 'p1', device: 'Pixel 9', created_at: 1_760_000_000, last_used_at: 1_760_000_000 };
  const { root, requests, settle } = await show({ 'GET /api/app-sign-ins': [phone], 'DELETE /api/app-sign-in': { status: 204, body: null } });
  const row = [...root.querySelectorAll('li')].find((li) => li.textContent?.includes('Pixel 9'))!;
  expect(row.textContent).toContain('Last used');
  row.querySelector('button')!.click();
  await settle();
  expect(requests.calls.some((r) => r.method === 'DELETE' && r.url.includes('/api/app-sign-in?id=p1'))).toBe(true);
  expect(root.textContent).not.toContain('Phones signed in');
});
