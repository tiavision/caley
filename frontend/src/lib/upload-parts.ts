// A large file sent in parts, one request each (hazel-cms's `/admin/api/media/uploads`): a part goes out as soon as it is
// made while the next one is being made, and a connection that breaks costs the part under way.
import type { CallContext } from '@tiaforge-ui/sinter';
import type { WikiFile } from '../sinter.types.ts';
import { loginUrl } from './return-url.ts';

const URL = '/wiki-api/admin/api/media/uploads';
export const WRITE = { 'X-CMS-Request': '1' };
/** How long to wait before each new try, in seconds: a lost connection has about two minutes to come back. */
const WAITS = [1, 2, 4, 8, 15, 30, 60];
/** How often a file is sent from its beginning, when the server knows nothing of it any more (it was restarted). */
const STARTS = 3;

/** A request that got no answer (`status` 0, as sinter's) or not the one wanted. */
const failed = (what: string, status: number, body: unknown = null) => Object.assign(new Error(`${what}: ${status || 'no answer'}`), { status, body });
/** A part on which nothing moves for this long is broken off: a connection can die without a word. */
const STALLED = 2 * 60 * 1000;

/** Sends a body with the only request that tells how much of it has gone; its answer's JSON. */
export function sent(method: string, url: string, headers: Record<string, string>, body: Blob | FormData, gone: (bytes: number, of: number) => void, signal: AbortSignal, stalled?: number): Promise<unknown> {
  return new Promise((resolve, reject) => {
    signal.throwIfAborted();
    const request = new XMLHttpRequest();
    const stop = () => request.abort();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const moves = () => { clearTimeout(timer); if (stalled) timer = setTimeout(stop, stalled); };
    signal.addEventListener('abort', stop);
    request.open(method, url);
    for (const [k, v] of Object.entries({ ...WRITE, ...headers })) request.setRequestHeader(k, v);
    request.upload.onprogress = (e) => { moves(); if (e.lengthComputable && e.total && !signal.aborted) gone(e.loaded, e.total); };
    request.onload = () => {
      if (request.status === 401) { window.location.href = loginUrl(); return; }
      let answer: unknown = null;
      try { answer = JSON.parse(request.responseText); } catch { /* a proxy's page */ }
      if (request.status >= 200 && request.status < 300 && answer) resolve(answer);
      else reject(failed(url, request.status, answer));
    };
    request.onerror = () => reject(failed(url, 0));
    request.onabort = () => reject(signal.aborted ? signal.reason : failed(url, 0));
    request.onloadend = () => { clearTimeout(timer); signal.removeEventListener('abort', stop); };
    moves();
    request.send(body);
  });
}

type Failure = { status?: number; body?: { code?: string; offset?: number } | null };
const statusOf = (e: unknown) => (e as Failure | null)?.status;
/** Whether it may work a moment later: no answer, or a proxy that has none from the server. */
const passes = (e: unknown) => { const s = statusOf(e); return s === 0 || s === 502 || s === 503 || s === 504; };

function pause(seconds: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    const stop = () => { clearTimeout(timer); reject(signal.reason); };
    const timer = setTimeout(() => { signal.removeEventListener('abort', stop); resolve(); }, seconds * 1000);
    signal.addEventListener('abort', stop);
  });
}

/** `work`, tried again while it fails for a reason that passes. */
async function patiently<T>(work: () => Promise<T>, signal: AbortSignal): Promise<T> {
  for (let n = 0; ; n++) {
    signal.throwIfAborted();
    try { return await work(); } catch (e) {
      if (signal.aborted || !passes(e) || n === WAITS.length) throw e;
      await pause(WAITS[n]!, signal);
    }
  }
}

export interface Upload {
  /** what it is called there */
  name: string;
  /** of all parts together, in bytes */
  size: number;
  /** makes the parts from the first one, each at most 8 MB; asked again when the file has to be sent anew */
  parts: () => AsyncGenerator<Blob, void, undefined>;
  /** `?…`, or '' */
  query: string;
  headers: Record<string, string>;
  /** how much has gone, 0 to 1 */
  moved: (share: number) => void;
  signal: AbortSignal;
}

/** Uploads a file in parts. Its answer is the one an upload in one request has. */
export async function uploadInParts(upload: Upload, ctx: Pick<CallContext, 'request'>): Promise<WikiFile> {
  for (let start = 1; ; start++) {
    let begun = false;
    try { return await once(upload, ctx, () => { begun = true; }); } catch (e) {
      if (!begun || start === STARTS || statusOf(e) !== 404) throw e;
    }
  }
}

async function once({ name, size, parts, query, headers, moved, signal }: Upload, ctx: Pick<CallContext, 'request'>, begun: () => void): Promise<WikiFile> {
  const all = { ...WRITE, ...headers };
  const ask = (method: string, path: string, body?: Record<string, unknown>) => ctx.request(`${URL}${path}${query}`, { method, headers: all, ...(body && { body }) });
  const { id } = (await patiently(() => ask('POST', '', { filename: name, size }), signal)) as { id: string };
  begun();
  const made = parts();
  let next = made.next(), at = 0;
  try {
    for (;;) {
      const { value: part, done } = await next;
      signal.throwIfAborted();
      if (done) break;
      next = made.next();
      // (looked at when its turn comes)
      next.catch(() => {});
      const from = at, end = from + part.size;
      let tried = false;
      await patiently(async () => {
        // (did it arrive after all?)
        if (tried && ((await ask('GET', `/${id}`)) as { offset: number }).offset === end) return;
        tried = true;
        try {
          await sent('PATCH', `${URL}/${id}${query}`, { ...headers, 'Content-Type': 'application/octet-stream', 'Upload-Offset': String(from) }, part, (n, of) => moved((from + part.size * (n / of)) / size), signal, STALLED);
        } catch (e) {
          const { body } = e as Failure;
          if (statusOf(e) !== 409 || body?.code !== 'upload_offset' || body.offset !== end) throw e;
        }
      }, signal);
      at = end;
      moved(at / size);
    }
    return (await patiently(() => ask('POST', `/${id}/finish`), signal)) as WikiFile;
  } catch (e) {
    // (the server forgets it by itself, an hour later)
    if (statusOf(e) !== 404) void Promise.resolve(ask('DELETE', `/${id}`)).catch(() => {});
    throw e;
  } finally {
    void made.return().catch(() => {});
  }
}
