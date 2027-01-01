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
import { createCipheriv, createHash } from 'node:crypto';
import { Incoming, MAGIC, PIECE, unsealPieces } from './sealed-pieces.ts';
import { Stopped, transfers, watchUploads } from './wiki-upload.ts';
import { create } from './sealed-wiki.ts';
import { wikiFileMax } from './wiki-files.ts';
import { sealedFileUrl } from './wiki.ts';

const text = (s: string) => Uint8Array.from(s, (c) => c.charCodeAt(0));
const PDF = text('%PDF-1.7 a secret contract');
const stored: { address: string; name: string; bytes: Uint8Array }[] = [];
let key = '', generation = 1;
/** An upload in parts, at a server that keeps what it is sent; `trouble` may answer in its place. */
const parts = { name: '', size: 0, sent: [] as Uint8Array[], begun: 0, asked: [] as string[], trouble: null as null | ((what: string, offset: number) => number | 'lost' | void) };
const UPLOADS = '/wiki-api/admin/api/media/uploads';
const offset = () => parts.sent.reduce((n, b) => n + b.length, 0);
const status = (n: number, body: unknown = null) => Object.assign(new Error(String(n)), { status: n, body });
const store = (address: string, name: string, bytes: Uint8Array) => {
  stored.push({ address, name, bytes });
  return { id: 'x', url: `/wiki-api/media/${String(stored.length).padStart(26, '0')}/${name}`, filename: name, mime_type: 'application/octet-stream', alt: '' };
};
class Xhr {
  upload: { onprogress?: (e: object) => void } = {};
  status = 0; responseText = ''; from = 0; gone = false;
  onload?: () => void; onerror?: () => void; onabort?: () => void; onloadend?: () => void;
  open(method: string, url: string) { parts.asked.push(method); expect(url).toBe(`${UPLOADS}/u${parts.begun}?space=S`); }
  setRequestHeader(k: string, v: string) { if (k === 'Upload-Offset') this.from = Number(v); }
  abort() { this.gone = true; this.onabort?.(); this.onloadend?.(); }
  async send(body: Blob) {
    const bytes = new Uint8Array(await body.arrayBuffer());
    if (this.gone) return;
    this.upload.onprogress?.({ lengthComputable: true, loaded: bytes.length / 2, total: bytes.length });
    if (this.gone) return;
    const trouble = parts.trouble?.('PATCH', this.from), arrives = !trouble || trouble === 'lost';
    if (arrives && this.from === offset()) parts.sent.push(bytes);
    else if (arrives) this.status = 409;
    this.status ||= trouble === 'lost' ? 0 : trouble || 200;
    this.responseText = JSON.stringify(this.status === 409 ? { code: 'upload_offset', offset: offset() } : {});
    if (this.status) this.onload?.(); else this.onerror?.();
    this.onloadend?.();
  }
}
const ctx = { request: async (address: string, init: { method?: string; body?: any } = {}) => {
  if (address.startsWith(UPLOADS)) {
    const what = `${init.method}${address.includes('/finish') ? ' finish' : ''}`;
    parts.asked.push(what);
    const trouble = parts.trouble?.(what, offset());
    if (typeof trouble === 'number') throw status(trouble, trouble === 409 ? { code: 'wiki_key_changed' } : null);
    if (what === 'POST') { Object.assign(parts, { name: init.body.filename, size: init.body.size, sent: [] }); return { id: `u${++parts.begun}`, offset: 0 }; }
    if (what === 'GET') return { offset: offset() };
    if (what === 'DELETE') return void (parts.sent = []);
    expect(offset()).toBe(parts.size);
    return store(address, parts.name, new Uint8Array(Buffer.concat(parts.sent)));
  }
  if (address === '/api/wiki/encrypted/keys') return void (key = init.body.keys[0].key);
  if (address === '/api/wiki/encrypted') return init.method ? { space: 'S', name: 'P', key: null } : [{ space: 'S', name: 'P', role: 'owner', key, generation, key_generation: generation }];
  const file = (init.body as FormData).get('file') as File;
  return store(address, file.name, new Uint8Array(await file.arrayBuffer()));
} } as unknown as CallContext;

beforeEach(async () => {
  stored.length = 0;
  Object.assign(parts, { sent: [], begun: 0, asked: [], trouble: null });
  vi.stubGlobal('XMLHttpRequest', Xhr);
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
  expect([file.name, file.type, await file.data.text()]).toEqual(['Müller contract.pdf', 'application/pdf', '%PDF-1.7 a secret contract']);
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
  await expect(upload(large(PDF, (1 << 30) + 1), 'e.S', ctx)).rejects.toThrow(m.wiki_fileTooLarge({ size: '1 GB' }));
  await expect(upload(large(PDF, (50 << 20) + 1), 'e.S', ctx, undefined, wikiFileMax(50))).rejects.toThrow(m.wiki_fileTooLarge({ size: '50 MB' }));
  await expect(upload(large(text('GIF89a'), (20 << 20) + 1), 'e.S', ctx)).rejects.toThrow(m.wiki_imageTooLarge({ size: '20 MB' }));
  expect(stored).toHaveLength(0);
  const photo = await upload(new File([text('\xff\xd8\xff <x exif:GPSLatitude="52,31.2N"/>')], 'a.jpg'), 'e.S', ctx);
  expect(await (await open(photo.url, 'e.S')).data.text()).not.toContain('52,31');
  const page = await upload(new File(['<script>'], 'a.html', { type: 'text/html' }), 'e.S', ctx);
  expect(page.mime_type).toBe('application/octet-stream');
  expect(await open(page.url, 'e.S')).toMatchObject({ name: 'a.html', type: 'application/octet-stream' });
  expect(['GIF89a', 'RIFF1234WEBP', '\0\0\0\x20ftypavif', '\0\0\0\x20ftypheic', 'BM'].map((s) => fileType(text(s)))).toEqual(['image/gif', 'image/webp', 'image/avif', null, null]);
});

test('a large file goes in pieces, and opens only whole, in order and as the file it is', async () => {
  const bytes = new Uint8Array(21 * 1024 * 1024 + 5).map((_, i) => (i >> 12) * 31 + i);
  const made = await upload(new File([bytes], 'Holiday film.mp4'), 'e.S', ctx);
  const { bytes: sent } = stored[0]!;
  expect(sent.subarray(0, 8)).toEqual(MAGIC);
  const from = 12 + new DataView(sent.buffer).getUint32(8);
  expect(sent.length).toBe(from + bytes.length + 6 * 16);
  expect(new TextDecoder('latin1').decode(sent.subarray(0, from))).not.toContain('Holiday');
  const seen: string[] = [], stop = watchUploads(() => transfers(true).forEach((t) => seen.push(t.name)));
  const file = await open(made.url, 'e.S');
  stop();
  expect(seen).toContain('Holiday film.mp4');
  expect([file.name, file.type, file.data.size]).toEqual(['Holiday film.mp4', 'application/octet-stream', bytes.length]);
  expect(Buffer.compare(Buffer.from(await file.data.arrayBuffer()), bytes)).toBe(0);

  const one = PIECE + 16, whole = stored[0]!.bytes;
  const swapped = whole.slice();
  swapped.set(whole.subarray(from + one, from + 2 * one), from);
  swapped.set(whole.subarray(from, from + one), from + one);
  for (const other of [swapped, whole.slice(0, from + 5 * one), whole.slice(0, -1), new Uint8Array([...MAGIC]), Uint8Array.from({ length: whole.length + 1 }, (_, i) => whole[i] ?? 0)]) {
    stored[0]!.bytes = other;
    await expect(open(made.url, 'e.S')).rejects.toThrow();
  }
  // (the server hands it out under another file's address)
  const small = await upload(new File([PDF], 'b.pdf'), 'e.S', ctx);
  stored[1]!.bytes = whole;
  await expect(open(small.url, 'e.S')).rejects.toThrow();
});

test('the pieces are what the app makes and reads', async () => {
  const plain = Uint8Array.from({ length: 2 * PIECE + 10 }, (_, i) => i % 251), raw = Uint8Array.from({ length: 32 }, (_, i) => i), hash = createHash('sha256'), all: Uint8Array[] = [];
  for (let n = 0; n * PIECE < plain.length; n++) {
    const iv = Buffer.alloc(12);
    iv.writeUInt32BE(n, 8);
    const c = createCipheriv('aes-256-gcm', raw, iv);
    all.push(c.update(plain.subarray(n * PIECE, (n + 1) * PIECE)), c.final(), c.getAuthTag());
  }
  all.forEach((b) => hash.update(b));
  // (the same in SealedPiecesTest.kt)
  expect(hash.digest('hex')).toBe('b1f639019b42110defab3b36230f4097048ed530636e0864afde06033b4861e0');
  const opened = await unsealPieces(new Incoming(new Response(new Blob(all as BlobPart[])).body!), raw, plain.length, () => {});
  expect(Buffer.compare(Buffer.from(await new Blob(opened).arrayBuffer()), Buffer.from(plain))).toBe(0);
});

const film = new File([new Uint8Array(21 * 1024 * 1024).map((_, i) => i >> 10)], 'film.mp4');
const opens = async (url: string) => Buffer.compare(Buffer.from(await (await open(url, 'e.S')).data.arrayBuffer()), Buffer.from(await film.arrayBuffer()));

test('a large file is sent piece by piece, and its bar fills once', async () => {
  const shares: number[] = [], stop = watchUploads(() => transfers(false).forEach((t) => shares.push(t.share)));
  const { url } = await upload(film, 'e.S', ctx);
  stop();
  expect(parts.asked).toEqual(['POST', ...Array(6).fill('PATCH'), 'POST finish']);
  expect(Math.max(...parts.sent.map((b) => b.length))).toBeLessThan(PIECE + 64 * 1024);
  expect(shares).toEqual([...shares].sort((a, b) => a - b));
  expect([shares[0], shares.at(-1)]).toEqual([0, 1]);
  expect(stored[0]!.address).toBe(`${UPLOADS}/u1/finish?space=S`);
  expect(await opens(url)).toBe(0);
});

test('a broken connection costs at most the piece under way', async () => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
  // the third piece does not arrive at first; the fourth does, but its answer is lost, and the next question too
  let n = 0;
  parts.trouble = (what) => {
    if (what === 'PATCH') { n++; return n === 3 ? 502 : n === 5 ? 'lost' : undefined; }
    if (what === 'GET' && n === 5 && parts.asked.filter((a) => a === 'GET').length === 2) return 503;
  };
  const made = upload(film, 'e.S', ctx);
  let over = false;
  void made.finally(() => { over = true; });
  while (!over) { await vi.advanceTimersByTimeAsync(1000); await new Promise((r) => setImmediate(r)); }
  vi.useRealTimers();
  expect(parts.asked.filter((a) => a === 'PATCH')).toHaveLength(7);
  expect(parts.begun).toBe(1);
  expect(await opens((await made).url)).toBe(0);
});

test('a server that knows nothing of the upload any more, or a new key of the wiki, has it begin again with another key', async () => {
  for (const [what, code] of [['PATCH', 404], ['POST finish', 409]] as const) {
    let once = true;
    const heads: string[] = [];
    parts.begun = 0;
    parts.trouble = (asked, at) => {
      if (asked === 'PATCH' && at && offset() === at && parts.sent.length === 1) heads.push(Buffer.from(parts.sent[0]!.slice(-64)).toString('hex'));
      if (asked === what && offset() > PIECE && once) { once = false; if (code === 409) generation++; return code; }
    };
    const { url } = await upload(film, 'e.S', ctx);
    expect(parts.begun).toBe(2);
    expect(new Set(heads).size).toBe(2);
    expect(await opens(url)).toBe(0);
  }
});

test('a large file under way can be stopped, and what has come of it is deleted', async () => {
  const stop = watchUploads(() => { if (transfers(false)[0]?.share) transfers(false)[0]!.stop(); });
  await expect(upload(film, 'e.S', ctx)).rejects.toThrow(Stopped);
  stop();
  expect(parts.asked).toEqual(['POST', 'PATCH', 'DELETE']);
  expect(stored).toHaveLength(0);
});

test('a file is saved under a name that says what it is, whatever its writer called it', () => {
  const named = (name: string, type = 'application/pdf') => savedName({ name, type });
  expect(['Müller contract.pdf', 'A.PDF', 'invoice.exe', 'invoice.pdf.html', 'x\u202efdp.exe', ''].map((n) => named(n)))
    .toEqual(['Müller contract.pdf', 'A.PDF', 'invoice.exe.pdf', 'invoice.pdf.html.pdf', 'xfdp.exe.pdf', 'file.pdf']);
  expect([named('a.jpeg', 'image/jpeg'), named('a.svg', 'image/png')]).toEqual(['a.jpeg', 'a.svg.png']);
  expect([named('b.zip', 'application/octet-stream'), named('\u202e', 'application/octet-stream')]).toEqual(['b.zip', 'file']);
});
