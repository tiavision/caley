// What an encrypted wiki's pages are encrypted with (backend/src/wiki/sealed.rs has the server's side): a random
// AES-256-GCM key per wiki, which only the browser sees. A page is two ciphertexts, its head (title and status) and its
// text. Each is bound to the wiki, the page and which of the two it is, so the server cannot pass one off as another; it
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

const VERSION = '1.';
const NONCE = 12;
const KEY_BYTES = 32;

/** A new wiki's key. */
export const newWikiKey = (): Uint8Array => randomBytes(KEY_BYTES);

/** A new page's id. */
export const newSlug = (): string => [...randomBytes(16)].map((b) => b.toString(16).padStart(2, '0')).join('');

export async function importWikiKey(raw: Uint8Array): Promise<CryptoKey> {
  if (raw.length !== KEY_BYTES) throw new Error('not a wiki key');
  return crypto.subtle.importKey('raw', raw as BufferSource, { name: 'AES-GCM' }, false, ['encrypt', 'decrypt']);
}

const utf8 = (text: string) => new TextEncoder().encode(text);
const bound = (space: string, slug: string, field: SealedField) => utf8(JSON.stringify(['caley-wiki', VERSION, space, slug, field]));

/** `text` as the ciphertext of a page's `field`. */
export async function seal(key: CryptoKey, space: string, slug: string, field: SealedField, text: string): Promise<string> {
  const iv = randomBytes(NONCE);
  const algorithm = { name: 'AES-GCM', iv: iv as BufferSource, additionalData: bound(space, slug, field) };
  const cipher = new Uint8Array(await crypto.subtle.encrypt(algorithm, key, utf8(text)));
  const all = new Uint8Array(NONCE + cipher.length);
  all.set(iv);
  all.set(cipher, NONCE);
  return VERSION + b64uEncode(all);
}

/** What `seal` was given; throws when the ciphertext is not that field of that page, or was changed. */
export async function unseal(key: CryptoKey, space: string, slug: string, field: SealedField, sealed: string): Promise<string> {
  if (!sealed.startsWith(VERSION)) throw new Error('unknown version of an encrypted page');
  const all = b64uDecode(sealed.slice(VERSION.length));
  const algorithm = { name: 'AES-GCM', iv: all.slice(0, NONCE) as BufferSource, additionalData: bound(space, slug, field) };
  return new TextDecoder().decode(await crypto.subtle.decrypt(algorithm, key, all.slice(NONCE) as BufferSource));
}

export const sealHead = (key: CryptoKey, space: string, slug: string, head: SealedHead): Promise<string> =>
  seal(key, space, slug, 'head', JSON.stringify(head.stage ? head : { title: head.title }));

export async function unsealHead(key: CryptoKey, space: string, slug: string, sealed: string): Promise<SealedHead> {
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
