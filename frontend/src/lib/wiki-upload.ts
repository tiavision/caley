// Files on their way into a wiki. Images and PDFs are looked into by hazel-cms and shown; everything else is stored as it
// comes (`?opaque=true`) and is always a download, whatever it says it is. <wiki-uploading> shows the large ones, and those
// of an encrypted wiki on their way out (sealed-files.ts).
import type { CallContext } from '@tiaforge-ui/sinter';
import type { WikiFile } from '../sinter.types.ts';
import { fileType } from './file-type.ts';
import { sent, uploadInParts, WRITE } from './upload-parts.ts';
import { WIKI_SHOWN_MAX, wikiFileMax, wikiTooLarge } from './wiki-files.ts';

type Request = Pick<CallContext, 'request'>;

/** From this size on an upload shows how far it is. */
const SHOWS = 2 * 1024 * 1024;

export interface Transfer { name: string; /** 0 to 1 */ share: number; /** out of the wiki */ saving: boolean; stop: () => void }

/** A transfer the user stopped: nothing to tell them. */
export class Stopped extends Error {}

const running = new Set<Transfer>(), watching = new Set<() => void>();
const tell = () => watching.forEach((f) => f());

/** Calls `f` whenever a transfer begins, moves on or ends, until the returned function is called. */
export function watchUploads(f: () => void): () => void {
  watching.add(f);
  return () => watching.delete(f);
}

export const transfers = (saving: boolean): readonly Transfer[] => [...running].filter((t) => t.saving === saving);
export const stopUploads = (): void => transfers(false).forEach((t) => t.stop());

/** Shows `work` as a transfer while it runs; `moved` says how far it is, and throws once it was stopped (`stopped` hears of that at once). */
export async function transferring<T>(name: string, saving: boolean, work: (moved: (share: number) => void) => Promise<T>, stopped?: () => void): Promise<T> {
  let over = false;
  const transfer: Transfer = { name, share: 0, saving, stop: () => { over = true; stopped?.(); } };
  running.add(transfer);
  tell();
  try {
    return await work((share) => {
      if (over) throw new Stopped();
      transfer.share = share;
      tell();
    });
  } catch (e) {
    throw over ? new Stopped() : e;
  } finally {
    running.delete(transfer);
    tell();
  }
}

/** An upload that is shown; `work` hears through `signal` that it was stopped. */
export function uploading<T>(name: string, work: (moved: (share: number) => void, signal: AbortSignal) => Promise<T>): Promise<T> {
  const stopping = new AbortController();
  return transferring(name, false, (moved) => work(moved, stopping.signal), () => stopping.abort());
}

/** The size of a part. */
const PART = 4 * 1024 * 1024;
async function* slices(file: Blob): AsyncGenerator<Blob, void, undefined> {
  for (let at = 0; at < file.size; at += PART) yield file.slice(at, at + PART);
}

/** Uploads a file into a wiki that is not encrypted (`query`: `?space=…`, or ''; `max`: the largest it takes, in bytes). */
export async function uploadFile(file: File, query: string, ctx: Request, max = wikiFileMax()): Promise<WikiFile> {
  if (file.size > max) throw wikiTooLarge(max);
  const type = fileType(new Uint8Array(await file.slice(0, 32).arrayBuffer()));
  const large = file.size > WIKI_SHOWN_MAX, opaque = !type || large && type === 'application/pdf';
  // (stored as it comes, a photo would keep where it was taken)
  if (large && !opaque) throw wikiTooLarge(WIKI_SHOWN_MAX, true);
  // (hazel-cms stores what comes in parts without looking into it)
  if (large) return uploading(file.name, (moved, signal) => uploadInParts({ name: file.name, size: file.size, parts: () => slices(file), query, headers: {}, moved, signal }, ctx));
  return send(file, file.name, opaque ? `${query}${query ? '&' : '?'}opaque=true` : query, {}, ctx);
}

/** What is sent: the bytes, what they are called there, `?…`, more headers. `shown`: what the user calls the file. */
export type Send = (file: Blob, name: string, query: string, headers: Record<string, string>, ctx: Request, shown?: string) => Promise<WikiFile>;

const URL = '/wiki-api/admin/api/media';
function formOf(file: Blob, name: string): FormData {
  const form = new FormData();
  form.append('file', file, name);
  return form;
}

/** Sends the bytes with an ordinary request, the only kind the app's page can make (app-vault). */
export const post: Send = async (file, name, query, headers, ctx) =>
  (await ctx.request(`${URL}${query}`, { method: 'POST', headers: { ...WRITE, ...headers }, body: formOf(file, name) })) as WikiFile;

export const send: Send = async (file, name, query, headers, ctx, shown = name) => {
  if (file.size < SHOWS) return post(file, name, query, headers, ctx);
  return uploading(shown, async (moved, signal) => (await sent('POST', `${URL}${query}`, headers, formOf(file, name), (n, of) => moved(n / of), signal)) as WikiFile);
};
