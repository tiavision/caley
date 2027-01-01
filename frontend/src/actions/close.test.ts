// Closing what was deleted or archived stays on the page, whoever's link opened it. A page calls an action without arguments
// with the call's context as the first one, which once counted as "leave".
import { afterEach, expect, test, vi } from 'vitest';
import { close } from './contacts.ts';
import { closeMessage } from './mail.ts';

const opened = (url: string) => {
  history.replaceState(null, '', url);
  const entries = ['/en/calendar/', url].map((u, index) => ({ key: `k${index}`, index, url: new URL(u, location.href).href }));
  const traverseTo = vi.fn();
  vi.stubGlobal('navigation', { currentEntry: entries[1], entries: () => entries, traverseTo });
  return traverseTo;
};
afterEach(() => vi.unstubAllGlobals());

test.each([
  ['a mail', '/en/mail/?account_id=a&mailbox=INBOX&uid=3', closeMessage, '?account_id=a&mailbox=INBOX'],
  ['a contact', '/en/contacts/?contact=c', close, '?'],
])('%s that is gone gives way to the list, its back button leads to where the link was', async (_, url, closes, list) => {
  const traverseTo = opened(url);
  expect(await closes({ request: () => {} })).toBe(list);
  expect(traverseTo).not.toHaveBeenCalled();
  expect(await closes(true)).toBeNull();
  expect(traverseTo).toHaveBeenCalledWith('k0');
});
