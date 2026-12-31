// @vitest-environment node
// Files of an encrypted wiki against a stand-in for hazel-cms that keeps the bytes it is sent.
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import * as openpgp from 'openpgp';
import type { CallContext } from '@tiaforge-ui/sinter';
import { m } from '@tiaforge-ui/sinter/messages';
import { generateVaultKey } from './pgp/vault.ts';
import { lock, openVault } from './pgp/session.ts';
import { fileType } from './file-type.ts';
import { open, savedName, upload } from './sealed-files.ts';
import { create } from './sealed-wiki.ts';
import { sealedFileUrl } from './wiki.ts';

const text = (s: string) => Uint8Array.from(s, (c) => c.charCodeAt(0));
const PDF = text('%PDF-1.7 a secret contract');
const stored: { address: string; name: string; bytes: Uint8Array }[] = [];
let key = '';
const ctx = { request: async (address: string, init: { method?: string; body?: any } = {}) => {
  if (address === '/api/wiki/encrypted/keys') return void (key = init.body.keys[0].key);
  if (address === '/api/wiki/encrypted') return init.method ? { space: 'S', name: 'P', key: null } : [{ space: 'S', name: 'P', role: 'owner', key }];
  const file = (init.body as FormData).get('file') as File;
  stored.push({ address, name: file.name, bytes: new Uint8Array(await file.arrayBuffer()) });
  return { id: 'x', url: `/wiki-api/media/${String(stored.length).padStart(26, '0')}/${file.name}`, filename: file.name, mime_type: 'application/octet-stream', alt: '' };
} } as unknown as CallContext;

beforeEach(async () => {
  stored.length = 0;
  const mine = (await openpgp.generateKey({ userIDs: [{ email: 'me@work.example' }], format: 'object' })).privateKey;
  openVault((await generateVaultKey()).key, new Map([['k', mine]]));
  await create('P', ctx);
  vi.stubGlobal('fetch', async (url: string) => {
    const found = stored[Number(sealedFileUrl(url)!.id) - 1];
    return new Response(found?.bytes as BodyInit, { status: found ? 200 : 404 });
  });
});
afterEach(() => {
  lock();
  vi.unstubAllGlobals();
});

test('a file is uploaded as ciphertext under a random name, and opens again', async () => {
  const made = await upload(new File([PDF], 'Müller contract.pdf'), 'e.S', ctx);
  expect(made).toMatchObject({ filename: 'Müller contract.pdf', mime_type: 'application/pdf' });
  const [sent] = stored;
  expect(sent!.address).toBe('/wiki-api/admin/api/media?opaque=true&space=S');
  expect(sent!.name).toMatch(/^[0-9a-f]{32}\.sealed$/);
  expect(new TextDecoder('latin1').decode(sent!.bytes)).not.toMatch(/PDF|secret|contract/);
  const file = await open(made.url, 'e.S');
  expect([file.name, file.type, new TextDecoder().decode(file.bytes)]).toEqual(['Müller contract.pdf', 'application/pdf', '%PDF-1.7 a secret contract']);
});

test('one file handed out for another does not open', async () => {
  const [a, b] = [await upload(new File([PDF], 'a.pdf'), 'e.S', ctx), await upload(new File([PDF], 'b.pdf'), 'e.S', ctx)];
  stored[0]!.bytes = stored[1]!.bytes;
  await expect(open(a.url, 'e.S')).rejects.toThrow();
  expect((await open(b.url, 'e.S')).name).toBe('b.pdf');
});

test('locked, an opened file is not kept', async () => {
  const { url } = await upload(new File([PDF], 'a.pdf'), 'e.S', ctx);
  await open(url, 'e.S');
  lock();
  await expect(open(url, 'e.S')).rejects.toThrow();
});

test('any file goes in, a photo without its place; one too large is refused before it is read', async () => {
  const large = (type: Uint8Array, size: number) => new Proxy(new File([type], 'a'), { get: (f, k) => (k === 'size' ? size : typeof f[k as 'name'] === 'function' ? (f[k as 'arrayBuffer'] as () => unknown).bind(f) : f[k as 'name']) });
  await expect(upload(large(PDF, (100 << 20) + 1), 'e.S', ctx)).rejects.toThrow(m.wiki_fileTooLarge({ size: '100 MB' }));
  await expect(upload(large(text('GIF89a'), (20 << 20) + 1), 'e.S', ctx)).rejects.toThrow(m.wiki_imageTooLarge({ size: '20 MB' }));
  expect(stored).toHaveLength(0);
  const photo = await upload(new File([text('\xff\xd8\xff <x exif:GPSLatitude="52,31.2N"/>')], 'a.jpg'), 'e.S', ctx);
  expect(new TextDecoder('latin1').decode((await open(photo.url, 'e.S')).bytes)).not.toContain('52,31');
  const page = await upload(new File(['<script>'], 'a.html', { type: 'text/html' }), 'e.S', ctx);
  expect(page.mime_type).toBe('application/octet-stream');
  expect(await open(page.url, 'e.S')).toMatchObject({ name: 'a.html', type: 'application/octet-stream' });
  expect(['GIF89a', 'RIFF1234WEBP', '\0\0\0\x20ftypavif', '\0\0\0\x20ftypheic', 'BM'].map((s) => fileType(text(s)))).toEqual(['image/gif', 'image/webp', 'image/avif', null, null]);
});

test('a file is saved under a name that says what it is, whatever its writer called it', () => {
  const named = (name: string, type = 'application/pdf') => savedName({ name, type });
  expect(['Müller contract.pdf', 'A.PDF', 'invoice.exe', 'invoice.pdf.html', 'x\u202efdp.exe', ''].map((n) => named(n)))
    .toEqual(['Müller contract.pdf', 'A.PDF', 'invoice.exe.pdf', 'invoice.pdf.html.pdf', 'xfdp.exe.pdf', 'file.pdf']);
  expect([named('a.jpeg', 'image/jpeg'), named('a.svg', 'image/png')]).toEqual(['a.jpeg', 'a.svg.png']);
  expect([named('b.zip', 'application/octet-stream'), named('\u202e', 'application/octet-stream')]).toEqual(['b.zip', 'file']);
});
