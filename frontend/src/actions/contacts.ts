// `contacts` actions: the contacts page's URL (contacts/index.html).
import { backTo, backToLast, without } from '../lib/history-back.ts';
import type { WantedContact } from '../lib/contact-page.ts';

/**
 * Closes the open contact the way Back would (src/lib/history-back.ts): null, or the query that replaces this entry.
 * `back` (its back button, Escape): to what led to it, be it the list, another contact or another page (a wiki page's
 * link); else (it was deleted) to the list.
 */
export function close(back?: unknown): string | null {
  const shown = new URL(location.href).searchParams;
  // (without an argument the page gives the call's context here)
  if (back === true && (shown.has('uid') || shown.has('contact')) && backToLast()) return null;
  if (!shown.has('uid')) return backTo('contact');
  // (a link's `uid`: nothing before this entry is the list)
  return without(new URL(without(location.href, 'uid'), location.href).href, 'contact');
}

/** Whom a link from a mail asks for (`?email=&name=`, contactOfMailHref()), once: taken out of the URL, so that a
 *  reload does not ask again. */
export function wanted(): WantedContact | null {
  const url = new URL(location.href);
  const email = (url.searchParams.get('email') ?? '').trim(), name = (url.searchParams.get('name') ?? '').trim();
  if (!email) return null;
  url.searchParams.delete('email');
  url.searchParams.delete('name');
  history.replaceState(history.state, '', url);
  return { email, name };
}
