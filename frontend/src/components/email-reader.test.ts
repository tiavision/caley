// What the reader warns of (src/components/email-reader.html, email-link-check.html; the wording in src/lib/mail-checks.ts),
// on /mail/view/: the reader of /mail/ without the list. A link whose text is not where it goes asks before it opens; the
// sender's findings stand in one warning under the sender; a Reply-To on the sender's domain is a plain line; an
// ordinary message shows none of it; an attachment that runs code asks before it is downloaded.
import * as mailTemplates from '../actions/mail-templates.ts';
import * as fileActions from '../actions/files.ts';
import * as invitations from '../actions/invitations.ts';
import * as wikiNote from '../actions/wiki-note.ts';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { configure } from '@tiaforge-ui/sinter';
import { render, mockRequests, mockStream, memoryStorage, type RouteResponse } from '@tiaforge-ui/sinter/testing';
import { m } from '@tiaforge-ui/sinter/messages';
import { checkLink } from '@tiavision/sinter-mail';   // lazy in the build: every call awaited
import { messages } from '../test-messages.ts';
import * as helpers from '../sinter.helpers.ts';
import page from '../../mail/view/index.html?raw';
import { app, noteLinks } from '../test-components.ts';
import type { ComposeKeys, Message, SenderFacts } from '../lib/mail.ts';
import type { Task } from '../lib/tasks.ts';
import '../test-dom.ts';                 // jsdom: dialogs, popovers, commandfor
import '../islands/common.ts';           // the data-shortcut keys

const facts = (extra: Partial<SenderFacts> = {}): SenderFacts => ({ known: 'contact', impersonates: null, resembles: null, auth: null, ...extra });
const message = (extra: Partial<Message> = {}): Message => ({
  uid: 15, account_id: 'work', mailbox: 'INBOX', rowid: 15, message_id: '<15@x>', thread_id: null, from: 'Alice Brennan <alice@acme.example>',
  from_address: 'alice@acme.example', sender: facts(), to: ['me@work.example'], cc: [], reply_to: [], subject: 'Hello', sent_at: 1_700_000_000, flags: ['\\Seen'],
  has_attachments: false, body_cached: true, is_read: true, is_flagged: false, is_encrypted: false, is_signed: false, attachments: [], ...extra,
});

// the phishing example of the demo (backend/src/demo/email.rs, uid 15)
const phish = message({
  from: 'Alice Brennan <alice.brennan@acrne.example>', from_address: 'alice.brennan@acrne.example', reply_to: ['Alice Brennan <payments@settle-now.example>'],
  sender: facts({ known: 'new', impersonates: { name: 'Alice Brennan', own: false, addresses: ['alice@acme.example'] }, resembles: 'acme.example', auth: { result: 'fail', domain: null } }),
  has_attachments: true, attachments: [
    { filename: 'invoice.pdf.html', content_type: 'text/html', size: 300, content_id: null, risk: 'page' },
    { filename: 'terms.pdf', content_type: 'application/pdf', size: 300, content_id: null, risk: null },
  ],
});
const PHISH_HTML = '<p>Confirm on <a href="https://acrne-payments.example/confirm">portal.acme.com</a>, '
  + 'or sign in at <a href="https://bank.example@evil.example/">https://bank.example/login</a>. '
  + 'See <a href="https://shop.example/x">our shop</a> and <a href="https://xn--mller-kva.de/">Müller</a>.</p>';

let html = '';
let text = 'body';
let bodyExtra: object = {};
const noKeys = (): ComposeKeys => ({ keys: [], pending: [], vault: [], unlocked: [], unvouched: false });
let keysOf = noKeys;
let unlocks = 0;
let rawHeaders = () => '';
let copied: string[] = [];

beforeEach(() => { html = ''; text = 'body'; bodyExtra = {}; keysOf = noKeys; unlocks = 0; rawHeaders = () => ''; copied = []; configure({ confirm: () => true }); });
afterEach(() => configure({ confirm: null as never }));

const calendars = [
  { account_id: 'cal', href: '/cal/work/', name: 'Work', color: '#3b82f6', is_active: true, has_events: true, has_tasks: true },
  { account_id: 'cal', href: '/cal/home/', name: 'Home', color: null, is_active: true, has_events: false, has_tasks: true },
  { account_id: 'cal', href: '/cal/personal/', name: 'Personal', color: null, is_active: true, has_events: true, has_tasks: false },
];

async function show(msg: Message, routes: Record<string, RouteResponse> = {}, storage = memoryStorage()) {
  const requests = mockRequests({
    'GET /api/user': { display_name: 'Demo User', has_settings: true, has_caldav: true, oidc_enabled: false, map_url: '', wiki_max_file_mb: 1024, oidc_signed_in: false },
    'GET /api/email/mailboxes': { mailboxes: [{ account_id: 'work', name: 'INBOX', delimiter: '/', subscribed: true, show_unread: true }] },
    'GET /api/storages': [],
    'GET /api/email/identities': { identities: [{ identity_id: 'i1', account_id: 'work', name: 'Demo User', email: 'me@work.example', is_default: true, sort_order: 0, signature: '' }] },
    'GET /api/email/image-origins': { origins: [] },
    'GET /api/email/image-blacklist': { origins: [] },
    'GET /api/email/thread': { messages: [] },
    'GET /api/email/thread-events': [],
    'GET /api/caldav/accounts': { accounts: [] },
    'GET /api/calendars': calendars,
    'GET /api/tasks': [],
    'GET /api/linked-pages': [],
    ...routes,
  });
  const part = { id: '1', html: '', text: '', legacyDisplay: false, encrypted: false, opened: false, mark: '', reason: '', step: '', depth: 0 };
  const actions = {
    ...noteLinks,
    files: fileActions,
    wikiNote,
    invite: invitations,
    mailTemplates,
    ics: { preview: async () => [], run: async () => ({ imported: 0, errors: 0, calendar: '' }) },
    share: { native: () => false, prepare: async () => null, send: async () => {}, download: async () => {}, email: async () => {} },
    maps: { open: async () => {} },
    notify: { status: () => ({ supported: false, permission: 'default', enabled: false }), toggle: async (s: unknown) => s },
    mail: {
      open: async () => msg,
      body: async () => {
        const textParts = [{ ...part, kind: 'text', text }];
        return {
          key: `${msg.account_id} ${msg.mailbox} ${msg.uid}`, message: msg, parts: html ? [{ ...part, kind: 'html', html }] : textParts, textParts,
          html, text, quotable: true, mode: html ? 'html' : 'text', encrypted: false, decrypted: false, signed: false, locked: false, badges: [], ownKey: null,
          sender: '', subject: '', fromSuspicious: false, reply: null, replyCc: null, error: '', linkChecks: {}, files: [], importable: {}, cids: null,
          forwardCids: null, pending: false, wholeSize: 0, ...bodyExtra,
        };
      },
      wipe: () => {}, place: async () => ({ pictures: [], files: [], failed: false }), headers: async () => rawHeaders(), copyText: async (t: string) => { copied.push(t); }, verify: () => {}, openPart: () => {}, signatureText: async (text: string) => text, unlock: async () => { unlocks++; return true; }, popout: () => {}, composeKeys: async () => keysOf(),
      original: async () => html || null, forwardFiles: async () => ({ files: [], html: null }), send: async () => null, keepDraft: async (draft: unknown) => ({ draft, error: '', noFolder: false }), dropDraft: async (draft: unknown, undo: boolean) => ({ draft, undo }), editDraft: async () => null, icsFile: async () => new File(['x'], 'x.ics'), importKey: async () => null,
      pendingCompose: () => null,
    },
  };
  const url = `http://localhost/mail/view/?account_id=${msg.account_id}&mailbox=${msg.mailbox}&uid=${msg.uid}`;
  const stream = mockStream();
  const r = await render(page, { ...app, messages, requests, actions, helpers, url, storage, streams: { '/api/events/stream': stream } });
  await r.settle();
  return { ...r, requests, stream };
}

const click = (el: Element, init: MouseEventInit = {}, type = 'click') => {
  const ev = new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, ...init });
  el.dispatchEvent(ev);
  return ev.defaultPrevented;
};
const linkTo = (root: HTMLElement, href: string) => [...root.querySelectorAll<HTMLAnchorElement>('.reader .mail a')].find((a) => a.getAttribute('href') === href)!;
const hints = (root: HTMLElement) => [...root.querySelectorAll('.sender-hints li')].map((li) => li.textContent);

test('a link whose text is not where it goes asks first: where it goes, what it claims, why; Cancel is the default', async () => {
  html = PHISH_HTML;
  const { root, settle } = await show(phish);
  const dialog = root.querySelector<HTMLDialogElement>('#email-link-check')!;
  expect(dialog.open).toBe(false);

  expect(click(linkTo(root, 'https://bank.example@evil.example/'))).toBe(true);   // the link does not open
  await settle();
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector('.link-shown')!.textContent).toBe('bank.example');
  expect(dialog.querySelector('.link-target')!.textContent).toBe('evil.example');
  expect(dialog.querySelector('.link-url')!.textContent).toBe('https://bank.example@evil.example/');
  expect([...dialog.querySelectorAll('.link-reasons li')].map((li) => li.textContent)).toEqual([
    m.mail_linkHostMismatch({ shown: 'bank.example', host: 'evil.example' }),
    m.mail_linkUserinfo({ user: 'bank.example', host: 'evil.example' }),
  ]);
  const go = dialog.querySelector<HTMLAnchorElement>('footer a')!;
  expect([go.getAttribute('href'), go.getAttribute('target'), go.getAttribute('rel'), go.textContent])
    .toEqual(['https://bank.example@evil.example/', '_blank', 'noopener noreferrer', m.mail_linkOpen()]);
  const cancel = dialog.querySelector<HTMLButtonElement>('footer button')!;
  expect([cancel.hasAttribute('autofocus'), cancel.textContent]).toEqual([true, m.mail_cancel()]);
  // opening it is the link itself, which closes the dialog
  go.click();
  await settle();
  expect(dialog.open).toBe(false);

  // the other flagged link, with Ctrl (a new tab) and with the middle button: asks the same way
  expect(click(linkTo(root, 'https://acrne-payments.example/confirm'), { ctrlKey: true })).toBe(true);
  await settle();
  expect([dialog.open, dialog.querySelector('.link-target')!.textContent]).toEqual([true, 'acrne-payments.example']);
  cancel.click();
  await settle();
  expect(dialog.open).toBe(false);
  expect(click(linkTo(root, 'https://acrne-payments.example/confirm'), { button: 1 }, 'auxclick')).toBe(true);
  await settle();
  expect(dialog.open).toBe(true);
  dialog.close();
});

test('an unremarkable link and an internationalized name alone open as before, without asking', async () => {
  html = PHISH_HTML;
  const { root, settle } = await show(phish);
  const dialog = root.querySelector<HTMLDialogElement>('#email-link-check')!;
  expect(click(linkTo(root, 'https://shop.example/x'))).toBe(false);
  expect(click(linkTo(root, 'https://xn--mller-kva.de/'))).toBe(false);
  await settle();
  expect(dialog.open).toBe(false);
});

test('a text body\'s link that asks first (its check from the body) asks as an HTML one does', async () => {
  text = 'Sign in at https://bank.example@evil.example/ or https://shop.example/';
  const check = await checkLink('https://bank.example@evil.example/', 'https://bank.example@evil.example/');
  bodyExtra = { linkChecks: { [helpers.linkKey(check.href, check.text)]: check } };
  const { root, settle } = await show(message());
  const links = [...root.querySelectorAll<HTMLAnchorElement>('.reader .body-text a')];
  expect(links.map((a) => a.getAttribute('href'))).toEqual(['https://bank.example@evil.example/', 'https://shop.example/']);
  expect(click(links[1]!)).toBe(false);
  expect(click(links[0]!)).toBe(true);
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#email-link-check')!;
  expect([dialog.open, dialog.querySelector('.link-target')!.textContent]).toEqual([true, 'evil.example']);
  expect(dialog.querySelector('.link-shown')).toBeNull();   // the text is the address itself: no mismatch to show
});

test('the sender\'s findings in one warning, each with its values; a Reply-To elsewhere among them, not twice', async () => {
  bodyExtra = { fromSuspicious: true };
  const { root, settle } = await show(phish);
  expect(hints(root)).toEqual([
    m.mail_hintAuthFail({ domain: 'acrne.example' }),
    m.mail_hintImpersonatesContact({ name: 'Alice Brennan', address: 'alice.brennan@acrne.example', known: 'alice@acme.example' }),
    m.mail_hintResembles({ domain: 'acrne.example', trusted: 'acme.example' }),
    m.mail_hintSuspicious(),
    m.mail_hintReplyTo({ address: 'payments@settle-now.example', domain: 'acrne.example' }),
  ]);
  expect(root.querySelector('.sender-hints')!.getAttribute('data-tm-tone')).toBe('warning');
  expect(root.querySelector('.meta-reply-to')).toBeNull();
  expect(root.querySelector('.meta-first')!.textContent).toBe(m.mail_firstMessage());
  // the details list the Reply-To; a failed check is the warning's, not a details row
  root.querySelector<HTMLButtonElement>('.meta-primary')!.click();
  await settle();
  const rows = [...root.querySelectorAll('.meta-details dt')].map((dt) => [dt.textContent, dt.nextElementSibling!.textContent]);
  expect(rows).toContainEqual([m.mail_metaReplyTo(), 'Alice Brennan <payments@settle-now.example>']);
  expect(rows.map(([dt]) => dt)).not.toContain(m.mail_metaSenderCheck());
});

test('an ordinary message: no warning, no box; the server\'s confirmation quietly in the details', async () => {
  const { root, settle } = await show(message({ sender: facts({ auth: { result: 'pass', domain: 'acme.example' } }) }));
  expect(root.querySelector('.sender-hints')).toBeNull();
  expect(root.querySelector('.meta-first')).toBeNull();
  expect(root.querySelector('.meta-reply-to')).toBeNull();
  root.querySelector<HTMLButtonElement>('.meta-primary')!.click();
  await settle();
  const rows = [...root.querySelectorAll('.meta-details dt')].map((dt) => [dt.textContent, dt.nextElementSibling!.textContent]);
  expect(rows).toContainEqual([m.mail_metaSenderCheck(), m.mail_authPass({ domain: 'acme.example' })]);
  expect(rows.map(([dt]) => dt)).not.toContain(m.mail_metaReplyTo());
});

test('a check that proves nothing is said in the details; a first message quietly beside the address', async () => {
  const { root, settle } = await show(message({ sender: facts({ known: 'new', auth: { result: 'none', domain: null } }) }));
  expect(root.querySelector('.sender-hints')).toBeNull();
  expect([...root.querySelectorAll('.meta-address-line small')].map((x) => x.textContent)).toEqual(['alice@acme.example', m.mail_firstMessage()]);
  root.querySelector<HTMLButtonElement>('.meta-primary')!.click();
  await settle();
  const rows = [...root.querySelectorAll('.meta-details dt')].map((dt) => [dt.textContent, dt.nextElementSibling!.textContent]);
  expect(rows).toContainEqual([m.mail_metaSenderCheck(), m.mail_authNone()]);
});

test('a Reply-To on the sender\'s domain is a plain line under the sender; none without one', async () => {
  const { root } = await show(message({ reply_to: ['Billing <billing@mail.acme.example>'] }));
  expect(root.querySelector('.meta-reply-to')!.textContent!.trim()).toBe(m.mail_replyToLine({ address: 'billing@mail.acme.example' }));
  expect(root.querySelector('.sender-hints')).toBeNull();
});

test('nothing of it for the user\'s own sent messages', async () => {
  const { root } = await show({ ...phish, mailbox: 'Sent' });
  expect(root.querySelector('.sender-hints')).toBeNull();
  expect(root.querySelector('.meta-reply-to')).toBeNull();
  expect(root.querySelector('.meta-first')).toBeNull();
});

test('an attachment that opens as a web page is marked, and asks before its download; a plain one is a link as before', async () => {
  const { root, settle } = await show(phish);
  root.querySelector<HTMLButtonElement>('.attachments > button')!.click();
  await settle();
  const risky = root.querySelector<HTMLButtonElement>('button.mail-attachment-chip')!;
  expect(risky.textContent).toContain('invoice.pdf.html');
  expect([risky.getAttribute('data-tm-icon'), risky.querySelector('[data-tm-sr-only]')!.textContent]).toEqual(['triangle-alert', m.mail_fileRiskLabel()]);
  const plain = root.querySelector<HTMLAnchorElement>('a.mail-attachment-chip')!;
  expect(plain.textContent).toContain('terms.pdf');

  risky.click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#email-file-check')!;
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector('.file-check-risk')!.textContent).toBe(m.mail_fileRiskPage({ name: 'invoice.pdf.html' }));
  expect(dialog.textContent).toContain(m.mail_fileRiskExpected());
  const download = dialog.querySelector<HTMLAnchorElement>('footer a')!;
  expect([download.getAttribute('href'), download.getAttribute('download')])
    .toEqual(['/api/email/attachment?account_id=work&mailbox=INBOX&uid=15&filename=invoice.pdf.html', 'invoice.pdf.html']);
  expect(dialog.querySelector('footer button[autofocus]')!.textContent).toBe(m.mail_cancel());
});

// ── Tasks from this mail (src/lib/mail-tasks.ts) ──

const mailTask = (key: string, summary: string, extra: Partial<Task> = {}): Task => ({
  key: `cal|/cal/work/${key}.ics`, uid: key, account_id: 'cal', calendar_href: '/cal/work/', href: `/cal/work/${key}.ics`, summary,
  description: '', location: '', status: 'needs-action', priority: 0, percent: 0, due: null, dtstart: null, completed: null,
  parent_uid: null, sort_order: null, categories: [], rrule: null, repeats: null, has_alarm: false, hide_subtasks: false,
  color: '#3b82f6', list_name: 'Work', read_only: false, days_late: 0, url: 'http://localhost/mail/?mid=15%40x', mail_mid: '15@x', ...extra,
});

const makeTask = (root: HTMLElement) =>
  [...root.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].find((b) => b.textContent === m.mail_makeTask())!;

test('"Make a task" opens the task form with the mail: its subject, a short header, the link back; the POST carries the link', async () => {
  const storage = memoryStorage();
  storage.setItem('sn:mail-task-list', JSON.stringify({ taskList: 'cal|/cal/home/' }));
  const { root, settle, requests } = await show(message({ subject: 'Quarterly numbers' }), {
    'POST /api/task': (call) => mailTask('new', 'Quarterly numbers', { calendar_href: '/cal/home/', ...(call.body as object) }),
  }, storage);
  const button = makeTask(root);
  expect(button.disabled).toBe(false);
  button.click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#task-form')!;
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector<HTMLInputElement>('input[type="text"]')!.value).toBe('Quarterly numbers');
  const notes = dialog.querySelector<HTMLTextAreaElement>('textarea')!.value;
  expect(notes).toContain('From: Alice Brennan <alice@acme.example>');
  expect(notes).toContain('Subject: Quarterly numbers');
  // the list the last task from a mail went to (remembered); only lists that take tasks are offered
  const list = dialog.querySelector<HTMLSelectElement>('select[required]')!;
  expect(list.value).toBe('cal|/cal/home/');
  expect([...list.options].map((o) => o.textContent)).toEqual(['Work', 'Home']);

  dialog.querySelector('form')!.requestSubmit();
  await settle();
  const post = requests.calls.find((c) => c.method === 'POST' && c.url.startsWith('/api/task'))!;
  expect(post.body).toEqual({
    account_id: 'cal', calendar_href: '/cal/home/', summary: 'Quarterly numbers', description: notes,
    url: `${location.origin}/mail/?mid=15%40x`,
  });
  expect(dialog.open).toBe(false);
});

test('a task from an encrypted mail keeps its subject, and the form says the task is stored unencrypted', async () => {
  const { root, settle } = await show(message({ subject: 'Salary review', is_encrypted: true }));
  makeTask(root).click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#task-form')!;
  expect(dialog.querySelector<HTMLInputElement>('input[type="text"]')!.value).toBe('Salary review');
  const note = dialog.querySelector('[role="note"]')!;
  expect([note.textContent, note.getAttribute('data-tm-tone')]).toEqual([m.tasks_fromEncryptedNote(), 'warning']);
});

test('a task from a plain mail has no such note', async () => {
  const { root, settle } = await show(message());
  makeTask(root).click();
  await settle();
  expect(root.querySelector('#task-form [role="note"]')).toBeNull();
});

test('a message without a Message-ID cannot make a task: the action is off and says why', async () => {
  const { root } = await show(message({ message_id: null }));
  const button = makeTask(root);
  expect([button.disabled, button.title]).toEqual([true, m.mail_makeTaskNoMessageId()]);
});

test('the tasks made from this mail are listed under the sender, each ticked off there and leading to its list', async () => {
  const report = mailTask('report', 'Send the numbers', { due: { date: '2026-12-04', time: null, tz: null } });
  const done = mailTask('done', 'Read it', { status: 'completed', completed: '2026-11-30T09:00:00Z' });
  const { root, settle, requests, stream } = await show(message(), {
    'GET /api/tasks': [report, done],
    'PATCH /api/task/status': (call) => ({ ...report, status: (call.body as { status: Task['status'] }).status }),
  });
  const asked = requests.calls.find((c) => c.url.startsWith('/api/tasks'))!;
  expect(new URL(asked.url, 'http://x').searchParams.get('mid')).toBe('15@x');
  const line = root.querySelector('.mail-tasks')!;
  expect(line.getAttribute('aria-label')).toBe(m.mail_tasksFromMail());
  const rows = [...line.querySelectorAll('.cal-task')];
  expect(rows.map((r) => r.querySelector('.cal-task-title')!.textContent!.trim())).toEqual(['Send the numbers', 'Read it']);
  expect(rows.map((r) => r.classList.contains('done'))).toEqual([false, true]);
  expect(rows[0].querySelector('a')!.getAttribute('href')).toBe('/tasks/?list=cal%7C%2Fcal%2Fwork%2F');

  const check = rows[0].querySelector<HTMLInputElement>('input[type="checkbox"]')!;
  check.checked = true;
  check.dispatchEvent(new Event('change', { bubbles: true }));
  await settle();
  expect(requests.calls.find((c) => c.method === 'PATCH')!.body).toEqual({ account_id: 'cal', href: '/cal/work/report.ics', status: 'completed' });

  // a task event reloads them
  const before = requests.calls.filter((c) => c.url.startsWith('/api/tasks')).length;
  stream.emit('task_updated', { key: report.key, account_id: 'cal', calendar_href: '/cal/work/', href: report.href, uid: 'report' });
  await settle();
  expect(requests.calls.filter((c) => c.url.startsWith('/api/tasks')).length).toBeGreaterThan(before);
});

test('a task of a read-only list is listed with its checkbox off; "Make a task" offers only writable lists', async () => {
  const shared = mailTask('shared', 'Shared plan', { calendar_href: '/cal/shared/', read_only: true });
  const { root, settle } = await show(message(), {
    'GET /api/tasks': [shared],
    'GET /api/calendars': [...calendars, { account_id: 'cal', href: '/cal/shared/', name: 'Partner', color: null, is_active: true, has_events: false, has_tasks: true, read_only: true }],
  });
  expect(root.querySelector<HTMLInputElement>('.mail-tasks .cal-task input[type="checkbox"]')!.disabled).toBe(true);
  makeTask(root).click();
  await settle();
  const list = root.querySelector<HTMLSelectElement>('#task-form select[required]')!;
  expect([...list.options].map((o) => o.textContent)).toEqual(['Work', 'Home']);
});

test('a tick of a task from this mail that fails is said, and the tick undone', async () => {
  const report = mailTask('report', 'Send the numbers');
  const { root, settle } = await show(message(), {
    'GET /api/tasks': [report],
    'PATCH /api/task/status': { status: 500, body: 'no' },
  });
  expect(root.querySelector('.reader [role="alert"]')).toBeNull();
  const check = root.querySelector<HTMLInputElement>('.mail-tasks input[type="checkbox"]')!;
  check.checked = true;
  check.dispatchEvent(new Event('change', { bubbles: true }));
  await settle();
  expect(root.querySelector('.reader [role="alert"]')!.textContent).toBe(m.cal_taskSaveError());
  expect(root.querySelector('.mail-tasks .cal-task')!.classList.contains('done')).toBe(false);
});

test('a mail without tasks shows no task line', async () => {
  const { root } = await show(message());
  expect(root.querySelector('.mail-tasks')).toBeNull();
});

test('signed with a key only the server calls the user\'s own: the vault is unlocked from the mail; a browser that is no device of it is sent to Settings', async () => {
  bodyExtra = { signed: true, ownKey: 'unlock' };
  const { root, settle } = await show(message({ is_signed: true }));
  const note = () => [...root.querySelectorAll('.detail-body [data-tm-callout]')].find((x) => x.textContent!.includes(m.pgp_ownKeyUnlock()));
  bodyExtra = { signed: true, badges: ['verified'] };
  click(note()!.querySelector('button')!);
  await settle();
  expect(unlocks).toBe(1);
  expect(note()).toBeUndefined();
  bodyExtra = { signed: true, ownKey: 'add' };
  const other = await show(message({ is_signed: true }));
  expect(other.root.querySelector('.detail-body [data-tm-callout] a')!.getAttribute('href')).toContain('/settings/?tab=encryption');
});

// ── Compose in a browser that cannot yet tell the user's own keys (mail.composeKeys().unvouched) ──────────────────

const alice = { fingerprint: 'A1', emails: ['alice@acme.example'], is_own: false };
const contacts = { 'GET /api/contacts': { contacts: [] } };
const composeNote = (root: HTMLElement) => root.querySelector('#email-compose [role="status"] [data-tm-tone="warning"]');
const reply = async (root: HTMLElement, settle: () => Promise<void>) => {
  click(root.querySelector('.reader button[data-shortcut="r"]')!);
  await settle();
};

test('replying encrypted before this browser unlocked the vault: a note to unlock it, not the own address as missing a key', async () => {
  bodyExtra = { decrypted: true, encrypted: true, reply: ['Alice Brennan <alice@acme.example>'], replyCc: [] };
  keysOf = () => (unlocks
    ? { keys: [alice, { fingerprint: 'M1', emails: ['me@work.example'], is_own: true }], pending: [], vault: ['M1'], unlocked: ['me@work.example'], unvouched: false }
    : { keys: [alice], pending: [], vault: ['M1'], unlocked: [], unvouched: true });
  const { root, settle } = await show(message({ is_encrypted: true }), contacts);
  await reply(root, settle);
  expect(root.querySelector('#email-compose [role="status"]')!.textContent).not.toContain('me@work.example');
  expect(root.querySelector('#email-compose [data-tm-tone="danger"]')).toBeNull();
  expect(composeNote(root)!.querySelector('p')!.textContent).toBe(m.pgp_composeUnlockToEncrypt());
  click(composeNote(root)!.querySelector('button')!);
  await settle();
  expect(unlocks).toBe(1);
  expect(composeNote(root)).toBeNull();
  expect(root.querySelector('#email-compose [data-tm-tone="danger"]')).toBeNull();
});

test('a plain reply that could be encrypted but for the own key says so too; a browser that is no device of the vault is sent to Settings', async () => {
  keysOf = () => ({ keys: [alice], pending: [], vault: [], unlocked: [], unvouched: true });
  const { root, settle } = await show(message(), contacts);
  await reply(root, settle);
  expect(composeNote(root)!.querySelector('p')!.textContent).toBe(m.pgp_composePairToEncrypt());
  expect(composeNote(root)!.querySelector('button')).toBeNull();
  expect(root.querySelector<HTMLButtonElement>('#email-compose button[data-tm-icon="lock"]')!.disabled).toBe(true);
});

test('own keys this browser vouches for, or no own key at all: no note', async () => {
  keysOf = () => ({ keys: [alice], pending: [], vault: [], unlocked: [], unvouched: false });
  const { root, settle } = await show(message(), contacts);
  await reply(root, settle);
  expect(root.querySelector<HTMLDialogElement>('#email-compose')!.open).toBe(true);
  expect(composeNote(root)).toBeNull();
});

// ── The raw headers ───────────────────────────────────────────────────────────────────────────────────────────────

const showHeaders = (root: HTMLElement) => [...root.querySelectorAll<HTMLButtonElement>('.reader [role="menuitem"]')].find((b) => b.textContent === m.mail_showHeaders())!;

test('"Show headers" shows the message\'s raw headers as text and copies them', async () => {
  rawHeaders = () => 'Received: from a\n\tby b\nSubject: <b>Hello</b>';
  const { root, settle } = await show(message());
  const dialog = root.querySelector<HTMLDialogElement>('#email-headers')!;
  expect(dialog.open).toBe(false);
  showHeaders(root).click();
  await settle();
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector('pre')!.textContent).toBe(rawHeaders());
  dialog.querySelector<HTMLButtonElement>('footer [data-tm-icon="copy"]')!.click();
  await settle();
  expect(copied).toEqual([rawHeaders()]);
  expect(dialog.querySelector('[role="status"]')!.textContent).toBe(m.mail_headersCopied());
});

test('headers that cannot be loaded are said so, with nothing to copy', async () => {
  rawHeaders = () => { throw new Error('404'); };
  const { root, settle } = await show(message());
  showHeaders(root).click();
  await settle();
  const dialog = root.querySelector<HTMLDialogElement>('#email-headers')!;
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector('[role="alert"]')!.textContent).toBe(m.mail_headersError());
  expect(dialog.querySelector('pre')).toBeNull();
  expect(dialog.querySelector('footer [data-tm-icon="copy"]')).toBeNull();
});

// ── Ctrl+S saves the message ──────────────────────────────────────────────────────────────────────────────────────

const pressSave = (on: Element, init: KeyboardEventInit = { ctrlKey: true }) => {
  const ev = new KeyboardEvent('keydown', { key: 's', bubbles: true, cancelable: true, ...init });
  on.dispatchEvent(ev);
  return ev.defaultPrevented;
};

test('Ctrl+S (Cmd+S) downloads the open message as .eml, once however long it is held; not from a dialog or a field', async () => {
  const { root, settle } = await show(message({ subject: 'Re: Q3 / "plan"' }), contacts);
  const link = root.querySelector<HTMLAnchorElement>('a[data-shortcut="mod-s"]')!;
  expect(link.getAttribute('href')).toBe('/api/email/message/raw?account_id=work&mailbox=INBOX&uid=15');
  expect(link.download).toBe('Re Q3 plan.eml');
  let saves = 0;
  link.addEventListener('click', (e) => { saves++; e.preventDefault(); });
  const reader = root.querySelector('.reader')!;
  expect([pressSave(reader), saves]).toEqual([true, 1]);
  expect([pressSave(reader, { metaKey: true }), saves]).toEqual([true, 2]);
  expect([pressSave(reader, { ctrlKey: true, repeat: true }), saves]).toEqual([true, 2]);
  expect([pressSave(reader, {}), pressSave(reader, { ctrlKey: true, shiftKey: true }), saves]).toEqual([false, false, 2]);
  await reply(root, settle);
  expect([pressSave(root.querySelector('#email-compose textarea, #email-compose input')!), pressSave(reader), saves]).toEqual([false, false, 2]);
});

// ── A wiki page from this mail (<wiki-note>, src/lib/wiki-links.ts) ──

const WIKI = '/wiki-api/admin/api';
const wikiRoutes: Record<string, RouteResponse> = {
  [`GET ${WIKI}/spaces`]: { items: [{ id: 'home', name: '', personal: true, role: 'owner' }, { id: 'S1', name: 'Family', personal: false, role: 'editor' }, { id: 'S2', name: 'Read', personal: false, role: 'viewer' }] },
  [`GET ${WIKI}/collections/pages/tree`]: { items: [{ id: 'w', title: 'Work', path: 'work', slug: 'work', parent_id: null, depth: 1, children: 0 }] },
  [`POST ${WIKI}/collections/pages/entries`]: { id: 'n', rev: 1, path: 'work/numbers', data: { title: 'x' } },
};
const makePage = async (r: { root: HTMLElement; settle: () => Promise<void> }) => {
  [...r.root.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].find((b) => b.textContent === m.wiki_noteAdd())!.click();
  await r.settle();
  return r.root.querySelector<HTMLDialogElement>('#wiki-note')!;
};

test('"Add to the wiki" makes a page with a link back, where it is told to, and opens it in the editor', async () => {
  const r = await show(message({ subject: 'Quarterly numbers' }), wikiRoutes);
  const dialog = await makePage(r);
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector<HTMLInputElement>('input[type=text]')!.value).toBe('Quarterly numbers');
  const [wiki, above] = dialog.querySelectorAll('select');
  expect([...wiki!.options].map((o) => o.textContent)).toEqual([m.wiki_mine(), 'Family']);
  wiki!.value = 'S1';
  wiki!.dispatchEvent(new Event('change', { bubbles: true }));
  await r.settle();
  above!.value = 'w';
  above!.dispatchEvent(new Event('change', { bubbles: true }));
  await r.settle();
  dialog.querySelector('form')!.requestSubmit();
  await r.settle();
  const post = r.requests.calls.find((c) => c.method === 'POST' && c.url.startsWith(WIKI))!;
  expect(post.url).toContain('?space=S1');
  const body = post.body as { parent_id: string; data: { title: string; body: string } };
  expect([body.parent_id, body.data.title]).toEqual(['w', 'Quarterly numbers']);
  expect(body.data.body).toContain('[Quarterly numbers](/mail/?mid=15%40x)');
  expect(r.navigations.at(-1)).toMatch(/\/wiki\/\?space=S1&path=work\/numbers&edit=1$/);
});

const existing = async (r: { root: HTMLElement; settle: () => Promise<void> }, dialog: HTMLDialogElement) => {
  const radio = dialog.querySelector<HTMLInputElement>('input[value=existing]')!;
  radio.checked = true;
  radio.dispatchEvent(new Event('change', { bubbles: true }));
  await r.settle();
};
const pick = async (r: { settle: () => Promise<void> }, dialog: HTMLDialogElement, id: string) => {
  const radio = dialog.querySelector<HTMLInputElement>(`input[name=wiki-note-page][value=${id}]`)!;
  radio.checked = true;
  radio.dispatchEvent(new Event('change', { bubbles: true }));
  await r.settle();
};
const files = [
  { filename: 'offer.pdf', content_type: 'application/octet-stream', size: 300, content_id: null, risk: null },
  { filename: 'terms.docx', content_type: 'application/msword', size: 300, content_id: null, risk: null },
  { filename: 'gone.png', content_type: 'image/png', size: 300, content_id: null, risk: null },
];

test('a mail added to a page that is there: its text and attachments at the end, with a link back; the reader stays', async () => {
  let saves = 0;
  const r = await show(message({ subject: 'The *offer*', has_attachments: true, attachments: files }), {
    ...wikiRoutes,
    [`GET ${WIKI}/collections/pages/tree`]: { items: [
      { id: 'w', title: 'Work', path: 'work', slug: 'work', parent_id: null, depth: 1, children: 0, public: true },
      { id: 't', title: 'Templates', path: 'templates', slug: 'templates', parent_id: null, depth: 1, children: 1 },
      { id: 't1', title: 'Minutes', path: 'templates/minutes', slug: 'minutes', parent_id: 't', depth: 2, children: 0 },
    ] },
    [`GET ${WIKI}/collections/pages/entries/w`]: () => ({ id: 'w', rev: 4 + saves, path: 'work', data: { title: 'Work', body: saves ? 'Edited meanwhile\n' : 'Old text\n' } }),
    [`POST ${WIKI}/media`]: ({ url }) => (url.includes('opaque=true')
      ? { id: 'g', filename: 'terms.docx', mime_type: 'application/octet-stream', alt: '', url: '/wiki-api/media/g/terms.docx' }
      : { id: 'f', filename: 'offer.pdf', mime_type: 'application/pdf', alt: '', url: '/wiki-api/media/f/offer.pdf' }),
    [`PATCH ${WIKI}/collections/pages/entries/w`]: () => (saves++ === 0
      ? { status: 409, body: { code: 'conflict', current: { id: 'w', rev: 5, data: { title: 'Work', body: '' } } } }
      : { id: 'w', rev: 6, path: 'work', data: { title: 'Work' } }),
  });
  const get = vi.spyOn(globalThis, 'fetch').mockImplementation(async (url) => {
    const res = new Response('', { status: String(url).includes('gone.png') ? 404 : 200 });
    // (a Blob of jsdom's, which its File takes)
    return Object.assign(res, { blob: async () => new Blob([String(url).includes('terms') ? 'PK' : '%PDF-']) });
  });
  const dialog = await makePage(r);
  await existing(r, dialog);
  const add = dialog.querySelector<HTMLButtonElement>('button[type=submit]')!;
  expect([add.disabled, add.textContent]).toEqual([true, m.wiki_add()]);
  expect([...dialog.querySelectorAll<HTMLInputElement>('input[name=wiki-note-page]')].map((i) => i.value)).toEqual(['w']);
  await pick(r, dialog, 'w');
  expect(add.disabled).toBe(false);
  expect(dialog.querySelector('[role=note]')!.textContent).toBe(m.wiki_publicSave());
  expect([...dialog.querySelectorAll<HTMLInputElement>('fieldset input')].map((i) => [i.checked, i.disabled])).toEqual([[true, false], [true, false], [true, false]]);

  const pagesAsked = () => r.requests.calls.filter((c) => c.url.includes('/linked-pages')).length;
  const before = pagesAsked();
  dialog.querySelector('form')!.requestSubmit();
  await r.settle();
  get.mockRestore();
  const patches = r.requests.calls.filter((c) => c.method === 'PATCH' && c.url.startsWith(WIKI));
  expect(patches).toHaveLength(2);
  const body = (patches[1]!.body as { data: { body: string } }).data.body;
  expect(body).toMatch(/^Edited meanwhile\n\n## The \\\*offer\\\*\n\n/);
  expect(body).toContain('(/mail/?mid=15%40x)');
  expect(body).toContain('> body');
  expect(body).toMatch(/\n\n\[offer\.pdf\]\(\/wiki-api\/media\/f\/offer\.pdf\)\n\n\[terms\.docx\]\(\/wiki-api\/media\/g\/terms\.docx\)\n\n$/);
  expect(r.requests.calls.filter((c) => c.method === 'POST' && c.url.startsWith(`${WIKI}/media`))).toHaveLength(2);
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector('[role=status]')!.textContent).toContain(m.wiki_noteAdded({ title: 'Work' }));
  expect(dialog.querySelector('[role=alert]')!.textContent).toBe(m.wiki_noteFailed({ files: 'gone.png' }));
  expect(dialog.querySelector('a')!.getAttribute('href')).toMatch(/\/wiki\/\?path=work$/);
  expect(pagesAsked()).toBeGreaterThan(before);
  expect(r.navigations).toEqual([]);
});

test('a page the search no longer shows is not added to', async () => {
  const r = await show(message({}), wikiRoutes);
  const dialog = await makePage(r);
  await existing(r, dialog);
  await pick(r, dialog, 'w');
  const find = dialog.querySelector<HTMLInputElement>('input[type=search]')!;
  find.value = 'zzz';
  find.dispatchEvent(new Event('input', { bubbles: true }));
  await r.settle();
  expect(dialog.querySelector<HTMLButtonElement>('button[type=submit]')!.disabled).toBe(true);
  expect(dialog.textContent).toContain(m.wiki_linkNone());
});

test('a page from an encrypted mail: the form says the wiki stores it unencrypted, and takes no text unasked', async () => {
  const dialog = await makePage(await show(message({ subject: 'Salary review', is_encrypted: true }), wikiRoutes));
  expect(dialog.querySelector('[role=note]')!.textContent).toBe(m.wiki_noteEncrypted());
  expect(dialog.querySelector<HTMLInputElement>('input[type=checkbox]')?.checked ?? false).toBe(false);
});

test("the sender in the contacts: shown, or offered to be added; not for the user's own mail", async () => {
  const link = async (extra: object) => {
    const r = await show(message(extra));
    const a = r.root.querySelector('[role=menuitem][data-tm-icon=user]');
    return a && [a.textContent, new URL(a.getAttribute('href')!, 'http://localhost').search];
  };
  const from = { from: 'Grace Hopper <grace@x.example>', from_address: 'grace@x.example' };
  const sender = { impersonates: [], resembles: null, auth: null };
  expect(await link({ ...from, sender: { ...sender, known: 'new' } })).toEqual([m.mail_addContact(), expect.stringMatching(/^\?email=grace(@|%40)x\.example&name=Grace(%20|\+)Hopper$/)]);
  expect(await link({ ...from, sender: { ...sender, known: 'contact' } })).toEqual([m.mail_showContact(), expect.stringMatching(/^\?email=grace(@|%40)x\.example$/)]);
  expect(await link({ ...from, sender: { ...sender, known: 'self' } })).toBeNull();
});

test('the wiki pages that link to this mail are listed under the sender; none, no line', async () => {
  const { root, requests } = await show(message(), { 'GET /api/linked-pages': [
    { id: 'p1', space: '', wiki: '', title: 'Budget', path: 'work/budget', changed: '2026-12-02T10:00:00Z' },
    { id: 'p2', space: 'S1', wiki: 'Family', title: 'Trip', path: 'trip', changed: '2026-12-01T10:00:00Z' },
  ] });
  const asked = new URL(requests.calls.find((c) => c.path === '/api/linked-pages')!.url, 'http://x').searchParams;
  expect([asked.get('kind'), asked.get('id')]).toEqual(['mail', '15@x']);
  const line = root.querySelector('.mail-pages')!;
  expect([...line.querySelectorAll('a')].map((a) => [a.textContent, a.getAttribute('href')])).toEqual([
    ['Budget', '/wiki/?path=work/budget'], ['Trip', '/wiki/?space=S1&path=trip'],
  ]);
  expect(line.querySelector('li:last-child')!.textContent).toContain('Family');
  expect((await show(message())).root.querySelector('.mail-pages')).toBeNull();
});

test('a message the mail server does not delete stays open, and the reader says so', async () => {
  const msg = message();
  const ref = { account_id: msg.account_id, mailbox: msg.mailbox, uid: msg.uid };
  const { root, settle } = await show(msg, { 'POST /api/email/messages/delete': { failed: [ref], undo: null } });
  root.querySelector<HTMLButtonElement>('button[data-shortcut="#"]')!.click();
  await settle();
  const alerts = [...root.querySelectorAll('.reader [role=alert]')].map((a) => a.textContent);
  expect(alerts).toContain(m.mail_notMoved());
});
