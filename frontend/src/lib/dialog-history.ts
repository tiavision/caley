// Modal dialogs and the history: every modal dialog the user opens gets a history entry, so Back closes it (as on a
// phone, where Back leaving the page under an open dialog loses it). Installed once per document by
// src/islands/common.ts; <dialog-shown> (src/components/dialog-shown.ts) registers the dialogs a page keeps in its URL.
//
// Two kinds of dialog:
//  - most dialogs: opening one pushes an entry with the same URL; Back to the entry before closes it. A reload
//    does not open it again (a form's draft is not in the URL): its entry then shows the page as it is.
//  - URL dialogs (<dialog-shown>: the event detail's `?event=`, the calendar's day `?day=`):
//    the page pushes the entry itself by writing its parameter, Back removes the parameter and <dialog-shown> closes
//    the dialog; a reload opens it again.
// Closing a dialog (Esc, its close button, a handler's closeDialog()) goes Back to the entry before it, so the next Back
// does not land on a dead entry, unless another dialog opens at once (an edit button closing a detail to open its
// form): that one takes the entry over (a URL dialog's parameter is cleared, in place), or the page has replaced the
// entry with another URL meanwhile (a list deleted from its dialog, the page then showing another one): Back would
// undo that.
// Several dialogs can close faster than the history goes Back (two quick taps; one Back of a phone, which closes every
// dialog opened without a tap in between, as after a reload), and after a reload two URL dialogs open at one entry. So a
// dialog closed while its entry is not the current one is remembered (`owed`) and undone once the history has arrived
// (`settle`), going by the URL: a parameter left there would keep its dialog "open", and nothing could open it again.
// A form with unsaved edits refuses Back with its `sn-navigate` handler (sinter asks it before the traversal), as it
// refuses leaving the page; closing a dialog above the form's does not ask it (`asked`).
// Layers that are no dialog are handled as the first kind: an element that has `data-layer-open` while it is open (the
// mail page's folder drawer on a phone, its selection mode) gets an entry when it opens; Back to the entry before sends
// it a `layer-close` event (not bubbling), whose handler closes it; closing it otherwise goes Back. The system's Back
// (a phone's) cannot be counted on to be cancellable by an `sn-navigate` handler, so a layer that
// Back should close needs an entry of its own.
// Needs the Navigation API (its entry keys); without it the dialogs are left alone, and a URL dialog closed by the user
// clears its parameter in place.

/** The Navigation API's part used here. */
interface Entry { key: string; id: string; index: number; url: string | null }
interface Nav extends EventTarget {
  currentEntry: Entry | null;
  entries(): Entry[];
  canGoBack: boolean;
  back(): { committed: Promise<unknown>; finished: Promise<unknown> };
}

interface Tracked {
  /** the history entry that is this dialog's */
  key: string;
  /** its URL when the dialog opened */
  url: string | null;
  /** closing it may go Back: the entry before is the page without it */
  back: boolean;
  /** a URL dialog: its parameter, and what clears it (a replace) */
  param?: string;
  dismiss?: () => void;
  /** a layer: its entry's id when it opened; replaced since (a navigation in place, such as a folder picked in the
   *  mail drawer, which closes it), closing it does not go Back */
  id?: string;
}

/** What a closed dialog leaves to do once the task ends: go Back, unless a dialog opened meanwhile takes the entry. */
interface Pending extends Tracked { d: Element; timer: ReturnType<typeof setTimeout> }

const urlDialogs = new Map<Element, { param: string; dismiss: () => void }>();
const tracked = new Map<Element, Tracked>();
/** URL dialogs <dialog-shown> closed because their parameter went: their close does nothing more */
const byHistory = new WeakSet<Element>();
let pending: Pending | null = null;
/** dialogs closed while the history was elsewhere (another one's Back under way): settle() undoes their entries */
const owed = new Map<Element, Tracked>();
/** a Back of this module is under way */
let going = false;

const nav = (): Nav | undefined => (globalThis as { navigation?: Nav }).navigation;

/** A dialog the page keeps in its URL (<dialog-shown>) as `param`: `dismiss` clears the parameter in place. */
export function urlDialog(d: HTMLDialogElement, param: string, dismiss: () => void): void {
  urlDialogs.set(d, { param, dismiss });
}

export function forgetUrlDialog(d: HTMLDialogElement): void {
  urlDialogs.delete(d);
  owed.delete(d);
}

/** <dialog-shown> closes its dialog because its parameter went (Back): nothing to do in the history. */
export function closedByUrl(d: HTMLDialogElement): void {
  byHistory.add(d);
}

/** Whether `url` has the parameter. */
const has = (url: string | null | undefined, param: string): boolean => !!url && new URL(url).searchParams.has(param);

/** Whether the entry before `cur` is this page with less in its URL (a dialog was opened from there): going Back to it loses nothing. */
function openedFrom(n: Nav, cur: Entry): boolean {
  const prev = cur.index > 0 ? n.entries()[cur.index - 1]?.url : null;
  if (!prev || !cur.url) return false;
  const a = new URL(cur.url), b = new URL(prev);
  if (a.origin !== b.origin || a.pathname !== b.pathname) return false;
  for (const [k, v] of b.searchParams) if (a.searchParams.get(k) !== v) return false;
  return [...a.searchParams.keys()].some((k) => !b.searchParams.has(k));
}

/** Goes Back one entry, then sees to the dialogs closed meanwhile. */
function goBack(n: Nav): void {
  going = true;
  const { committed, finished } = n.back();
  // (another navigation that starts meanwhile takes over: its promises then reject, which is no error)
  committed.catch(() => {});
  const done = () => { going = false; settle(); };
  finished.then(done, done);
}

/** The history has arrived: the entries of dialogs closed on the way go too, one Back at a time. */
function settle(): void {
  const n = nav();
  if (!n || going || pending) return;
  for (const [d, t] of owed) {
    const cur = n.currentEntry;
    // open again, gone from the page, or its parameter is gone: nothing to undo
    if (!cur || !d.isConnected || (d as HTMLDialogElement).open || d.hasAttribute('data-layer-open')
        || (t.param ? !has(cur.url, t.param) : cur.key !== t.key || cur.url !== t.url || (t.id && cur.id !== t.id))) {
      owed.delete(d);
      continue;
    }
    // (a URL dialog stays owed until its parameter is gone: another open dialog's entry may lie between)
    if (!t.param) owed.delete(d);
    if (n.canGoBack && (t.param ? openedFrom(n, cur) : t.back)) return goBack(n);
    owed.delete(d);
    t.dismiss?.();
  }
}

/** Resolves once no modal dialog is open and the history has gone back from the last one: at once when that is so. */
export async function dialogsClosed(): Promise<void> {
  const busy = () => going || !!pending || owed.size > 0 || [...tracked.keys()].some((d) => d instanceof HTMLDialogElement && d.isConnected);
  while (busy()) await new Promise((r) => setTimeout(r, 50));
}

function opened(d: Element): void {
  const n = nav(), shown = urlDialogs.get(d), dismiss = shown?.dismiss;
  const cur = n?.currentEntry;
  owed.delete(d);
  if (!n || !cur || tracked.has(d)) return;
  // a dialog closed in this task: this one takes its entry (it was not pushed for this one)
  const took = pending && pending.key === cur.key ? pending : null;
  if (pending) {
    clearTimeout(pending.timer);
    // a URL dialog's entry taken by a dialog that is not in the URL: its parameter goes
    if (took && !dismiss) took.dismiss?.();
    pending = null;
  }
  if (took) tracked.set(d, { key: cur.key, url: cur.url, back: took.back, ...shown });
  // a URL dialog: the page pushed its entry (or a reload opened it: then going Back would leave this page state)
  else if (dismiss) tracked.set(d, { key: cur.key, url: cur.url, back: openedFrom(n, cur), ...shown });
  else {
    history.pushState(history.state, '', location.href);
    const e = n.currentEntry!;
    tracked.set(d, { key: e.key, url: e.url, back: true, id: d instanceof HTMLDialogElement ? undefined : e.id });
  }
}

function closed(d: Element): void {
  const t = tracked.get(d), n = nav();
  tracked.delete(d);
  if (byHistory.delete(d)) return;
  if (!t || !n) {
    // without the Navigation API: a URL dialog's parameter goes in place
    if (!n) urlDialogs.get(d)?.dismiss();
    return;
  }
  // its entry is not the current one: another dialog's Back is under way, a reload opened two at one entry, or the
  // history moved on (a page pushed an entry)
  if (n.currentEntry?.key !== t.key || going) {
    owed.set(d, t);
    settle();
    return;
  }
  if (pending) {
    // (two dialogs of one entry, closed in one task)
    clearTimeout(pending.timer);
    owed.set(pending.d, pending);
  }
  pending = { ...t, d, timer: setTimeout(() => {
    const p = pending;
    pending = null;
    const cur = n.currentEntry;
    if (p && cur?.key === p.key && !(p.id && cur.id !== p.id) && cur.url === p.url) {
      if (p.back && n.canGoBack) {
        // (the entry before may be another dialog's with this one's parameter too: settle() sees)
        if (p.param) owed.set(p.d, p);
        return goBack(n);
      }
      p.dismiss?.();
    }
    // (the page went on meanwhile with the parameter still in its URL)
    else if (p?.param) owed.set(p.d, p);
    settle();
  }) };
}

/** Back (or Forward) left a dialog's entry: the dialogs opened there close. */
function moved(): void {
  const n = nav(), cur = n?.currentEntry;
  if (!n || !cur) return;
  const index = new Map(n.entries().map((e) => [e.key, e.index]));
  for (const [d, t] of tracked) {
    if (!d.isConnected) { tracked.delete(d); continue; }
    if (t.dismiss) continue;   // <dialog-shown> closes it as its parameter says
    const at = index.get(t.key);
    if (at === undefined || at > cur.index) {
      // untracked first: its close is not the user's
      tracked.delete(d);
      if (d instanceof HTMLDialogElement) d.close();
      else d.dispatchEvent(new CustomEvent('layer-close'));
    }
  }
}

/**
 * A dialog above a form's own (compose's template, files or link settings) closed: that goes back to the form's entry, which loses
 * nothing, so the form's `sn-navigate` handler is not asked (it would refuse, and say to save the draft first).
 */
function asked(event: Event): void {
  const { from, to, target } = event as Event & { from?: string | URL; to?: string | URL };
  const n = nav(), cur = n?.currentEntry;
  if (!n || !cur || !(target instanceof Element) || !from || String(from) !== String(to)) return;
  const index = new Map(n.entries().map((e) => [e.key, e.index]));
  const stays = [...tracked].some(([d, t]) => target.contains(d) && (index.get(t.key) ?? Infinity) < cur.index);
  if (stays) event.stopImmediatePropagation();
}

/** Watches the document's modal dialogs (their `open` attribute: every browser, whatever opened them) and layers
 *  (`data-layer-open`). */
export function installDialogHistory(): void {
  const n = nav();
  new MutationObserver((records) => {
    // in order: a dialog closed and another opened in one task (an edit button) is a close, then an open
    for (const r of records) {
      const d = r.target, was = r.oldValue !== null;
      if (!(d instanceof Element)) continue;
      if (r.attributeName === 'data-layer-open') {
        const open = d.hasAttribute('data-layer-open');
        if (!was && open) opened(d);
        else if (was && !open && tracked.has(d)) closed(d);
        continue;
      }
      if (!(d instanceof HTMLDialogElement)) continue;
      if (!was && d.open && d.matches(':modal')) opened(d);
      else if (was && !d.open && (tracked.has(d) || urlDialogs.has(d))) closed(d);
    }
  }).observe(document.documentElement, { subtree: true, attributes: true, attributeOldValue: true, attributeFilter: ['open', 'data-layer-open'] });
  n?.addEventListener('currententrychange', moved);
  // (before the handlers of the element it is sent to)
  document.addEventListener('sn-navigate', asked, true);
}
