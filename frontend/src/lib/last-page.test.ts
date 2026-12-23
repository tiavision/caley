import { afterEach, expect, test, vi } from 'vitest';
import { installLastPage } from './last-page.ts';

afterEach(() => { vi.unstubAllGlobals(); history.replaceState(null, '', '/'); });

test('a page swapped in is told to the server; the page loaded, and the same page again, are not', () => {
  const fetch = vi.fn(async (_url: string, _init: RequestInit) => new Response('{}'));
  vi.stubGlobal('fetch', fetch);
  history.replaceState(null, '', '/en/calendar/');
  installLastPage();
  const shown = (url: string) => { history.replaceState(null, '', url); document.dispatchEvent(new Event('sn-page')); };

  shown('/en/calendar/');
  expect(fetch).not.toHaveBeenCalled();
  shown('/en/mail/?uid=3');
  shown('/en/mail/?uid=4');
  shown('/en/calendar/');
  expect(fetch.mock.calls.map(([url, init]) => [init.method, url, init.body])).toEqual([
    ['PUT', '/api/last-page', '{"path":"/en/mail/"}'],
    ['PUT', '/api/last-page', '{"path":"/en/calendar/"}'],
  ]);
});
