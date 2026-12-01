// Modal dialogs and the history: every modal dialog the user opens gets a history entry, so Back closes it (as on a
// phone, where Back leaving the page under an open dialog loses it). Installed once per document by
// src/islands/common.ts; <dialog-shown> (src/components/dialog-shown.ts) registers the dialogs a page keeps in its URL.
//
// Two kinds of dialog:
//  - most dialogs: opening one pushes an entry with the same URL; Back to the entry before closes it. A reload
//    does not open it again (a form's draft is not in the URL): its entry then shows the page as it is.
//  - URL dialogs (<dialog-shown>: the event detail's `?event=`, the calendar's day `?day=`, the contact's `?contact=`):
//    the page pushes the entry itself by writing its parameter, Back removes the parameter and <dialog-shown> closes
//    the dialog; a reload opens it again.
// Closing a dialog (Esc, its close button, a handler's closeDialog()) goes Back to the entry before it, so the next Back
// does not land on a dead entry, unless another dialog opens at once (an edit button closing a detail to open its
// form): that one takes the entry over (a URL dialog's parameter is cleared, in place).
// A form with unsaved edits refuses Back with its `sn-navigate` handler (sinter asks it before the traversal), as it
// refuses leaving the page.
// Needs the Navigation API (its entry keys); without it the dialogs are left alone, and a URL dialog closed by the user
// clears its parameter in place.

/** The Navigation API's part used here. */
interface Entry { key: string; index: number; url: string | null }
interface Nav extends EventTarget {
  currentEntry: Entry | null;
  entries(): Entry[];
  canGoBack: boolean;
  back(): unknown;
}

interface Tracked {
  /** the history entry that is this dialog's */
  key: string;
  /** closing it may go Back: the entry before is the page without it */
  back: boolean;
  /** a URL dialog: clears its parameter (a replace) */
  dismiss?: () => void;
}

/** What a closed dialog leaves to do once the task ends: go Back, unless a dialog opened meanwhile takes the entry. */
interface Pending extends Tracked { timer: ReturnType<typeof setTimeout> }

const urlDialogs = new Map<HTMLDialogElement, () => void>();
const tracked = new Map<HTMLDialogElement, Tracked>();
/** URL dialogs <dialog-shown> closed because their parameter went: their close does nothing more */
const byHistory = new WeakSet<HTMLDialogElement>();
let pending: Pending | null = null;

const nav = (): Nav | undefined => (globalThis as { navigation?: Nav }).navigation;

/** A dialog the page keeps in its URL (<dialog-shown>): `dismiss` clears its parameter in place. */
export function urlDialog(d: HTMLDialogElement, dismiss: () => void): void {
  urlDialogs.set(d, dismiss);
}

export function forgetUrlDialog(d: HTMLDialogElement): void {
  urlDialogs.delete(d);
}

/** <dialog-shown> closes its dialog because its parameter went (Back): nothing to do in the history. */
export function closedByUrl(d: HTMLDialogElement): void {
  byHistory.add(d);
}

/** Whether the entry before `cur` is this page without parameters `cur` has (the dialog was opened from there). */
function openedFrom(n: Nav, cur: Entry): boolean {
  const prev = cur.index > 0 ? n.entries()[cur.index - 1]?.url : null;
  if (!prev || !cur.url) return false;
  const a = new URL(cur.url), b = new URL(prev);
  if (a.origin !== b.origin || a.pathname !== b.pathname) return false;
  for (const [k, v] of b.searchParams) if (a.searchParams.get(k) !== v) return false;
  return [...a.searchParams.keys()].some((k) => !b.searchParams.has(k));
}

function opened(d: HTMLDialogElement): void {
  const n = nav(), dismiss = urlDialogs.get(d);
  const cur = n?.currentEntry;
  if (!n || !cur || tracked.has(d)) return;
  // a dialog closed in this task: this one takes its entry (it was not pushed for this one)
  const took = pending && pending.key === cur.key ? pending : null;
  if (pending) {
    clearTimeout(pending.timer);
    // a URL dialog's entry taken by a dialog that is not in the URL: its parameter goes
    if (took && !dismiss) took.dismiss?.();
    pending = null;
  }
  if (took) tracked.set(d, { key: cur.key, back: took.back, dismiss });
  // a URL dialog: the page pushed its entry (or a reload opened it: then going Back would leave this page state)
  else if (dismiss) tracked.set(d, { key: cur.key, back: openedFrom(n, cur), dismiss });
  else {
    history.pushState(history.state, '', location.href);
    tracked.set(d, { key: n.currentEntry!.key, back: true });
  }
}

function closed(d: HTMLDialogElement): void {
  const t = tracked.get(d), n = nav();
  tracked.delete(d);
  if (byHistory.delete(d)) return;
  if (!t || !n) {
    // without the Navigation API: a URL dialog's parameter goes in place
    if (!n) urlDialogs.get(d)?.();
    return;
  }
  // the history moved on since (a page pushed an entry): nothing to undo here
  if (n.currentEntry?.key !== t.key) return;
  if (pending) clearTimeout(pending.timer);
  pending = { ...t, timer: setTimeout(() => {
    const p = pending;
    pending = null;
    if (!p || n.currentEntry?.key !== p.key) return;
    if (p.back && n.canGoBack) n.back();
    else p.dismiss?.();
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
      d.close();
    }
  }
}

/** Watches the document's modal dialogs (their `open` attribute: every browser, whatever opened them). */
export function installDialogHistory(): void {
  const n = nav();
  new MutationObserver((records) => {
    // in order: a dialog closed and another opened in one task (an edit button) is a close, then an open
    for (const r of records) {
      const d = r.target, was = r.oldValue !== null;
      if (!(d instanceof HTMLDialogElement)) continue;
      if (!was && d.open && d.matches(':modal')) opened(d);
      else if (was && !d.open && (tracked.has(d) || urlDialogs.has(d))) closed(d);
    }
  }).observe(document.documentElement, { subtree: true, attributes: true, attributeOldValue: true, attributeFilter: ['open'] });
  n?.addEventListener('currententrychange', moved);
}
