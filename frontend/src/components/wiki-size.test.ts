import { expect, test, vi } from 'vitest';
import { render } from '@tiaforge-ui/sinter/testing';
import '../test-dom.ts';
import * as helpers from '../sinter.helpers.ts';
import { app, scripts } from '../test-components.ts';
import { messages } from '../test-messages.ts';

const sizes: Record<string, string> = { '/a': '900000', '/b': '5' };
const ask = vi.fn(async (url: string, _: RequestInit) => new Response(null, sizes[url] ? { headers: { 'content-length': sizes[url] } } : { status: 404 }));
vi.mock('../lib/api.ts', async (real) => ({ ...await real<object>(), apiFetch: (url: string, init: RequestInit) => ask(url, init) }));

test('a file says how large it is, one that is gone nothing; each is asked for once, without its bytes', async () => {
  const { root } = await render(`<div data-sn-state="{ url: '/a' }"><button data-sn-on-click="url = '/b'"></button><a><wiki-size data-sn-with="{ url }"></wiki-size></a><p><wiki-size data-sn-with="{ url: '/a' }"></wiki-size></p><b><wiki-size data-sn-with="{ url: '/gone' }"></wiki-size></b></div>`,
    { ...app, helpers, messages, locale: 'en', scripts: { ...app.scripts, 'wiki-size': scripts['wiki-size'] } });
  await vi.waitFor(() => expect(root.querySelector('a')!.textContent).toBe('878.9 KB'));
  expect(root.querySelector('p')!.textContent).toBe('878.9 KB');
  expect(root.querySelector('b')!.textContent).toBe('');
  root.querySelector('button')!.click();
  await vi.waitFor(() => expect(root.querySelector('a')!.textContent).toBe('5 B'));
  expect(ask.mock.calls.map(([url, init]) => [url, init.method])).toEqual([['/a', 'HEAD'], ['/gone', 'HEAD'], ['/b', 'HEAD']]);
});
