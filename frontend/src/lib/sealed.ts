// What an encrypted wiki's pages are encrypted with (backend/src/wiki/sealed.rs has the server's side): a random
// AES-256-GCM key per wiki, which only its members' browsers see (a new one each time somebody is taken out: what is
// written from then on takes the newest, the earlier ones open what is older). A page is two ciphertexts, its head (title and status) and its
// text; a file is one more. Each is bound to the wiki, the page (a file: its own name) and which of these it is, so the server cannot pass one off as another; it
// could still show an earlier version of the same one.
//
// A page is known by a random id made here (`slug`: hazel-cms calls it that), in links (`entry:<slug>`), the wiki page's
// URL and the list of pages alike: nothing the server or an address shows says what a page is about.
import { b64uDecode, b64uEncode, randomBytes } from './pgp/kek.ts';

/** A page's title and status. */
export interface SealedHead {
  title: string;
  stage: string | null;
}

export type SealedField = 'head' | 'body';

/** A file and what the server is not told of it. */
export interface SealedFile {
  name: string;
  bytes: Uint8Array;
}

const VERSION = '1.';
const NONCE = 12;
const KEY_BYTES = 32;

/** A new wiki's key. */
export const newWikiKey = (): Uint8Array => randomBytes(KEY_BYTES);

/** A new page's id; a new file's name. */
export const newSlug = (): string => [...randomBytes(16)].map((b) => b.toString(16).padStart(2, '0')).join('');

/** A wiki's keys, the newest first. */
export type WikiKeys = readonly CryptoKey[];

export async function importWikiKey(...raws: Uint8Array[]): Promise<WikiKeys> {
  if (!raws.length || raws.some((raw) => raw.length !== KEY_BYTES)) throw new Error('not a wiki key');
  return Promise.all(raws.map((raw) => crypto.subtle.importKey('raw', raw as BufferSource, { name: 'AES-GCM' }, false, ['encrypt', 'decrypt'])));
}

const utf8 = (text: string) => new TextEncoder().encode(text);
const bound = (space: string, slug: string, field: SealedField | 'file' | 'pieces') => utf8(JSON.stringify(['caley-wiki', VERSION, space, slug, field]));

/** A nonce and the ciphertext. */
async function encrypt([key]: WikiKeys, data: Uint8Array, plain: Uint8Array): Promise<Uint8Array> {
  const iv = randomBytes(NONCE);
  const cipher = new Uint8Array(await crypto.subtle.encrypt({ name: 'AES-GCM', iv: iv as BufferSource, additionalData: data as BufferSource }, key!, plain as BufferSource));
  const all = new Uint8Array(NONCE + cipher.length);
  all.set(iv);
  all.set(cipher, NONCE);
  return all;
}

async function decrypt(keys: WikiKeys, data: Uint8Array, all: Uint8Array): Promise<Uint8Array> {
  const algorithm = { name: 'AES-GCM', iv: all.subarray(0, NONCE) as BufferSource, additionalData: data as BufferSource };
  let failed: unknown;
  for (const key of keys) {
    try {
      return new Uint8Array(await crypto.subtle.decrypt(algorithm, key, all.subarray(NONCE) as BufferSource));
    } catch (e) {
      failed = e;
    }
  }
  throw failed;
}

/** `text` as the ciphertext of a page's `field`. */
export async function seal(key: WikiKeys, space: string, slug: string, field: SealedField, text: string): Promise<string> {
  return VERSION + b64uEncode(await encrypt(key, bound(space, slug, field), utf8(text)));
}

/** What `seal` was given; throws when the ciphertext is not that field of that page, or was changed. */
export async function unseal(key: WikiKeys, space: string, slug: string, field: SealedField, sealed: string): Promise<string> {
  if (!sealed.startsWith(VERSION)) throw new Error('unknown version of an encrypted page');
  return new TextDecoder().decode(await decrypt(key, bound(space, slug, field), b64uDecode(sealed.slice(VERSION.length))));
}

/** A file as what is uploaded under the random name `slug` (`newSlug`): the name it had is inside, before its bytes. */
export async function sealFile(key: WikiKeys, space: string, slug: string, file: SealedFile): Promise<Uint8Array> {
  const name = utf8(file.name), plain = new Uint8Array(4 + name.length + file.bytes.length);
  new DataView(plain.buffer).setUint32(0, name.length);
  plain.set(name, 4);
  plain.set(file.bytes, 4 + name.length);
  return encrypt(key, bound(space, slug, 'file'), plain);
}

/** The file `sealFile` was given; throws when it is another one, or was changed. */
export async function unsealFile(key: WikiKeys, space: string, slug: string, sealed: Uint8Array): Promise<SealedFile> {
  const plain = await decrypt(key, bound(space, slug, 'file'), sealed);
  const from = 4 + new DataView(plain.buffer).getUint32(0);
  return { name: new TextDecoder().decode(plain.subarray(4, from)), bytes: plain.subarray(from) };
}

// A large file is encrypted in pieces, so that none of it need be in memory whole (src/lib/sealed-pieces.ts, and
// SealedPieces.kt in the app). Its pieces have a key of their own, new for each upload, which stands in its head with its
// name and size; the head is encrypted with the wiki's key as the rest is.

/** What the head of a file in pieces says. */
export interface PiecesHead { name: string; size: number; key: Uint8Array }

export async function sealPiecesHead(keys: WikiKeys, space: string, slug: string, head: PiecesHead): Promise<Uint8Array> {
  return encrypt(keys, bound(space, slug, 'pieces'), padded(utf8(JSON.stringify({ ...head, key: b64uEncode(head.key) }))));
}

/** The head `sealPiecesHead` was given; throws when it is another file's, or was changed. */
export async function unsealPiecesHead(keys: WikiKeys, space: string, slug: string, sealed: Uint8Array): Promise<PiecesHead> {
  const head = JSON.parse(new TextDecoder().decode(unpadded(await decrypt(keys, bound(space, slug, 'pieces'), sealed)))) as { name: unknown; size: unknown; key: unknown };
  const size = Number(head.size), key = b64uDecode(String(head.key));
  if (!Number.isSafeInteger(size) || size <= 0 || key.length !== KEY_BYTES) throw new Error('not the head of a file');
  return { name: String(head.name), size, key };
}

/** What goes to the others while a page is edited together (src/lib/sealed-live.ts), at the sizes `padded` gives: `doc` names
 *  the shared text, as the server does. */
export const sealLive = (key: WikiKeys, space: string, slug: string, doc: string, plain: Uint8Array): Promise<Uint8Array> =>
  encrypt(key, boundLive(space, slug, doc), padded(plain));

/** What `sealLive` was given; throws when it is of another page or text, or was changed. */
export async function unsealLive(key: WikiKeys, space: string, slug: string, doc: string, sealed: Uint8Array): Promise<Uint8Array> {
  return unpadded(await decrypt(key, boundLive(space, slug, doc), sealed));
}

const boundLive = (space: string, slug: string, doc: string) => utf8(JSON.stringify(['caley-wiki', VERSION, space, slug, 'live', doc]));

/** With its length before it, filled up to 512 bytes or a doubling of that: a letter, a word and a moved cursor are alike. */
function padded(plain: Uint8Array): Uint8Array {
  let size = 512;
  while (size < plain.length + 4) size *= 2;
  const all = new Uint8Array(size);
  new DataView(all.buffer).setUint32(0, plain.length);
  all.set(plain, 4);
  return all;
}

const unpadded = (all: Uint8Array) => all.subarray(4, 4 + new DataView(all.buffer, all.byteOffset).getUint32(0));

export const sealHead = (key: WikiKeys, space: string, slug: string, head: SealedHead): Promise<string> =>
  seal(key, space, slug, 'head', JSON.stringify(head.stage ? head : { title: head.title }));

export async function unsealHead(key: WikiKeys, space: string, slug: string, sealed: string): Promise<SealedHead> {
  const head = JSON.parse(await unseal(key, space, slug, 'head', sealed)) as Partial<SealedHead>;
  return { title: String(head.title ?? ''), stage: head.stage ? String(head.stage) : null };
}

/** The words of a search. */
export const searchWords = (q: string): string[] => q.toLocaleLowerCase().split(/\s+/).filter(Boolean);

/** Where `words` stand in `text`, as a search result shows it: a piece of the text around the first of them, in parts. */
export function snippet(text: string, words: readonly string[]): { text: string; hit: boolean }[] {
  const AROUND = 60, LENGTH = 180;
  const line = text.replace(/\s+/g, ' ').trim(), low = line.toLocaleLowerCase();
  // (lower case can be longer than the text, as `İ` is: the places would not fit)
  const places = low.length === line.length ? words.map((w) => low.indexOf(w)).filter((i) => i >= 0) : [];
  if (!places.length) return line ? [{ text: line.slice(0, LENGTH) + (line.length > LENGTH ? '…' : ''), hit: false }] : [];
  const first = Math.min(...places);
  const from = first > AROUND ? Math.max(0, line.lastIndexOf(' ', first - AROUND) + 1) : 0;
  const to = Math.min(line.length, from + LENGTH);
  const parts: { text: string; hit: boolean }[] = from ? [{ text: '…', hit: false }] : [];
  for (let at = from; at < to; ) {
    const next = words.map((w) => ({ at: low.indexOf(w, at), length: w.length })).filter((n) => n.at >= 0 && n.at < to)
      .sort((a, b) => a.at - b.at || b.length - a.length)[0];
    if (!next) {
      parts.push({ text: line.slice(at, to), hit: false });
      break;
    }
    if (next.at > at) parts.push({ text: line.slice(at, next.at), hit: false });
    parts.push({ text: line.slice(next.at, next.at + next.length), hit: true });
    at = next.at + next.length;
  }
  return to < line.length ? [...parts, { text: '…', hit: false }] : parts;
}
