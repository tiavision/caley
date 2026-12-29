// The web beside the phone (PhoneTest's encrypted mail and wiki, .github/workflows/app.yml): a browser with a passkey that makes the
// demo user's vault as a person does, puts an encrypted mail, a signed one and an encrypted wiki there, then lets in every device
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
// ── An encrypted wiki with a page below another and a picture (magenta), and the page's text linking both ──
const button = (name) => page.getByRole('button', { name, exact: true });
await page.goto(`${BASE}/en/wiki/`);
await page.locator('[popovertarget=wiki-space-menu]').click();
await button('New wiki…').click();
await page.locator('#wiki-space input[type=text]').fill('Diary');
await page.locator('#wiki-space input[value=encrypted]').check();
await page.locator('#wiki-space button[type=submit]').click();
await page.waitForURL(/space=e\./);
/** The editor opens as it was used last; a click while it is still being set up is lost, so it is asked until the Markdown is there. */
const openAsMarkdown = async () => {
  const field = page.locator('#wiki-editor textarea'), markdown = page.locator('[data-rt-mode=markdown]').filter({ visible: true }).first();
  await field.or(markdown).filter({ visible: true }).first().waitFor();
  for (let i = 0; i < 20 && !await field.isVisible(); i++) {
    if (await markdown.isVisible()) await markdown.click({ timeout: 5000 }).catch(() => {});
    await page.waitForTimeout(500);
  }
};
const newPage = async (title, parent, text, picture) => {
  await page.locator('.wiki-side').getByRole('button', { name: 'New page' }).first().click();
  await page.locator('#wiki-form input[type=text]').fill(title);
  if (parent) await page.locator('#wiki-form select').first().selectOption({ label: parent });
  await page.locator('#wiki-form button[type=submit]').click();
  const field = page.locator('#wiki-editor textarea');
  await openAsMarkdown();
  await field.fill(text);
  if (picture) {
    await page.locator('#wiki-editor').getByRole('button', { name: 'Insert', exact: true }).filter({ visible: true }).first().click();
    await page.getByRole('menuitem', { name: 'Insert a file' }).click();
    await page.locator('#wiki-file input[type=file]').setInputFiles({ name: 'garden.png', mimeType: 'image/png', buffer: picture });
    await page.waitForFunction(() => /\.sealed\)/.test(document.querySelector('#wiki-editor textarea').value));
  }
  await button('Save').click();
  await page.locator('.wiki-article h2, .wiki-article h1').getByText(title).first().waitFor();
  return new URL(page.url()).searchParams.get('path');
};
const picture = await page.evaluate(() => {
  const c = Object.assign(document.createElement('canvas'), { width: 400, height: 240 }), g = c.getContext('2d');
  g.fillStyle = '#ff00ff'; g.fillRect(0, 0, 400, 240);
  return c.toDataURL('image/png').split(',')[1];
});
await newPage('Garden', '', 'The key is under the third pot.\n\n- [ ] Water the roses\n', Buffer.from(picture, 'base64'));
await newPage('Seeds', 'Garden', 'Poppies, in the blue tin.');
console.log('wiki', new URL(page.url()).searchParams.get('space'));
await page.goto(`${BASE}/en/settings/?tab=encryption`);
console.log('ready');

// ── Writes with the phone in the page that a page "Write with me: <address>" of the user's own wiki names: what the phone's test waits for ──
const written = new Set();
const writeAlong = async () => {
  const { items } = await api('GET', '/wiki-api/admin/api/collections/pages/tree');
  const ask = items.find((n) => n.title.startsWith('Write with me: ') && !written.has(n.id));
  if (!ask) return;
  written.add(ask.id);
  await page.goto(BASE + ask.title.slice('Write with me: '.length));
  const edit = page.getByRole('button', { name: 'Edit', exact: true }), unlock = page.locator('main button', { hasText: /unlock/i }).filter({ visible: true }).first();
  // (the page has a hidden one too, in a dialog)
  await edit.or(unlock).filter({ visible: true }).first().waitFor();
  if (await unlock.isVisible()) await unlock.click();
  await edit.click();
  const field = page.locator('#wiki-editor textarea');
  await openAsMarkdown();
  await page.locator('.wiki-others').waitFor();
  await field.press('Control+End');
  await field.pressSequentially(' and by the web', { delay: 60 });
  await page.waitForFunction(() => document.querySelector('#wiki-editor textarea').value.includes('By the phone'));
  await field.press('Control+End');
  await field.pressSequentially(', which saw it', { delay: 60 });
  console.log('wrote along in', ask.title);
  // (until the phone has saved)
  await page.waitForTimeout(6000);
  await page.goto(`${BASE}/en/settings/?tab=encryption`);
};

// ── The settings page stays open and unlocked, and lets in who asks ──
for (;;) {
  await writeAlong().catch(async (e) => { console.log('writing along:', e.message); await page.screenshot({ path: 'failed.png' }).catch(() => {}); await page.goto(`${BASE}/en/settings/?tab=encryption`).catch(() => {}); });
  const unlock = page.getByRole('button', { name: 'Unlock vault with passkey' });
  if (await unlock.isVisible()) await unlock.click();
  const approve = page.getByText('Compare emoji and approve').first();
  if (await approve.isVisible() && await approve.isEnabled()) { await approve.click(); console.log('approved'); await page.waitForTimeout(2000); }
  await page.waitForTimeout(500);
}
