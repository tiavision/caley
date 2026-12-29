// The web beside the phone (PhoneTest's encrypted mail, .github/workflows/app.yml): a browser with a passkey that makes the
// demo user's vault as a person does, puts an encrypted mail and a signed one there, then lets in every device
// that asks. Runs until it is ended. `node index.mjs [http://localhost:3000]`, a DEMO_MODE server without a vault.
import { chromium } from 'playwright-core';
import * as openpgp from 'openpgp';

const BASE = process.argv[2] ?? 'http://localhost:3000';
const ME = 'demo@work.example';
const browser = await chromium.launch(process.env.CHROMIUM ? { executablePath: process.env.CHROMIUM } : { channel: 'chrome' });
const context = await browser.newContext({ locale: 'en-US' });
const page = await context.newPage();
page.on('dialog', (d) => { console.log('asked:', d.message().replace(/\s+/g, ' ')); void d.accept(); });
const devtools = await context.newCDPSession(page);
await devtools.send('WebAuthn.enable');
await devtools.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', ctap2Version: 'ctap2_1', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, hasPrf: true, automaticPresenceSimulation: true } });

const api = async (method, path, options = {}) => {
  const res = await context.request.fetch(BASE + path, { method, ...options });
  if (!res.ok()) throw new Error(`${method} ${path}: ${res.status()} ${await res.text()}`);
  const text = await res.text();
  return text.startsWith('{') || text.startsWith('[') ? JSON.parse(text) : text;
};
await api('POST', '/auth/login');
const mine = async () => (await api('GET', '/api/email/identities')).identities.find((i) => i.email === ME)?.identity_id;
if (!await mine()) await api('POST', '/api/email/identity', { data: { account_id: 'demo-work', name: 'Demo', email: ME, is_default: true } });
const identity = await mine();

await page.goto(`${BASE}/en/settings/?tab=encryption`);
await page.getByLabel('Create private key').first().click();
const dialog = page.locator('#pgp-private-key-dialog');
await dialog.locator('input[type=text]').first().fill('Demo');
await dialog.locator('input[type=email]').fill(ME);
await dialog.getByText('Create key', { exact: true }).click();
await dialog.getByText('Create vault and unlock method').waitFor();
await dialog.locator('input[type=text]').first().fill('Laptop');
await dialog.getByText('Create vault and unlock method').click();
await page.getByText('Laptop').first().waitFor();

// ── The mails: kept as drafts, the one way in a demo server has ──
const own = (await api('GET', '/api/pgp/keys')).find((k) => k.is_own);
const inner = [
  'Content-Type: multipart/mixed; boundary="in"; protected-headers="v1"', 'Subject: The secret plan', `From: Demo <${ME}>`, `To: ${ME}`, '',
  '--in', 'Content-Type: text/html; charset=utf-8', '', '<p>Meet at the <b>old harbour</b>.</p><p style="background:#ff00ff;color:#ff00ff;height:120px">.</p>',
  '--in', 'Content-Type: text/plain; charset=utf-8', 'Content-Disposition: attachment; filename="map.txt"', '', 'left, then right', '--in--', '',
].join('\r\n');
const cipher = await openpgp.encrypt({ message: await openpgp.createMessage({ text: inner }), encryptionKeys: await openpgp.readKey({ armoredKey: own.armored }) });
const put = async (id, subject, body) => {
  const mime = [`Date: ${new Date().toUTCString()}`, `Message-ID: <${id}@test.example>`, `From: Demo <${ME}>`, `To: ${ME}`, `Subject: ${subject}`, 'MIME-Version: 1.0', ...body].join('\r\n');
  const { mailbox } = await api('POST', '/api/email/draft', { multipart: { identity_id: identity, raw_mime: { name: 'm.eml', mimeType: 'message/rfc822', buffer: Buffer.from(mime) } } });
  const { uid } = (await api('GET', `/api/email/messages?account_id=demo-work&mailbox=${mailbox}`)).messages.find((m) => m.subject === subject);
  const message = { account_id: 'demo-work', mailbox, uid };
  await api('PATCH', '/api/email/message/flags', { data: { ...message, flags: ['\\Draft'], set: false } });
  console.log(subject, JSON.stringify(message));
};
await put('encrypted', '[...]', ['Content-Type: multipart/encrypted; protocol="application/pgp-encrypted"; boundary="out"', '', '--out', 'Content-Type: application/pgp-encrypted', '', 'Version: 1', '', '--out', 'Content-Type: application/octet-stream; name="encrypted.asc"', '', cipher, '--out--', '']);
// (by a key nobody here knows: the mark says so)
const { privateKey } = await openpgp.generateKey({ userIDs: [{ name: 'Demo', email: ME }], format: 'object' });
const signed = 'Content-Type: text/plain; charset=utf-8\r\n\r\nSigned by hand.';
const signature = await openpgp.sign({ message: await openpgp.createMessage({ binary: new Uint8Array(Buffer.from(signed)) }), signingKeys: privateKey, detached: true });
await put('signed', 'A signed note', ['Content-Type: multipart/signed; protocol="application/pgp-signature"; micalg=pgp-sha512; boundary="out"', '', '--out', signed, '--out', 'Content-Type: application/pgp-signature; name="signature.asc"', '', signature, '--out--', '']);
console.log('ready');

// ── The settings page stays open and unlocked, and lets in who asks ──
for (;;) {
  const unlock = page.getByRole('button', { name: 'Unlock vault with passkey' });
  if (await unlock.isVisible()) await unlock.click();
  const approve = page.getByText('Compare emoji and approve').first();
  if (await approve.isVisible() && await approve.isEnabled()) { await approve.click(); console.log('approved'); await page.waitForTimeout(2000); }
  await page.waitForTimeout(500);
}
