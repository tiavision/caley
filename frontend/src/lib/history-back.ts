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
//
// The back button of what a link on another page opened (a wiki page's link to a mail or a contact, a contact's mails)
// leads back to that page (`leave`); closing it for another reason (deleted, Escape beside the list) stays on this one.

interface Entry { key: string; index: number; url: string | null }
interface Nav {
  currentEntry: Entry | null;
  entries(): Entry[];
  traverseTo(key: string): unknown;
}

const nav = (): Nav | undefined => (globalThis as { navigation?: Nav }).navigation;

/** A page of the app that a link leads on from (not the login page, which would only lead here again). */
const APP_PAGE = /^(?:\/[a-z]{2}(?:-[a-z]+)?)?\/(?:calendar|tasks|wiki|contacts|mail|search|settings)\/$/i;

/** The entry to go back to from `entries[at]`, which shows `param`, or null; `leave`: also one of another page. */
export function entryBefore(entries: { key: string; url: string | null }[], at: number, param: string, leave = false): string | null {
  const cur = entries[at]?.url;
  if (!cur) return null;
  const here = new URL(cur);
  if (!here.searchParams.has(param)) return null;
  for (let i = at - 1; i >= 0; i--) {
    const url = entries[i]?.url;
    if (!url) return null;
    const u = new URL(url);
    if (u.origin !== here.origin) return null;
    if (u.pathname !== here.pathname) return leave && APP_PAGE.test(u.pathname) ? entries[i]!.key : null;
    if (u.searchParams.has(param)) continue;
    for (const [k, v] of u.searchParams) if (!here.searchParams.getAll(k).includes(v)) return null;
    return entries[i]!.key;
  }
  return null;
}

/** The entry before `entries[at]` that shows something else, on this page or another of the app, or null. */
export function entryLast(entries: { key: string; url: string | null }[], at: number): string | null {
  const cur = entries[at]?.url;
  if (!cur) return null;
  for (let i = at - 1; i >= 0; i--) {
    const url = entries[i]?.url;
    if (!url) return null;
    if (url === cur) continue;
    const u = new URL(url);
    return u.origin === new URL(cur).origin && APP_PAGE.test(u.pathname) ? entries[i]!.key : null;
  }
  return null;
}

/** The entry of the other page of the app whose link led to what `entries[at]` shows (one of `params` set, as in the
 *  entries since: pages followed one after another), or null: opened from this page without them, or from nowhere. */
export function entryOutside(entries: { key: string; url: string | null }[], at: number, params: readonly string[]): string | null {
  const cur = entries[at]?.url;
  if (!cur) return null;
  const here = new URL(cur);
  for (let i = at; i >= 0; i--) {
    const url = entries[i]?.url;
    if (!url) return null;
    const u = new URL(url);
    if (u.origin !== here.origin) return null;
    if (u.pathname !== here.pathname) return APP_PAGE.test(u.pathname) ? entries[i]!.key : null;
    if (!params.some((p) => u.searchParams.has(p))) return null;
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
 * null, doing nothing, when it is not set (closed already). `leave`: also back to another page that led here.
 */
export function backTo(param: string, leave = false): string | null {
  if (!new URL(location.href).searchParams.has(param)) return null;
  const n = nav(), cur = n?.currentEntry;
  const key = n && cur ? entryBefore(n.entries(), cur.index, param, leave) : null;
  if (!n || !key) return without(location.href, param);
  n.traverseTo(key);
  return null;
}

/** Goes back to the other page whose link led here (entryOutside()); false when there is none. */
export function backOutside(params: readonly string[]): boolean {
  const n = nav(), cur = n?.currentEntry;
  const key = n && cur ? entryOutside(n.entries(), cur.index, params) : null;
  if (!n || !key) return false;
  n.traverseTo(key);
  return true;
}

/** Goes back to what was shown before this entry, on this page or another of the app; false when there is nothing. */
export function backToLast(): boolean {
  const n = nav(), cur = n?.currentEntry;
  const key = n && cur ? entryLast(n.entries(), cur.index) : null;
  if (!n || !key) return false;
  n.traverseTo(key);
  return true;
}
