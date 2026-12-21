// Closing what a URL parameter opens (the mail page's message, `uid`) the way Back would: the in-app back button and
// the system's Back (a phone's, the Android app's) must agree. Opening a message pushes an entry; closing it by
// writing the URL again would push another, so the next Back opened the message again.
//
// `backTo(param)`: when the entries before this one are this page showing it (`param` set: the messages opened one
// after another) back to one without it whose parameters this URL still has (the list they were opened from), go
// there (a traversal: the next Back leaves the list as it would have before) and answer null; otherwise (a link or a
// notification opened the message, or a reload lost the history) answer this page's query without `param`, for the
// page to replace this entry with (`navigate(…, { replace: true })`: a `$url` write after a click adds an entry, even
// in a `then`, and the next Back would open the message again). Needs the Navigation API (its entries); without it,
// the query is answered.

interface Entry { key: string; index: number; url: string | null }
interface Nav {
  currentEntry: Entry | null;
  entries(): Entry[];
  traverseTo(key: string): unknown;
}

const nav = (): Nav | undefined => (globalThis as { navigation?: Nav }).navigation;

/** The entry to go back to from `entries[at]`, which shows `param`, or null. */
export function entryBefore(entries: { key: string; url: string | null }[], at: number, param: string): string | null {
  const cur = entries[at]?.url;
  if (!cur) return null;
  const here = new URL(cur);
  if (!here.searchParams.has(param)) return null;
  for (let i = at - 1; i >= 0; i--) {
    const url = entries[i]?.url;
    if (!url) return null;
    const u = new URL(url);
    if (u.origin !== here.origin || u.pathname !== here.pathname) return null;
    if (u.searchParams.has(param)) continue;
    for (const [k, v] of u.searchParams) if (!here.searchParams.getAll(k).includes(v)) return null;
    return entries[i]!.key;
  }
  return null;
}

/** This page's query without `param` (`?…`, a same-page URL for `navigate()`). */
export function without(href: string, param: string): string {
  const u = new URL(href);
  u.searchParams.delete(param);
  return '?' + u.searchParams.toString();
}

/**
 * Goes back to where `param` was not set yet (null), or answers the query without it to replace this entry with;
 * null, doing nothing, when it is not set (closed already).
 */
export function backTo(param: string): string | null {
  if (!new URL(location.href).searchParams.has(param)) return null;
  const n = nav(), cur = n?.currentEntry;
  const key = n && cur ? entryBefore(n.entries(), cur.index, param) : null;
  if (!n || !key) return without(location.href, param);
  n.traverseTo(key);
  return null;
}
