// Large files of an encrypted wiki, encrypted and decrypted piece by piece: a file is `MAGIC`, the length of its head (4
// bytes), its head (sealPiecesHead: name, size and the key of the pieces) and its pieces, AES-256-GCM each. A piece's nonce
// is its number: the key is this one upload's. The number and the size in the head tell when pieces are swapped, missing or
// too many. The Android app has the same in core/…/SealedPieces.kt: change both.
import { randomBytes } from './pgp/kek.ts';

export const PIECE = 4 * 1024 * 1024;
const TAG = 16;
export const MAGIC = new TextEncoder().encode('caleywf2');
/** Longer is no head this writes (a file's name has at most a few hundred letters). */
const HEAD_MAX = 1024 * 1024;

const importKey = (raw: Uint8Array, use: KeyUsage) => crypto.subtle.importKey('raw', raw as BufferSource, 'AES-GCM', false, [use]);
function numbered(n: number): AesGcmParams {
  const iv = new Uint8Array(12);
  new DataView(iv.buffer).setUint32(8, n);
  return { name: 'AES-GCM', iv, tagLength: TAG * 8 };
}

/** The pieces of `file` and their key. `done`: how much is, 0 to 1; what it throws ends it. */
export async function sealPieces(file: Blob, done: (share: number) => void): Promise<{ key: Uint8Array; pieces: Blob[] }> {
  const raw = randomBytes(32), key = await importKey(raw, 'encrypt'), pieces: Blob[] = [];
  for (let at = 0; at < file.size; at += PIECE) {
    const plain = await file.slice(at, at + PIECE).arrayBuffer();
    // (a blob: the browser keeps it outside the page's memory, on the disk when there are many)
    pieces.push(new Blob([await crypto.subtle.encrypt(numbered(at / PIECE), key, plain)]));
    done(Math.min(1, (at + PIECE) / file.size));
  }
  return { key: raw, pieces };
}

/** What stands before the pieces. */
export function beforePieces(head: Uint8Array): Uint8Array {
  const all = new Uint8Array(MAGIC.length + 4 + head.length);
  all.set(MAGIC);
  new DataView(all.buffer).setUint32(MAGIC.length, head.length);
  all.set(head, MAGIC.length + 4);
  return all;
}

/** Bytes as they come, taken in the lengths that are wanted. */
export class Incoming {
  #from: ReadableStreamDefaultReader<Uint8Array>;
  #left: Uint8Array = new Uint8Array(0);

  constructor(body: ReadableStream<Uint8Array>) { this.#from = body.getReader(); }

  /** The next `n` bytes, fewer only at the end. */
  async take(n: number): Promise<Uint8Array> {
    const all = new Uint8Array(n);
    let have = 0;
    while (have < n) {
      if (!this.#left.length) {
        const { done, value } = await this.#from.read();
        if (done) return all.slice(0, have);
        this.#left = value;
      }
      const part = this.#left.subarray(0, n - have);
      all.set(part, have);
      have += part.length;
      this.#left = this.#left.subarray(part.length);
    }
    return all;
  }

  /** All that is left, after `before`. */
  async rest(before: Uint8Array): Promise<Uint8Array> {
    const parts = [before, this.#left];
    for (let next = await this.#from.read(); !next.done; next = await this.#from.read()) parts.push(next.value);
    return new Uint8Array(await new Blob(parts as BlobPart[]).arrayBuffer());
  }

  stop(): void { void this.#from.cancel().catch(() => {}); }
}

/** The head of a file in pieces, still encrypted; else (one encrypted whole) null, and the bytes taken to see that. */
export async function headOf(from: Incoming): Promise<{ head: Uint8Array | null; taken: Uint8Array }> {
  const taken = await from.take(MAGIC.length + 4);
  if (taken.length < MAGIC.length + 4 || MAGIC.some((b, i) => taken[i] !== b)) return { head: null, taken };
  const length = new DataView(taken.buffer).getUint32(MAGIC.length);
  if (length > HEAD_MAX) throw new Error('not the head of a file');
  return { head: await from.take(length), taken };
}

/** The file whose pieces come next; throws when they are not all of them, in their order, unchanged. */
export async function unsealPieces(from: Incoming, raw: Uint8Array, size: number, done: (share: number) => void): Promise<Blob[]> {
  const key = await importKey(raw, 'decrypt'), pieces: Blob[] = [];
  for (let at = 0; at < size; at += PIECE) {
    const length = Math.min(PIECE, size - at), sealed = await from.take(length + TAG);
    if (sealed.length !== length + TAG) throw new Error('a part of the file is missing');
    pieces.push(new Blob([await crypto.subtle.decrypt(numbered(at / PIECE), key, sealed as BufferSource)]));
    done(Math.min(1, (at + PIECE) / size));
  }
  if ((await from.take(1)).length) throw new Error('more than the file');
  return pieces;
}
