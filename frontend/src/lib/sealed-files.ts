// The files of an encrypted wiki: encrypted here before they are uploaded, decrypted here to be shown or saved
// (<wiki-files>). hazel-cms stores them without looking into them (`?opaque=true`), under a random name; the name a file had
// is inside. One larger than an image may be is encrypted in pieces (sealed-pieces.ts). The server sees how large each is and which pages use it (it deletes files that none does).
import type { CallContext } from '@tiaforge-ui/sinter';
import type { WikiFile } from '../sinter.types.ts';
import { apiFetch, request } from './api.ts';
import { fileType } from './file-type.ts';
import { withoutLocation } from './photo-location.ts';
import { onLock } from './pgp/session.ts';
import { beforePieces, headOf, Incoming, sealPieces, unsealPieces } from './sealed-pieces.ts';
import { headers, id, withKeys } from './sealed-wiki.ts';
import { newSlug, sealFile, sealPiecesHead, unsealFile, unsealPiecesHead } from './sealed.ts';
import { WIKI_FILE_MAX, WIKI_SHOWN_MAX, wikiTooLarge } from './wiki-files.ts';
import { send, transferring, type Send } from './wiki-upload.ts';
import { sealedFileUrl, wikiUploadError } from './wiki.ts';

const OTHER = 'application/octet-stream';
/** How many decrypted files are kept while the vault is open. */
const KEPT = 20;

/** A file as it is shown or saved: its type is read from its bytes, `application/octet-stream` for all but images and PDFs. */
export interface OpenedFile { name: string; type: string; data: Blob }

const opened = new Map<string, Promise<OpenedFile>>();
onLock(() => opened.clear());

const refused = (status: number) => new Error(wikiUploadError(status));

/** Encrypts a file and uploads it; one that is too large is an error that says so. */
export async function upload(file: File, space: string, ctx: CallContext, by: Send = send): Promise<WikiFile> {
  if (file.size > WIKI_FILE_MAX) throw wikiTooLarge(WIKI_FILE_MAX);
  const type = await typeOf(file), large = file.size > WIKI_SHOWN_MAX, image = type.startsWith('image/');
  if (large && image) throw wikiTooLarge(WIKI_SHOWN_MAX, true);
  const slug = newSlug(), query = new URLSearchParams({ opaque: 'true', space: id(space) }).toString();
  // (a new key of the wiki's changes only the head)
  const pieces = large ? await transferring(file.name, false, (moved) => sealPieces(file, moved)) : null;
  const bytes = pieces ? null : new Uint8Array(await file.arrayBuffer());
  const made = await withKeys(space, ctx, async (ring) => {
    const sealed = pieces
      ? [beforePieces(await sealPiecesHead(ring.keys, id(space), slug, { name: file.name, size: file.size, key: pieces.key })), ...pieces.pieces]
      : [await sealFile(ring.keys, id(space), slug, { name: file.name, bytes: image ? withoutLocation(bytes!) : bytes! })];
    return by(new Blob(sealed as BlobPart[]), `${slug}.sealed`, `?${query}`, headers(undefined, ring), ctx, file.name);
  });
  return { ...made, filename: file.name, mime_type: type };
}

const typeOf = async (data: Blob) => fileType(new Uint8Array(await data.slice(0, 32).arrayBuffer())) ?? OTHER;

/** The file at `url` (sealedFileUrl), decrypted; throws when it is not there, or another one. */
export function open(url: string, space: string): Promise<OpenedFile> {
  const name = `${space} ${url}`, known = opened.get(name);
  if (known) return known;
  const opening = (async () => {
    const slug = sealedFileUrl(url)?.name;
    if (!slug) throw new Error('not a file of an encrypted wiki');
    const res = await apiFetch(url);
    if (!res.ok) throw refused(res.status);
    const from = new Incoming(res.body!), forget = onLock(() => from.stop());
    try {
      const { head, taken } = await headOf(from);
      let name: string, data: Blob;
      if (head) {
        const file = await withKeys(space, { request }, ({ keys }) => unsealPiecesHead(keys, id(space), slug, head));
        name = file.name;
        data = new Blob(await transferring(name, true, (moved) => unsealPieces(from, file.key, file.size, moved), () => from.stop()));
      } else {
        const sealed = await from.rest(taken);
        const file = await withKeys(space, { request }, ({ keys }) => unsealFile(keys, id(space), slug, sealed));
        name = file.name;
        data = new Blob([file.bytes as BlobPart]);
      }
      // (whoever may write in the wiki made it, by whatever program)
      const type = await typeOf(data);
      return { name, type, data: data.slice(0, data.size, type) };
    } finally {
      from.stop();
      forget();
    }
  })();
  opened.set(name, opening);
  // (tried again the next time)
  opening.catch(() => opened.delete(name));
  // (a large one is not kept in memory)
  void opening.then((f) => { if (f.data.size > WIKI_SHOWN_MAX) opened.delete(name); }, () => {});
  if (opened.size > KEPT) opened.delete(opened.keys().next().value!);
  return opening;
}

/** An image as a `data:` URL (the CSP takes no `blob:` image). */
export function imageUrl(file: OpenedFile): Promise<string> {
  if (!file.type.startsWith('image/')) return Promise.reject(refused(415));
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result as string);
    reader.onerror = () => reject(reader.error ?? new Error('unreadable'));
    reader.readAsDataURL(file.data);
  });
}

const ENDINGS: Record<string, string[]> = {
  'image/png': ['png'], 'image/jpeg': ['jpg', 'jpeg', 'jpe', 'jfif'], 'image/gif': ['gif'], 'image/webp': ['webp'], 'image/avif': ['avif'], 'application/pdf': ['pdf'],
};

/** The name to save a file under: its own, which whoever wrote in the wiki chose, but ending as what it is. A program or a
 *  web page can begin like a PDF, and the device goes by the ending. A file of another kind keeps its name: it is what it says. */
export function savedName({ name, type }: Pick<OpenedFile, 'name' | 'type'>): string {
  const own = name.replace(/[\p{Cc}\p{Cf}]/gu, '').trim(), endings = ENDINGS[type];
  if (!endings) return own || 'file';
  return endings.some((e) => own.toLowerCase().endsWith(`.${e}`)) ? own : `${own || 'file'}.${endings[0]}`;
}

/** Saves the file on the device (savedName). */
export function save(file: OpenedFile): void {
  const url = URL.createObjectURL(file.data);
  const link = Object.assign(document.createElement('a'), { href: url, download: savedName(file) });
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
}
