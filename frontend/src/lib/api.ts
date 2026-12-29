import type { CallContext } from '@tiaforge-ui/sinter';
import { loginUrl } from './return-url.ts';

export async function apiFetch(input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
  const res = await fetch(input, init);
  if (res.status === 401) {
    window.location.href = loginUrl();
    return new Promise(() => {});
  }
  return res;
}

/** Requests outside an action, as an action's `ctx.request` makes them (JSON alone); a refusal is an error with its `status` and `body`. */
export const request: CallContext['request'] = async (url, init) => {
  const body = init?.body === undefined ? {} : { body: JSON.stringify(init.body) };
  const headers = { ...(init?.headers as Record<string, string> | undefined), ...(init?.body === undefined ? {} : { 'Content-Type': 'application/json' }) };
  const res = await apiFetch(url, { method: init?.method ?? 'GET', headers, ...body });
  if (!res.ok) throw Object.assign(new Error(`${url}: ${res.status}`), { status: res.status, body: await res.json().catch(() => null) });
  return res.json();
};
