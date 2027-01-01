// An invitation in the mail shown (src/components/email-invitation.html), on /mail/view/: what it says, where the answer
// goes, and that nothing is sent before a button is pressed.
import { expect, test } from 'vitest';
import { render, mockRequests, mockStream, memoryStorage, type RouteResponse } from '@tiaforge-ui/sinter/testing';
import { m } from '@tiaforge-ui/sinter/messages';
import { messages } from '../test-messages.ts';
import * as helpers from '../sinter.helpers.ts';
import page from '../../mail/view/index.html?raw';
import { app, noteLinks } from '../test-components.ts';
import * as mailTemplates from '../actions/mail-templates.ts';
import * as fileActions from '../actions/files.ts';
import * as wikiNote from '../actions/wiki-note.ts';
import { decryptedFiles } from '../lib/decrypted-files.ts';
import { invitationGuests, type GuestReply, type Invitation } from '../lib/invitations.ts';
import type { Message } from '../lib/mail.ts';
import type { EventJson } from '../types/calendar.ts';
import '../islands/common.ts';
import '../test-dom.ts';

const event = (extra: Partial<EventJson> = {}): EventJson => ({
  account_id: '', calendar_href: '', uid: 'meet@acme', summary: 'Release planning', dtstart: '2030-01-07T10:00:00Z', dtend: '2030-01-07T11:00:00Z',
  start_date: '2030-01-07', end_date: '2030-01-07', time_range: '10:00-11:00', is_all_day: false, location: 'Room 4', description: '', tz: 'UTC', color: null,
  is_recurring: false, recurrence: null, recurrence_id: '', alarms: [], attendees: [
    { cn: 'Ann', email: 'ann@acme.example', partstat: 'ACCEPTED' }, { cn: 'Me', email: 'me@work.example', partstat: 'NEEDS-ACTION' },
    { cn: 'Ben Carter', email: 'ben@acme.example', partstat: 'TENTATIVE' },
  ], read_only: false, ...extra,
} as unknown as EventJson);
const invitation = (extra: Partial<Invitation> = {}): Invitation => ({
  kind: 'request', event: event(), one_occurrence: false, organizer: { name: 'Ann', email: 'ann@acme.example' },
  invited: { name: 'Me', email: 'me@work.example' }, answer: null, standing: 'new', account_id: null, calendar_href: null, clashes: [], ...extra,
});
const calendars = [
  { account_id: 'cal', href: '/cal/family/', name: 'Family', color: null, is_active: true, has_events: true, has_tasks: false, read_only: false, shared: true },
  { account_id: 'cal', href: '/cal/work/', name: 'Work', color: null, is_active: true, has_events: true, has_tasks: true, read_only: false },
  { account_id: 'cal', href: '/cal/home/', name: 'Home', color: null, is_active: true, has_events: true, has_tasks: false, read_only: false },
  { account_id: 'cal', href: '/cal/births/', name: 'Birthdays', color: null, is_active: true, has_events: true, has_tasks: false, read_only: true },
];
const ICS = { filename: 'invite.ics', content_type: 'text/calendar', size: 300, content_id: null, risk: null };

/** Actions no test here reaches. */
const stubs = (...names: string[]) => Object.fromEntries(names.map((n) => [n, async () => null]));

async function show(inv: Invitation | null, { msg: more = {}, body = {}, routes = {}, storage = memoryStorage(), reply = null }:
  { msg?: Partial<Message>; reply?: GuestReply | null; body?: object; routes?: Record<string, RouteResponse>; storage?: Storage } = {}) {
  const msg = {
    uid: 16, account_id: 'work', mailbox: 'INBOX', rowid: 16, message_id: '<16@x>', thread_id: null, from: 'Ann <ann@acme.example>', from_address: 'ann@acme.example',
    sender: null, to: ['me@work.example'], cc: [], reply_to: [], subject: 'Invitation', sent_at: 1_700_000_000, flags: ['\\Seen'], has_attachments: true, body_cached: true,
    is_read: true, is_flagged: false, is_encrypted: false, is_signed: false, attachments: [ICS], ...more,
  } as Message;
  let current: RouteResponse = inv as unknown as RouteResponse;
  let answered = reply;
  const requests = mockRequests({
    'GET /api/user': { display_name: 'Me', has_settings: true, has_caldav: true, oidc_enabled: false, map_url: '', wiki_max_file_mb: 1024, oidc_signed_in: false },
    'GET /api/email/mailboxes': { mailboxes: [] },
    'GET /api/storages': [],
    'GET /api/email/identities': { identities: [{ identity_id: 'i1', account_id: 'work', name: 'Me', email: 'me@work.example', is_default: true, sort_order: 0, signature: '' }] },
    'GET /api/email/image-origins': { origins: [] },
    'GET /api/email/image-blacklist': { origins: [] },
    'GET /api/email/thread': { messages: [] },
    'GET /api/email/thread-events': [],
    'GET /api/caldav/accounts': { accounts: [] },
    'GET /api/calendars': calendars,
    'GET /api/tasks': [],
    'GET /api/linked-pages': [],
    'POST /api/invitation': () => ({ invitation: current, reply: answered }) as unknown as RouteResponse,
    'POST /api/invitation/reply': () => { answered = { ...reply!, standing: 'noted' }; return answered as unknown as RouteResponse; },
    'POST /api/invitation/answer': () => { current = { ...inv, standing: 'same', answer: 'ACCEPTED' } as unknown as RouteResponse; return current; },
    'POST /api/invitation/remove': () => { current = { ...inv, standing: 'new' } as unknown as RouteResponse; return current; },
    ...routes,
  });
  const sent: { path: string; file: unknown; extra: Record<string, unknown> }[] = [];
  const key = 'work INBOX 16';
  const post = async (path: string, file: unknown, extra: Record<string, unknown>, ctx: { request: (u: string, i: object) => Promise<unknown> }) => {
    if (path !== '/api/invitation') sent.push({ path, file, extra });
    const got = (await ctx.request(path, { method: 'POST', body: { file: 'BEGIN:VCALENDAR', ...extra } })) as object;
    return path === '/api/invitation' ? { ...got, key } : got;
  };
  type Ctx = Parameters<typeof post>[3];
  const actions = {
    ...noteLinks,
    files: fileActions, wikiNote, mailTemplates,
    invite: {
      read: (file: unknown, ctx: Ctx) => post('/api/invitation', file, {}, ctx),
      answer: (file: unknown, answer: string, cal: string, lang: string, ctx: Ctx) => post('/api/invitation/answer', file, { answer, cal, lang }, ctx),
      remove: (file: unknown, ctx: Ctx) => post('/api/invitation/remove', file, {}, ctx),
      note: (file: unknown, ctx: Ctx) => post('/api/invitation/reply', file, {}, ctx),
    },
    ics: { preview: async () => [], run: async () => null },
    share: { ...stubs('prepare', 'send', 'download', 'email'), native: () => false }, maps: { open: async () => {} },
    notify: { ...stubs('toggle'), status: () => ({ supported: false, permission: 'default', enabled: false }) },
    mail: {
      open: async () => msg,
      body: async () => ({
        key, message: msg, parts: [], textParts: [], html: '', text: '', quotable: true, mode: 'text', encrypted: false, badges: [], ownKey: null, sender: '', subject: '',
        fromSuspicious: false, linkChecks: {}, files: [], importable: {}, cids: null, pending: false, wholeSize: 0, ...body,
      }),
      ...stubs('editDraft', 'original', 'forwardFiles', 'headers', 'icsFile', 'verify', 'openPart', 'unlock', 'importKey', 'copyText', 'send', 'keepDraft', 'dropDraft', 'popout'),
      wipe: () => {}, place: async () => ({ pictures: [], files: [], failed: false }), signatureText: async (text: string) => text, composeKeys: async () => ({ keys: [], pending: [], vault: [], unlocked: [], unvouched: false }), pendingCompose: () => null,
    },
  };
  const url = 'http://localhost/mail/view/?account_id=work&mailbox=INBOX&uid=16';
  const r = await render(page, { ...app, messages, requests, actions, helpers, url, storage, streams: { '/api/events/stream': mockStream() } } as Parameters<typeof render>[1]);
  await r.settle();
  const card = () => r.root.querySelector('.invitation');
  const buttons = () => [...(card()?.querySelectorAll<HTMLButtonElement>('button') ?? [])];
  const press = async (label: string) => { buttons().find((b) => b.textContent === label)!.click(); await r.settle(); };
  return { ...r, card, buttons, press, sent };
}

test('an invitation says what, where and what else is then, and asks which calendar', async () => {
  const r = await show(invitation({ clashes: [event({ summary: 'Team Lunch', time_range: '10:30-11:30' })] }));
  const text = r.card()!.textContent!;
  expect(text).toContain(m.invite_invites({ who: 'Ann' }));
  expect(text).toContain('Release planning');
  expect(text).toContain('Room 4');
  expect(text).toContain('Team Lunch (10:30–11:30)');
  expect(text).toContain(m.invite_with({ names: 'Ben Carter' }));
  expect(r.card()!.querySelector('[role="note"]')).toBeNull();
  expect([...r.card()!.querySelectorAll('option')].map((o) => o.textContent)).toEqual(['Family', 'Work', 'Home']);
  expect(r.card()!.querySelector('select')!.selectedOptions[0].textContent).toBe('Work');   // (not one others read)
  expect(r.sent).toEqual([]);
});

test('accepting sends the answer with the calendar chosen, which is remembered', async () => {
  const storage = memoryStorage();
  const r = await show(invitation(), { storage });
  const select = r.card()!.querySelector('select')!;
  select.value = 'cal\0/cal/home/';
  select.dispatchEvent(new Event('change', { bubbles: true }));
  await r.press(m.invite_accept());
  expect(r.sent).toHaveLength(1);
  expect(r.sent[0].file).toEqual({ account_id: 'work', mailbox: 'INBOX', uid: 16, filename: 'invite.ics' });
  expect(r.sent[0].extra).toMatchObject({ answer: 'ACCEPTED', cal: 'cal\0/cal/home/' });
  expect(r.card()!.textContent).toContain(m.invite_accepted({ who: 'Ann' }));
  expect(r.card()!.querySelector('select')).toBeNull();
  // another answer is still possible, the same one is not sent twice
  expect(r.buttons().map((b) => b.disabled)).toEqual([true, false, false]);
  expect(JSON.stringify(storage.getItem('sn:event-default-calendar'))).toContain('/cal/home/');
});

test('an accepted event that was deleted since can be accepted again', async () => {
  const r = await show(invitation({ answer: 'ACCEPTED' }));
  expect(r.card()!.textContent).toContain(m.invite_gone({ who: 'Ann' }));
  expect(r.buttons().every((b) => !b.disabled)).toBe(true);
  expect((await show(invitation({ answer: 'DECLINED' }))).buttons().map((b) => b.disabled)).toEqual([false, false, true]);
});

test('an answer that could not be sent says so and can be tried again', async () => {
  const r = await show(invitation(), { routes: { 'POST /api/invitation/answer': { status: 502, body: { error: 'not_told', detail: 'no' } } as unknown as RouteResponse } });
  await r.press(m.invite_maybe());
  expect(r.card()!.querySelector('[role="alert"]')!.textContent).toBe(m.invite_notTold({ who: 'Ann' }));
  expect(r.buttons().every((b) => !b.disabled)).toBe(true);
});

test('an answer that would go elsewhere, or out of an encrypted mail, is warned of first', async () => {
  const r = await show(invitation({ organizer: { name: 'Ann', email: 'ann@elsewhere.example' } }), { msg: { is_encrypted: true, attachments: [] }, body: { encrypted: true, decrypted: true, files: [{ ...ICS, url: 'blob:x' }] } });
  const note = r.card()!.querySelector('[role="note"]')!.textContent!;
  expect(note).toContain('ann@elsewhere.example');
  expect(note).toContain(m.invite_unencrypted());
});

test('a cancelled event is removed on a press only', async () => {
  const r = await show(invitation({ kind: 'cancel', standing: 'newer', account_id: 'cal', calendar_href: '/cal/work/' }));
  expect(r.card()!.textContent).toContain(m.invite_cancelled({ who: 'Ann' }));
  expect(r.buttons().map((b) => b.textContent)).toEqual([m.invite_remove()]);
  await r.press(m.invite_remove());
  expect(r.sent.map((s) => s.path)).toEqual(['/api/invitation/remove']);
  expect(r.card()!.textContent).toContain(m.invite_notInCalendar());
  expect(r.buttons()).toEqual([]);
});

test('nothing to answer: not invited, an older version, somebody else’s event', async () => {
  for (const [inv, text] of [
    [invitation({ invited: null }), m.invite_notInvited()],
    [invitation({ standing: 'older' }), m.invite_older()],
    [invitation({ standing: 'foreign' }), m.invite_foreign()],
  ] as const) {
    const r = await show(inv);
    expect(r.card()!.textContent).toContain(text);
    expect(r.buttons()).toEqual([]);
  }
});

test('no card for another calendar file, a mail without one, or the user’s own invitation', async () => {
  expect((await show(null)).card()).toBeNull();
  expect((await show(invitation(), { msg: { attachments: [] } })).card()).toBeNull();
  expect((await show(invitation({ organizer: { name: 'Me', email: 'ME@work.example' }, invited: null }))).card()).toBeNull();
});

test('a decrypted file is read here, never asked of the server', async () => {
  const { read } = await import('../actions/invitations.ts');
  decryptedFiles.set('invite.ics', new TextEncoder().encode('BEGIN:VCALENDAR Ü'));
  const asked: unknown[] = [];
  const ctx = { request: async (url: string, init: { body: { file: string } }) => { asked.push([url, init.body.file]); return { invitation: invitation(), reply: null }; } };
  const got = await read({ account_id: 'work', mailbox: 'INBOX', uid: 16, filename: 'invite.ics' }, ctx as never);
  decryptedFiles.clear();
  expect(asked).toEqual([['/api/invitation', 'BEGIN:VCALENDAR Ü']]);
  expect(got!.key).toBe('work INBOX 16');
});

test('many guests are counted', () => {
  const attendees = ['a', 'b', 'c', 'd', 'e', 'f'].map((cn) => ({ cn, email: `${cn}@x`, partstat: 'ACCEPTED' as const }));
  expect(invitationGuests(invitation({ event: event({ attendees }) }))).toBe('a, b, c, d +2');
});

const reply = (extra: Partial<GuestReply> = {}): GuestReply =>
  ({ guest: { name: '', email: 'ben@acme.example' }, answer: 'ACCEPTED', standing: 'noted', event: event(), ...extra });

test('a guest’s answer says what it is and that it is noted', async () => {
  const r = await show(null, { reply: reply() });
  expect(r.card()!.textContent).toContain(m.reply_accepts({ who: 'ben@acme.example' }));
  expect(r.card()!.textContent).toContain('Release planning');
  expect(r.card()!.textContent).toContain(m.reply_noted());
  expect(r.buttons()).toEqual([]);
  // to an event that is gone there is nothing to say
  expect((await show(null, { reply: reply({ event: null, standing: 'stranger' }) })).card()).toBeNull();
});

test('an answer from another sender is noted on a press only', async () => {
  const r = await show(null, { reply: reply({ answer: 'DECLINED', standing: 'open' }) });
  expect(r.card()!.textContent).toContain(m.reply_open({ address: 'ben@acme.example' }));
  expect(r.sent).toEqual([]);
  await r.press(m.reply_note());
  expect(r.sent.map((s) => s.path)).toEqual(['/api/invitation/reply']);
  expect(r.card()!.textContent).toContain(m.reply_noted());
  expect(r.buttons()).toEqual([]);
});
