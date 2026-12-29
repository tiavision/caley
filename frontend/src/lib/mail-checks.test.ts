import '../test-messages.ts';
// What the reader warns of (src/lib/mail-checks.ts): links, the sender, a Reply-To elsewhere, risky attachments, the
// account's authserv-ids. The checks are sinter-mail's (mail.checkLink here, as the markup's events give them) and
// the server's (Message.sender).
import { describe, expect, test } from 'vitest';
import { checkLink } from '@tiavision/sinter-mail';   // lazy in the build: every call awaited
import {
  authDetail, domainOf, fileRiskText, hasAuthserv, linkFacts, linkPrompts, mailtoAddress, promptedLink, replyToNote,
  sameSite, senderHints, toggledAuthserv,
} from './mail-checks.ts';
import type { Message, SenderFacts } from './MailTypes.ts';

const msg = (extra: Partial<Message> = {}): Message => ({
  uid: 1, account_id: 'a', mailbox: 'INBOX', rowid: 1, message_id: null, thread_id: null, from: 'Alice <alice@acme.example>',
  from_address: 'alice@acme.example', sender: null, to: ['me@x'], cc: [], reply_to: [], subject: 's', sent_at: 1, flags: [], has_attachments: false,
  body_cached: true, is_read: true, is_flagged: false, is_encrypted: false, is_signed: false, attachments: [], ...extra,
});
const facts = (extra: Partial<SenderFacts> = {}): SenderFacts => ({ known: 'received', impersonates: null, resembles: null, auth: null, ...extra });

describe('links', () => {
  test('a link asks first for any flag but an internationalized name alone', async () => {
    expect(linkPrompts(await checkLink('https://xn--mller-kva.de/', 'Müller'))).toBe(false);
    expect(linkPrompts(await checkLink('https://shop.example/x', 'Shop now'))).toBe(false);
    expect(linkPrompts(await checkLink('https://evil.example/', 'https://bank.example/'))).toBe(true);
    expect(linkPrompts(await checkLink('http://192.0.2.1/login', 'Log in'))).toBe(true);
  });

  test('the event of a link that asks first gives its check; anything else nothing', async () => {
    const link = await checkLink('https://bank.example@evil.example/', 'https://bank.example/login');
    expect(promptedLink(new CustomEvent('mail-link', { detail: link }))).toEqual(link);
    expect(promptedLink(new CustomEvent('mail-link', { detail: await checkLink('https://xn--mller-kva.de/', 'x') }))).toBeNull();
    expect(promptedLink(new CustomEvent('mail-link', { detail: { href: 1 } }))).toBeNull();
    expect(promptedLink(new Event('mail-link'))).toBeNull();
  });

  test('the dialog names what the text says, where the link goes and one reason per flag', async () => {
    const f = linkFacts(await checkLink('https://bank.example@evil.example/', 'https://bank.example/login'));
    expect([f.target, f.shown, f.mailto]).toEqual(['evil.example', 'bank.example', false]);
    expect(f.reasons).toEqual([
      'The link\'s text names bank.example, but it goes to evil.example.',
      'The address puts “bank.example” in front of the real host, evil.example: a trick to make a link look like it goes somewhere else.',
    ]);
    expect(linkFacts(await checkLink('http://192.0.2.1/x', 'Sign in')).reasons).toEqual(['It goes to a numeric address (192.0.2.1) instead of a name.']);
    const homograph = linkFacts(await checkLink('https://xn--pypal-4ve.com/', 'Log in'));
    expect([homograph.shown, homograph.reasons.length]).toEqual([null, 1]);
    expect(homograph.reasons[0]).toContain('xn--pypal-4ve.com');
  });

  test('a mailto link names the address it writes to', async () => {
    expect(mailtoAddress('mailto:Evil%40x.example?subject=hi')).toBe('evil@x.example');
    const f = linkFacts(await checkLink('mailto:a@evil.example', 'support@bank.example'));
    expect([f.target, f.shown, f.mailto]).toEqual(['a@evil.example', 'support@bank.example', true]);
    expect(f.reasons).toEqual(['The text shows support@bank.example, but the link writes to a@evil.example.']);
  });
});

describe('the sender', () => {
  test('domains: the same site is the domain or a subdomain of it on a label boundary', async () => {
    expect(domainOf('A@Mail.Acme.Example')).toBe('mail.acme.example');
    expect([sameSite('mail.acme.example', 'acme.example'), sameSite('acme.example', 'mail.acme.example')]).toEqual([true, true]);
    expect([sameSite('notacme.example', 'acme.example'), sameSite('acme.example.evil', 'acme.example')]).toEqual([false, false]);
  });

  test('a Reply-To on the sender\'s domain is information; on another domain a warning; none for the sender itself or sent mail', async () => {
    expect(replyToNote(msg(), false)).toBeNull();
    expect(replyToNote(msg({ reply_to: ['Alice <ALICE@acme.example>'] }), false)).toBeNull();
    expect(replyToNote(msg({ reply_to: ['Billing <billing@mail.acme.example>'] }), false)).toEqual({ addresses: 'billing@mail.acme.example', otherDomain: false });
    expect(replyToNote(msg({ reply_to: ['"Alice" <payments@settle-now.example>'] }), false)).toEqual({ addresses: 'payments@settle-now.example', otherDomain: true });
    expect(replyToNote(msg({ reply_to: ['x@settle-now.example'] }), true)).toBeNull();
  });

  test('an ordinary message has no hints', async () => {
    expect(senderHints(msg(), false, false)).toEqual([]);
    expect(senderHints(msg({ sender: facts({ known: 'new', auth: { result: 'pass', domain: 'acme.example' } }) }), false, false)).toEqual([]);
  });

  test('each finding is one sentence with its values, a Reply-To elsewhere among them', async () => {
    const phish = msg({
      from: '"Alice Brennan" <alice.brennan@acrne.example>', from_address: 'alice.brennan@acrne.example',
      reply_to: ['"Alice Brennan" <payments@settle-now.example>'],
      sender: facts({ known: 'new', impersonates: { name: 'Alice Brennan', own: false, addresses: ['alice@acme.example'] }, resembles: 'acme.example', auth: { result: 'fail', domain: null } }),
    });
    expect(senderHints(phish, false, true)).toEqual([
      { kind: 'auth', text: 'Your mail server could not confirm that this message comes from acrne.example: the domain\'s sender check (DMARC) failed. The sender may be forged.' },
      { kind: 'impersonates', text: '“Alice Brennan” is the name of one of your contacts, but alice.brennan@acrne.example is not one of their addresses. You know Alice Brennan as alice@acme.example.' },
      { kind: 'resembles', text: 'acrne.example looks like acme.example, but it is a different domain.' },
      { kind: 'suspicious', text: 'The sender\'s name or address is written in a form that can mislead: read the whole address.' },
      { kind: 'reply-to', text: 'Replies go to payments@settle-now.example, not to the sender\'s domain acrne.example.' },
    ]);
    // the user's own name
    const own = msg({ sender: facts({ impersonates: { name: 'Demo User', own: true, addresses: ['demo@work.example', 'demo@home.example'] } }) });
    expect(senderHints(own, false, false)[0]!.text).toBe('“Demo User” is your own name, but alice@acme.example is not one of your addresses (demo@work.example, demo@home.example).');
    // nothing for the user's own sent messages
    expect(senderHints(phish, true, true)).toEqual([]);
  });

  test('the details say quietly what the mail server confirmed, or that it could not; nothing without a check or when it failed', async () => {
    expect(authDetail(msg({ sender: facts({ auth: { result: 'pass', domain: 'acme.example' } }) }))).toBe('Confirmed by your mail server: acme.example');
    expect(authDetail(msg({ sender: facts({ auth: { result: 'none', domain: null } }) }))).toBe('Your mail server could not confirm the sender');
    expect(authDetail(msg({ sender: facts({ auth: { result: 'fail', domain: null } }) }))).toBe('');
    expect(authDetail(msg({ sender: facts() }))).toBe('');
    expect(authDetail(msg())).toBe('');
  });
});

describe('attachments and the account', () => {
  test('what a risky attachment can do', async () => {
    expect(fileRiskText('page', 'invoice.pdf.html')).toBe('invoice.pdf.html opens as a web page, which can show a fake sign-in form. Never enter a password in it.');
    expect(fileRiskText('program', 'setup.exe')).toContain('run programs');
    expect(fileRiskText('macro', 'a.xlsm')).toContain('macros');
    expect(fileRiskText(null, 'a.pdf')).toBe('');
  });

  test('a suggested authserv-id is added to the field, or taken out again', async () => {
    expect(toggledAuthserv('', 'mx.work.example')).toBe('mx.work.example');
    expect(toggledAuthserv('mx.a, mx.b', 'mx.c')).toBe('mx.a mx.b mx.c');
    expect(toggledAuthserv('mx.a MX.Work.Example', 'mx.work.example')).toBe('mx.a');
    expect([hasAuthserv('mx.a,mx.b', 'MX.B'), hasAuthserv('mx.ab', 'mx.a')]).toEqual([true, false]);
  });
});
