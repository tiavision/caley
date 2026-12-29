// The images and PDFs of an encrypted wiki: encrypted here before they are uploaded, decrypted here to be shown or saved
// (<wiki-files>). hazel-cms stores them without looking into them (`?opaque=true`), under a random name; the name a file had
// is inside. The server sees how large each is and which pages use it (it deletes files that none does).
import type { CallContext } from '@tiaforge-ui/sinter';
import type { WikiFile } from '../sinter.types.ts';
import { apiFetch, request } from './api.ts';
import { withoutLocation } from './photo-location.ts';
import { onLock } from './pgp/session.ts';
import { headers, id, withKeys } from './sealed-wiki.ts';
import { newSlug, sealFile, unsealFile } from './sealed.ts';
import { sealedFileUrl, wikiUploadError } from './wiki.ts';

/** The most hazel-cms takes (backend/src/wiki.rs, `MAX_FILE_MB`). */
const MAX_BYTES = 20 * 1024 * 1024;
/** How many decrypted files are kept while the vault is open. */
const KEPT = 20;

/** A file as it is shown: its type is read from its bytes. */
export interface OpenedFile { name: string; type: string; bytes: Uint8Array }

const opened = new Map<string, Promise<OpenedFile>>();
onLock(() => opened.clear());

const refused = (status: number) => new Error(wikiUploadError(status));

/** The type of an image or a PDF, by its bytes; null for anything else. */
export function fileType(bytes: Uint8Array): string | null {
  const at = (from: number, to: number) => String.fromCharCode(...bytes.subarray(from, to));
  if (at(0, 8) === '\x89PNG\r\n\x1a\n') return 'image/png';
  if (at(0, 3) === '\xff\xd8\xff') return 'image/jpeg';
  if (/^GIF8[79]a/.test(at(0, 6))) return 'image/gif';
  if (at(0, 4) === 'RIFF' && at(8, 12) === 'WEBP') return 'image/webp';
  if (at(4, 8) === 'ftyp' && ['avif', 'avis'].includes(at(8, 12))) return 'image/avif';
  return at(0, 5) === '%PDF-' ? 'application/pdf' : null;
}

/** Encrypts an image or a PDF and uploads it; one it cannot take is an error that says why. */
export async function upload(file: File, space: string, ctx: CallContext): Promise<WikiFile> {
  if (file.size > MAX_BYTES) throw refused(413);
  let bytes = new Uint8Array(await file.arrayBuffer()) as Uint8Array;
  const type = fileType(bytes);
  if (!type) throw refused(415);
  if (type.startsWith('image/')) bytes = withoutLocation(bytes);
  const slug = newSlug(), query = new URLSearchParams({ opaque: 'true', space: id(space) }).toString();
  const made = await withKeys(space, ctx, async (ring) => {
    const sealed = await sealFile(ring.keys, id(space), slug, { name: file.name, bytes });
    if (sealed.length > MAX_BYTES) throw refused(413);
    const form = new FormData();
    form.append('file', new Blob([sealed as BlobPart]), `${slug}.sealed`);
    return (await ctx.request(`/wiki-api/admin/api/media?${query}`, { method: 'POST', headers: headers(undefined, ring), body: form })) as WikiFile;
  });
  return { ...made, filename: file.name, mime_type: type };
}

/** The file at `url` (sealedFileUrl), decrypted; throws when it is not there, another one, or no image or PDF. */
export function open(url: string, space: string): Promise<OpenedFile> {
  const name = `${space} ${url}`, known = opened.get(name);
  if (known) return known;
  const opening = (async () => {
    const slug = sealedFileUrl(url)?.name;
    if (!slug) throw new Error('not a file of an encrypted wiki');
    const res = await apiFetch(url);
    if (!res.ok) throw refused(res.status);
    const sealed = new Uint8Array(await res.arrayBuffer());
    const file = await withKeys(space, { request }, ({ keys }) => unsealFile(keys, id(space), slug, sealed));
    // (whoever may write in the wiki made it, by whatever program)
    const type = fileType(file.bytes);
    if (!type) throw refused(415);
    return { ...file, type };
  })();
  opened.set(name, opening);
  // (tried again the next time)
  opening.catch(() => opened.delete(name));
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
    reader.readAsDataURL(new Blob([file.bytes as BlobPart], { type: file.type }));
  });
}

const ENDINGS: Record<string, string[]> = {
  'image/png': ['png'], 'image/jpeg': ['jpg', 'jpeg', 'jpe', 'jfif'], 'image/gif': ['gif'], 'image/webp': ['webp'], 'image/avif': ['avif'], 'application/pdf': ['pdf'],
};

/** The name to save a file under: its own, which whoever wrote in the wiki chose, but ending as what it is. A program or a
 *  web page can begin like a PDF, and the device goes by the ending. */
export function savedName({ name, type }: Pick<OpenedFile, 'name' | 'type'>): string {
  const own = name.replace(/[\p{Cc}\p{Cf}]/gu, '').trim(), endings = ENDINGS[type] ?? ['bin'];
  return endings.some((e) => own.toLowerCase().endsWith(`.${e}`)) ? own : `${own || 'file'}.${endings[0]}`;
}

/** Saves the file on the device (savedName). */
export function save(file: OpenedFile): void {
  const url = URL.createObjectURL(new Blob([file.bytes as BlobPart], { type: file.type }));
  const link = Object.assign(document.createElement('a'), { href: url, download: savedName(file) });
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
}
