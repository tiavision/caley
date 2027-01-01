// @vitest-environment node
// Real openpgp needs node (see src/lib/pgp/sign-verify.test.ts).
// body() on encrypted and signed mail against a server that cuts large attachments out (here sinter-mail's reference
// cutter, mail.cut; backend/src/email/cut.rs follows its rules). A signed mail is shown from the cut message at once,
// marked signed, its signature checked when the reader asks (verify()). Every message is fetched cut first: an
// armored ciphertext is never cut, so it comes whole in that request; a cut (base64) one is never decrypted from the
// cut message: the reader fetches the whole message at once.
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import * as openpgp from 'openpgp';
import * as mail from '@tiavision/sinter-mail';
import type { CallContext } from '@tiaforge-ui/sinter';
import { body, forwardFiles, openPart, verify, wipe } from './mail.ts';
import { buildProtectedMime, type ProtectedComposeMessage } from '../lib/pgp/compose.ts';
import { lock, openVault } from '../lib/pgp/session.ts';
import type { Message } from '../lib/mail.ts';

const keys = (email: string) => openpgp.generateKey({ userIDs: [{ name: email.split('@')[0], email }], format: 'object' });
const pdf = () => new File([new Uint8Array(300_000).fill(0x25)], 'report.pdf', { type: 'application/pdf' });

function draft(over: Partial<ProtectedComposeMessage>): ProtectedComposeMessage {
  return {
    identity: { name: 'Alice', email: 'alice@example.com' }, to: ['bob@example.com'], cc: [], subject: 'Report',
    body: 'The report is attached.', inReplyTo: null, references: null, attachments: [pdf()],
    encrypt: true, sign: false, encryptionKeys: [], signingKey: null, ...over,
  } as ProtectedComposeMessage;
}

/** PGP/MIME as some clients send it: the ciphertext binary, base64-encoded (so it can be cut, unlike armor). */
async function binaryEncrypted(to: openpgp.PublicKey): Promise<Uint8Array> {
  const inner = ['Content-Type: multipart/mixed; boundary="i"', '', '--i', 'Content-Type: text/plain; charset=utf-8', '',
    'The report is attached.', '--i', 'Content-Type: application/pdf; name="report.pdf"',
    'Content-Disposition: attachment; filename="report.pdf"', 'Content-Transfer-Encoding: base64', '',
    Buffer.from(new Uint8Array(300_000).fill(0x25)).toString('base64').replace(/.{76}/g, '$&\r\n'), '--i--', ''].join('\r\n');
  const ciphertext = await openpgp.encrypt({ message: await openpgp.createMessage({ text: inner }), encryptionKeys: to, format: 'binary' });
  return Uint8Array.from(Buffer.from([
    'From: Alice <alice@example.com>', 'To: bob@example.com', 'Subject: ...', 'MIME-Version: 1.0',
    'Content-Type: multipart/encrypted; protocol="application/pgp-encrypted"; boundary="e"', '',
    '--e', 'Content-Type: application/pgp-encrypted', '', 'Version: 1', '',
    '--e', 'Content-Type: application/octet-stream; name="encrypted.pgp"', 'Content-Transfer-Encoding: base64', '',
    Buffer.from(ciphertext as Uint8Array).toString('base64').replace(/.{76}/g, '$&\r\n'), '--e--', '',
  ].join('\r\n')));
}

let whole = new Uint8Array();
let flags = { is_encrypted: false, is_signed: false };
let trusted: { fingerprint: string; email: string; armored: string; is_own: boolean; source: string; trust: string }[] = [];
let calls: string[] = [];
let uid = 100;
let cutOptions: { rootCiphertext?: boolean } = {};   // the stand-in server's mail.cut options
let serverFrom = 'Alice <alice@example.com>';        // the From the stand-in server reports (Message.from)
let serverSender: string | null = 'alice@example.com';   // and its sender's address (Message.from_address)
let posted: { email: string; source: string }[] = [];    // the keys POSTed to /api/pgp/key
let vault: object | null;
let serverMailbox = 'INBOX';                              // the message's own mailbox (Message.mailbox)
let serverFacts: object | null = null;                    // what the server says of the sender (Message.sender)
let attachments: { filename: string; content_type: string; size: number; content_id: null; bytes: string }[] = [];   // the server's list

beforeEach(() => {
  calls = [];
  trusted = [];
  cutOptions = {};
  serverFrom = 'Alice <alice@example.com>';
  serverSender = 'alice@example.com';
  posted = [];
  vault = null;
  serverMailbox = 'INBOX';
  serverFacts = null;
  attachments = [];
  vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
    const range = new Headers(init?.headers).get('Range');
    calls.push(range ? `${url} ${range}` : url);
    if (url.startsWith('/api/email/message?')) {
      return Response.json({
        uid: Number(new URL(url, 'http://x').searchParams.get('uid')), account_id: 'work', mailbox: serverMailbox, rowid: 1,
        message_id: null, thread_id: null, from: serverFrom, from_address: serverSender, sender: serverFacts, to: ['bob@example.com'], cc: [], subject: '...',
        sent_at: 1, flags: [], has_attachments: true, body_cached: true, is_read: true, is_flagged: false,
        attachments: attachments.map(({ bytes: _, ...a }) => a), ...flags,
      });
    }
    if (url === '/api/pgp/vault' && vault) return Response.json(vault);
    if (url === '/api/pgp/keys') return Response.json(trusted);
    if (url === '/api/pgp/key' && init?.method === 'POST') { posted.push(JSON.parse(String(init.body))); return Response.json({}); }
    if (url.startsWith('/api/email/attachment?')) return new Response(attachments.find((a) => url.endsWith(`filename=${encodeURIComponent(a.filename)}`))?.bytes ?? '', { status: 200 });
    if (!url.startsWith('/api/email/message/raw?')) return new Response('', { status: 404 });
    if (range) {
      const [, a, b] = /bytes=(\d+)-(\d+)/.exec(range)!;
      return new Response(whole.slice(Number(a), Number(b) + 1), { status: 206 });
    }
    if (!url.includes('omit=')) return new Response(whole, { headers: { ETag: '"e"' } });
    const cut = await mail.cut(whole, cutOptions);
    return new Response(cut.raw, { headers: { ETag: '"e"', 'Mail-Holes': JSON.stringify(cut.holes) } });
  });
});
afterEach(() => { wipe(); lock(); vi.unstubAllGlobals(); });

const ctx = () => ({ signal: new AbortController().signal, request: (url: string) => fetch(url).then((r) => r.json()) }) as unknown as CallContext;
const read = () => body({ account_id: 'work', mailbox: 'INBOX', uid: ++uid }, ctx());
const again = () => body({ account_id: 'work', mailbox: 'INBOX', uid }, ctx());   // the reader's refresh(body)
const ref = () => ({ account_id: 'work', mailbox: 'INBOX', uid });
const raws = () => calls.filter((c) => c.startsWith('/api/email/message/raw')).map((c) => (c.includes('bytes=') ? 'range' : c.includes('omit=') ? 'cut' : 'whole'));
async function unlockAs(key: openpgp.PrivateKey) {
  openVault(await crypto.subtle.generateKey({ name: 'AES-GCM', length: 256 }, false, ['encrypt']), new Map([[key.getFingerprint(), key]]));
}

test('caley\'s encrypted mail (armored) is never cut: one request, decrypted with its attachment', async () => {
  const bob = await keys('bob@example.com');
  whole = await buildProtectedMime(draft({ encryptionKeys: [bob.publicKey] }));
  expect((await mail.cut(whole)).holes).toEqual([]);                     // armor's lines start with `--`
  await unlockAs(bob.privateKey);
  flags = { is_encrypted: true, is_signed: false };
  const b = await read();
  expect(raws()).toEqual(['cut']);
  expect(b.parts.map((p) => [p.kind, p.text.trim()])).toEqual([['text', 'The report is attached.']]);
  expect(b.files.map((f) => [f.filename, f.size])).toEqual([['report.pdf', 300_000]]);
  expect(b.badges).toContain('encrypted');
});

test('an encrypted mail is passed on with what was in it, two files of one name told apart, not with its ciphertext', async () => {
  const bob = await keys('bob@example.com');
  const shot = (byte: number) => new File([new Uint8Array(10).fill(byte)], 'image.png', { type: 'image/png' });
  whole = await buildProtectedMime(draft({ encryptionKeys: [bob.publicKey], attachments: [shot(1), shot(2)] }));
  await unlockAs(bob.privateKey);
  flags = { is_encrypted: true, is_signed: false };
  attachments = [{ filename: 'encrypted.asc', content_type: 'application/octet-stream', size: 1, content_id: null, bytes: 'x' }];
  const b = await read();
  const { files, missing } = await forwardFiles(b.message, b);
  expect(files.map((f) => f.name)).toEqual(['image.png', 'image-2.png']);
  expect(await Promise.all(files.map(async (f) => new Uint8Array(await f.arrayBuffer())[0]))).toEqual([1, 2]);
  expect(missing).toEqual([]);
});

test('a root base64 ciphertext a server cut anyway: the decrypt step is incomplete, so the reader fetches it whole at once and decrypts', async () => {
  const bob = await keys('bob@example.com');
  whole = await binaryEncrypted(bob.publicKey);
  expect((await mail.cut(whole)).holes).toEqual([]);                    // a cutter leaves the root's ciphertext whole (as cut.rs)
  cutOptions = { rootCiphertext: true };                                // a server that cuts it anyway
  expect((await mail.cut(whole, cutOptions)).holes).toHaveLength(1);
  await unlockAs(bob.privateKey);
  flags = { is_encrypted: true, is_signed: false };
  const b = await read();
  expect(raws()).toEqual(['cut', 'whole']);                             // at once, never a range of the ciphertext
  expect(b.parts.map((p) => [p.kind, p.text.trim()])).toEqual([['text', 'The report is attached.']]);
  expect(b.files.map((f) => f.filename)).toEqual(['report.pdf']);
  expect(b.error).toBe('');
});

test('a signed mail whose attachment the server cut: shown at once, marked signed, verified when the reader asks', async () => {
  const alice = await keys('alice@example.com');
  whole = await buildProtectedMime(draft({ encrypt: false, sign: true, signingKey: alice.privateKey }));
  expect((await mail.cut(whole)).holes).toHaveLength(1);                 // the PDF, under the signature
  trusted = [{ fingerprint: alice.publicKey.getFingerprint(), email: 'alice@example.com', armored: alice.publicKey.armor(), is_own: false, source: 'manual', trust: 'trusted' }];
  flags = { is_encrypted: false, is_signed: true };
  const b = await read();
  expect(raws()).toEqual(['cut']);                                      // shown without downloading the PDF
  expect(b.parts.map((p) => p.text.trim())).toEqual(['The report is attached.']);
  expect(b.pending).toBe(true);
  expect(b.badges).toEqual(['signed']);
  expect(b.wholeSize).toBe(whole.length);

  await again();                                                        // a reload alone downloads nothing more
  expect(raws()).toEqual(['cut']);
  verify(ref());
  const full = await again();
  expect(raws()).toEqual(['cut', 'whole']);
  expect(full.pending).toBe(false);
  expect(full.badges).toEqual(['verified']);
  expect(full.parts.map((p) => p.text.trim())).toEqual(['The report is attached.']);
  await again();                                                        // verified: the whole message is kept
  expect(raws()).toEqual(['cut', 'whole']);
});

test('a signed mail with nothing cut: verified at once, in one request', async () => {
  const alice = await keys('alice@example.com');
  whole = await buildProtectedMime(draft({ encrypt: false, sign: true, signingKey: alice.privateKey, attachments: [] }));
  trusted = [{ fingerprint: alice.publicKey.getFingerprint(), email: 'alice@example.com', armored: alice.publicKey.armor(), is_own: false, source: 'manual', trust: 'trusted' }];
  flags = { is_encrypted: false, is_signed: true };
  const b = await read();
  expect(raws()).toEqual(['cut']);
  expect(b.pending).toBe(false);
  expect(b.badges).toEqual(['verified']);
});

test('sent mail signed with the own key for an address other than the key\'s first: verified, while the vault vouches for the key', async () => {
  const me = await openpgp.generateKey({
    userIDs: [{ name: 'Alice', email: 'first@example.com' }, { name: 'Alice', email: 'alice@example.com' }], format: 'object',
  });
  const fingerprint = me.publicKey.getFingerprint().toUpperCase();
  // the server keeps an own key under its first user ID's address (vault-steps.ts uploadPublicKey)
  const own = { fingerprint, email: 'first@example.com', armored: me.publicKey.armor(), is_own: true, source: 'imported', trust: 'trusted' };
  whole = await buildProtectedMime(draft({ encryptionKeys: [me.publicKey], sign: true, signingKey: me.privateKey, attachments: [] }));
  trusted = [own];
  flags = { is_encrypted: true, is_signed: false };
  await unlockAs(me.privateKey);
  expect((await read()).badges).toEqual(['encrypted', 'verified']);
  trusted = [];                                                         // the public copy never reached the server
  expect((await read()).badges).toEqual(['encrypted', 'verified']);

  // locked: the fingerprints this browser kept from its last unlock vouch for the stored copy
  lock();
  whole = await buildProtectedMime(draft({ encrypt: false, sign: true, signingKey: me.privateKey, attachments: [] }));
  trusted = [own];
  flags = { is_encrypted: false, is_signed: true };
  const storage: Record<string, string> = {
    'caley-pgp-vault-checkpoints-v2': JSON.stringify({ 'v|cred': { epoch: 1, commitment: '', keys: [fingerprint] } }),
    'caley-pgp-local-device-credential-ids': JSON.stringify(['cred']),
  };
  vi.stubGlobal('localStorage', { getItem: (k: string) => storage[k] ?? null, setItem: () => {}, removeItem: () => {} });
  expect((await read()).badges).toEqual(['verified']);
  vi.stubGlobal('localStorage', { getItem: () => null, setItem: () => {}, removeItem: () => {} });
  // only the server says the key is the user's own: neither verified nor "not verified", the vault settles it
  expect((await read())).toMatchObject({ badges: ['from_unknown'], ownKey: null });   // (no vault to ask)
  vault = { revision: 1, manifest: { iv: '', ciphertext: '' }, keys: [{ fingerprint }], devices: [{ cred_id: 'cred', status: 'active', wrap: {} }], recovery: null };
  expect((await read())).toMatchObject({ badges: [], ownKey: 'add' });                // a browser that is no device of the vault
  const device = (keys?: string[]): Record<string, string> => ({
    'caley-pgp-local-device-credential-ids': JSON.stringify(['cred']),
    'caley-pgp-vault-checkpoints-v2': JSON.stringify({ 'v|cred': { epoch: 1, commitment: '', keys } }),
  });
  vi.stubGlobal('localStorage', { getItem: (k: string) => device()[k] ?? null, setItem: () => {}, removeItem: () => {} });
  expect((await read())).toMatchObject({ badges: [], ownKey: 'unlock' });
  await unlockAs(me.privateKey);
  expect((await again())).toMatchObject({ badges: ['verified'], ownKey: null });
});

test('a key the server calls the user\'s own, but the vault does not vouch for: not verified once the vault is open', async () => {
  const me = await keys('me@example.com');
  const planted = await keys('alice@example.com');
  whole = await buildProtectedMime(draft({ encrypt: false, sign: true, signingKey: planted.privateKey, attachments: [] }));
  flags = { is_encrypted: false, is_signed: true };
  trusted = [{ fingerprint: planted.publicKey.getFingerprint(), email: 'other@example.com', armored: planted.publicKey.armor(), is_own: true, source: 'imported', trust: 'trusted' }];
  vault = { revision: 1, manifest: { iv: '', ciphertext: '' }, keys: [], devices: [], recovery: null };
  expect((await read())).toMatchObject({ badges: ['from_unknown'], ownKey: null });
  vault = { ...vault, keys: [{ fingerprint: planted.publicKey.getFingerprint().toUpperCase() }] };   // (the server names it there too)
  expect((await read())).toMatchObject({ badges: [], ownKey: 'add' });
  await unlockAs(me.privateKey);
  expect((await again())).toMatchObject({ badges: ['from_unknown'], ownKey: null });
});

test('someone else\'s key speaks only for the address it was stored for, whatever its user IDs name', async () => {
  const mallory = await openpgp.generateKey({
    userIDs: [{ name: 'Mallory', email: 'mallory@example.com' }, { name: 'Alice', email: 'alice@example.com' }], format: 'object',
  });
  whole = await buildProtectedMime(draft({ encrypt: false, sign: true, signingKey: mallory.privateKey, attachments: [] }));
  trusted = [{ fingerprint: mallory.publicKey.getFingerprint(), email: 'mallory@example.com', armored: mallory.publicKey.armor(), is_own: false, source: 'imported', trust: 'trusted' }];
  flags = { is_encrypted: false, is_signed: true };
  expect((await read()).badges).toEqual(['from_unknown']);
});

test('a bad signature over a cut attachment: shown as signed, the warning once verified', async () => {
  const alice = await keys('alice@example.com');
  const signed = new TextDecoder().decode(await buildProtectedMime(draft({ encrypt: false, sign: true, signingKey: alice.privateKey })));
  whole = new TextEncoder().encode(signed.replace('JSUl', 'JSUm'));      // one byte of the PDF changed after signing
  trusted = [{ fingerprint: alice.publicKey.getFingerprint(), email: 'alice@example.com', armored: alice.publicKey.armor(), is_own: false, source: 'manual', trust: 'trusted' }];
  flags = { is_encrypted: false, is_signed: true };
  const b = await read();
  expect(b.badges).toEqual(['signed']);
  verify(ref());
  const full = await again();
  expect(full.badges).not.toContain('verified');
  expect(full.parts.map((p) => p.mark)).toEqual(['verification_failed']);
});

test('an encrypted message forwarded in a plain one, its ciphertext cut: shown closed, opened with one click, read whole', async () => {
  const bob = await keys('bob@example.com');
  const forward = new TextDecoder().decode(await binaryEncrypted(bob.publicKey));
  whole = Uint8Array.from(Buffer.from([
    'From: Carol <carol@example.com>', 'To: bob@example.com', 'Subject: Fwd: report', 'MIME-Version: 1.0',
    'Content-Type: multipart/mixed; boundary="f"', '',
    '--f', 'Content-Type: text/plain; charset=utf-8', '', 'See the forward below.',
    '--f', 'Content-Type: message/rfc822', '', forward.trimEnd(), '--f--', '',
  ].join('\r\n')));
  expect((await mail.cut(whole)).holes).toHaveLength(1);                 // not the root's: opened only on request
  await unlockAs(bob.privateKey);
  flags = { is_encrypted: false, is_signed: false };
  const b = await read();
  expect(raws()).toEqual(['cut']);
  const part = b.parts.find((p) => p.kind === 'encrypted')!;
  expect(part.reason).toBe('incomplete');
  expect(part.step === '' || part.step.endsWith('#cut')).toBe(true);   // a cut message's: no step of the whole message matches it
  expect(b.parts.filter((p) => p.kind === 'text').map((p) => p.text.trim())).toEqual(['See the forward below.']);

  openPart(ref(), part.step, part.id);
  const opened = await again();
  expect(raws()).toEqual(['cut', 'whole']);
  expect(opened.parts.filter((p) => p.kind === 'text').map((p) => p.text.trim())).toEqual(['See the forward below.', 'The report is attached.']);
  expect(opened.parts.some((p) => p.kind === 'encrypted')).toBe(false);
});

test('a signature by a key found in mail that the user has not accepted is not verified', async () => {
  const alice = await keys('alice@example.com');
  whole = await buildProtectedMime(draft({ encrypt: false, sign: true, signingKey: alice.privateKey, attachments: [] }));
  trusted = [{ fingerprint: alice.publicKey.getFingerprint(), email: 'alice@example.com', armored: alice.publicKey.armor(), is_own: false, source: 'harvested_autocrypt', trust: 'unverified' }];
  flags = { is_encrypted: false, is_signed: true };
  const b = await read();
  expect(b.badges).not.toContain('verified');
  expect(b.parts.map((p) => p.mark)).toEqual(['unverified']);
});

test('verified for another sender than the server reports: the reader gets the checked sender and the warning', async () => {
  const alice = await keys('alice@example.com');
  whole = await buildProtectedMime(draft({ encrypt: false, sign: true, signingKey: alice.privateKey, attachments: [] }));
  trusted = [{ fingerprint: alice.publicKey.getFingerprint(), email: 'alice@example.com', armored: alice.publicKey.armor(), is_own: false, source: 'imported', trust: 'trusted' }];
  flags = { is_encrypted: false, is_signed: true };
  serverFrom = 'Mallory <mallory@evil.example>';                      // the server parsed another From than the reader
  serverSender = 'mallory@evil.example';
  const b = await read();
  expect(b.badges).toEqual(['verified', 'from_differs']);
  expect(b.sender).toBe('Alice <alice@example.com>');

  serverFrom = 'alice@example.com';
  serverSender = 'alice@example.com';
  const same = await read();
  expect(same.badges).toEqual(['verified']);
  expect(same.sender).toBe('');
});

test('an attached public key is offered with its fingerprint and user IDs, for the sender only when it names the sender', async () => {
  const alice = await keys('alice@example.com');
  const other = await keys('someone@elsewhere.example');
  whole = new TextEncoder().encode(['From: Alice <alice@example.com>', 'To: bob@example.com', 'Subject: keys', 'Content-Type: text/plain', '', 'My keys.', ''].join('\r\n'));
  flags = { is_encrypted: false, is_signed: false };
  const attach = (filename: string, key: openpgp.PublicKey) => ({ filename, content_type: 'application/pgp-keys', size: 1, content_id: null, bytes: key.armor() });
  attachments = [attach('alice.asc', alice.publicKey), attach('other.asc', other.publicKey)];
  const b = await read();
  expect(b.importable['alice.asc']).toMatchObject({ claimsAddress: true, sender: 'alice@example.com', body: { email: 'alice@example.com', source: 'message_attachment' } });
  expect(b.importable['alice.asc']!.facts).toEqual({ fingerprint: alice.publicKey.getFingerprint().toUpperCase(), userIds: ['alice <alice@example.com>'], emails: ['alice@example.com'] });
  expect(b.importable['other.asc']).toMatchObject({ claimsAddress: false, body: { email: '' }, facts: { emails: ['someone@elsewhere.example'] } });

  // a key found in mail (not accepted) still gets the button; a trusted one does not
  trusted = [
    { fingerprint: alice.publicKey.getFingerprint(), email: 'alice@example.com', armored: alice.publicKey.armor(), is_own: false, source: 'harvested_autocrypt', trust: 'unverified' },
    { fingerprint: other.publicKey.getFingerprint(), email: 'someone@elsewhere.example', armored: other.publicKey.armor(), is_own: false, source: 'imported', trust: 'trusted' },
  ];
  const again = await read();
  expect(Object.keys(again.importable)).toEqual(['alice.asc']);
});

// A display name that holds an angle-address (`"<ceo@bank.example>" <attacker@evil.example>`): the server sends the
// sender's address apart (Message.from_address), and only that is what keys are bound to.
const forgedFrom = '"<ceo@bank.example>" <attacker@evil.example>';
async function fromAttacker(headers: string[]) {
  return new TextEncoder().encode([`From: ${forgedFrom}`, 'To: bob@example.com', 'Subject: keys', ...headers, 'Content-Type: text/plain', '', 'Hi.', ''].join('\r\n'));
}
const autocrypt = (addr: string, key: openpgp.PublicKey) =>
  `Autocrypt: addr=${addr}; keydata=${Buffer.from(key.write()).toString('base64')}`;
const settled = () => new Promise((resolve) => setTimeout(resolve, 50));   // harvestAutocrypt runs in the background

test('a display name naming another address harvests no Autocrypt key and offers no attached key for that address', async () => {
  const ceo = await keys('ceo@bank.example');
  whole = await fromAttacker([autocrypt('ceo@bank.example', ceo.publicKey)]);
  flags = { is_encrypted: false, is_signed: false };
  serverFrom = forgedFrom;
  serverSender = 'attacker@evil.example';
  attachments = [{ filename: 'ceo.asc', content_type: 'application/pgp-keys', size: 1, content_id: null, bytes: ceo.publicKey.armor() }];
  const b = await read();
  await settled();
  expect(posted).toEqual([]);
  expect(b.importable['ceo.asc']).toMatchObject({ claimsAddress: false, sender: 'attacker@evil.example', body: { email: '' } });
});

test('the sender\'s own Autocrypt key is harvested for its address; none without a single sender address', async () => {
  const attacker = await keys('attacker@evil.example');
  whole = await fromAttacker([autocrypt('attacker@evil.example', attacker.publicKey)]);
  flags = { is_encrypted: false, is_signed: false };
  serverFrom = forgedFrom;
  serverSender = 'attacker@evil.example';
  await read();
  await settled();
  expect(posted).toMatchObject([{ email: 'attacker@evil.example', source: 'harvested_autocrypt' }]);

  posted = [];
  serverSender = null;                                                 // From with no mailbox or more than one
  attachments = [{ filename: 'a.asc', content_type: 'application/pgp-keys', size: 1, content_id: null, bytes: attacker.publicKey.armor() }];
  const b = await read();
  await settled();
  expect(posted).toEqual([]);
  expect(b.importable['a.asc']).toMatchObject({ claimsAddress: false, sender: '', body: { email: '' } });
});

test('no Autocrypt key is kept from a mail its server refused, or from one in Junk or Trash; an inbox mail\'s is', async () => {
  const attacker = await keys('attacker@evil.example');
  whole = await fromAttacker([autocrypt('attacker@evil.example', attacker.publicKey)]);
  flags = { is_encrypted: false, is_signed: false };
  serverFrom = 'attacker@evil.example';
  serverSender = 'attacker@evil.example';
  const facts = (result: string) => ({ known: 'new', impersonates: null, resembles: null, auth: { result, domain: null } });
  for (const [mailbox, sender] of [['INBOX', facts('fail')], ['Junk', null], ['INBOX.Spam', facts('pass')], ['Trash', null], ['Deleted Items', null]] as const) {
    serverMailbox = mailbox;
    serverFacts = sender;
    await read();
    await settled();
    expect(posted, mailbox).toEqual([]);
  }
  serverMailbox = 'Archive/2026';
  serverFacts = facts('none');
  await read();
  await settled();
  expect(posted).toMatchObject([{ email: 'attacker@evil.example', source: 'harvested_autocrypt' }]);
});

test('an attached key for an address another trusted key is stored for: its key change is listed', async () => {
  const alice = await keys('alice@example.com');
  const old = await keys('alice@example.com');
  whole = new TextEncoder().encode(['From: Alice <alice@example.com>', 'To: bob@example.com', 'Subject: keys', 'Content-Type: text/plain', '', 'New key.', ''].join('\r\n'));
  flags = { is_encrypted: false, is_signed: false };
  attachments = [{ filename: 'alice.asc', content_type: 'application/pgp-keys', size: 1, content_id: null, bytes: alice.publicKey.armor() }];
  trusted = [{ fingerprint: old.publicKey.getFingerprint(), email: 'alice@example.com', armored: old.publicKey.armor(), is_own: false, source: 'imported', trust: 'trusted' }];
  const b = await read();
  expect(b.importable['alice.asc']).toMatchObject({ claimsAddress: true, changes: ['alice@example.com'] });
  trusted = [];
  expect((await read()).importable['alice.asc']!.changes).toEqual([]);
});
