// Files on their way into a wiki. Images and PDFs are looked into by hazel-cms and shown; everything else is stored as it
// comes (`?opaque=true`) and is always a download, whatever it says it is. <wiki-uploading> shows the large ones.
import type { CallContext } from '@tiaforge-ui/sinter';
import type { WikiFile } from '../sinter.types.ts';
import { fileType } from './file-type.ts';
import { loginUrl } from './return-url.ts';
import { WIKI_FILE_MAX, WIKI_SHOWN_MAX, wikiTooLarge } from './wiki-files.ts';

type Request = Pick<CallContext, 'request'>;

/** From this size on an upload shows how far it is. */
const SHOWS = 2 * 1024 * 1024;

export interface Uploading { name: string; /** 0 to 1 */ share: number; file: Blob; stop: () => void }

/** An upload the user stopped: nothing to tell them. */
export class Stopped extends Error {}

const running = new Set<Uploading>(), watching = new Set<() => void>();
const tell = () => watching.forEach((f) => f());

/** Calls `f` whenever an upload begins, moves on or ends, until the returned function is called. */
export function watchUploads(f: () => void): () => void {
  watching.add(f);
  return () => watching.delete(f);
}

export const uploads = (): readonly Uploading[] => [...running];
export const stopUploads = (): void => running.forEach((u) => u.stop());

/** Uploads a file into a wiki that is not encrypted (`query`: `?space=…`, or ''). */
export async function uploadFile(file: File, query: string, ctx: Request): Promise<WikiFile> {
  const type = fileType(new Uint8Array(await file.slice(0, 32).arrayBuffer()));
  const large = file.size > WIKI_SHOWN_MAX, opaque = !type || large && type === 'application/pdf';
  // (stored as it comes, a photo would keep where it was taken)
  if (large && !opaque) throw wikiTooLarge(WIKI_SHOWN_MAX, true);
  if (file.size > WIKI_FILE_MAX) throw wikiTooLarge(WIKI_FILE_MAX);
  return send(file, file.name, opaque ? `${query}${query ? '&' : '?'}opaque=true` : query, {}, ctx);
}

/** What is sent: the bytes, what they are called there, `?…`, more headers. `shown`: what the user calls the file. */
export type Send = (file: Blob, name: string, query: string, headers: Record<string, string>, ctx: Request, shown?: string) => Promise<WikiFile>;

const URL = '/wiki-api/admin/api/media', WRITE = { 'X-CMS-Request': '1' };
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
  const url = `${URL}${query}`;
  // (the only request that tells how much has gone)
  const request = new XMLHttpRequest();
  const upload: Uploading = { name: shown, share: 0, file, stop: () => request.abort() };
  running.add(upload);
  tell();
  try {
    return await new Promise<WikiFile>((resolve, reject) => {
      request.open('POST', url);
      for (const [k, v] of Object.entries({ ...WRITE, ...headers })) request.setRequestHeader(k, v);
      request.upload.onprogress = (e) => { if (e.lengthComputable && e.total) { upload.share = e.loaded / e.total; tell(); } };
      request.onload = () => {
        if (request.status === 401) { window.location.href = loginUrl(); return; }
        let body: unknown = null;
        try { body = JSON.parse(request.responseText); } catch { /* a proxy's page */ }
        if (request.status >= 200 && request.status < 300 && body) resolve(body as WikiFile);
        else reject(Object.assign(new Error(`${url}: ${request.status}`), { status: request.status, body }));
      };
      request.onerror = () => reject(Object.assign(new Error(`${url}: no answer`), { status: null, body: null }));
      request.onabort = () => reject(new Stopped());
      request.send(formOf(file, name));
    });
  } finally {
    running.delete(upload);
    tell();
  }
};
