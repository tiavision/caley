import { expect, test } from 'vitest';
import { render, mockRequests, memoryStorage, type RouteResponse } from '@tiaforge-ui/sinter/testing';
import * as helpers from '../src/sinter.helpers.ts';
import { messages } from '../src/test-messages.ts';
import page from './index.html?raw';
import { app } from '../src/test-components.ts';
import '../src/test-dom.ts';

const text = (value: string) => ({ type: 'text', value });
const link = (url: string, label: string) => ({ type: 'link', url, children: [text(label)] });
const open = {
  id: 'p1', published_at: '2026-12-02T10:00:00Z', data: { title: 'Open day', body: 'x' },
  md: { body: { type: 'root', children: [{ type: 'paragraph', children: [link('/s/p2', 'other'), link('#missing', 'private'), link('https://example.com/', 'site')] }] } },
};

async function show(answer: RouteResponse) {
  const requests = mockRequests({ 'GET /wiki-api/api/v1/pages/p1': answer });
  const r = await render(page, { ...app, messages, requests, helpers, locale: 'en', url: '/s/?id=p1', storage: memoryStorage() });
  await r.settle();
  return { ...r, requests };
}

test('a public page shows its text; what is not public is no link', async () => {
  const r = await show(open);
  expect(r.root.querySelector('h1')!.textContent).toBe('Open day');
  expect([...r.root.querySelectorAll('.wiki-text a')].map((a) => a.getAttribute('href'))).toEqual(['/s/p2', null, 'https://example.com/']);
  // nothing else of the app is asked for: a visitor is not signed in
  expect(r.requests.calls.map((c) => c.url)).toEqual(['/wiki-api/api/v1/pages/p1?md=tree']);
});

test('a page that is not public is not there', async () => {
  const r = await show({ status: 404, body: { code: 'not_found', message: 'no' } });
  expect(r.root.querySelector('[role=alert]')!.textContent).toBe(messages.en.wiki_publicNone);
});

test('an uploaded image is shown in a size that fits, and opens its original', async () => {
  const image = (url: string, alt = 'photo') => ({ type: 'image', url, alt, title: null });
  const [photo, linked, elsewhere] = ['/wiki-api/media/1/photo.jpg', '/wiki-api/media/2/logo.png', 'https://example.com/x.png'];
  const paragraph = { type: 'paragraph', children: [image(photo!), { type: 'link', url: 'https://example.com/', children: [image(linked!)] }, image(elsewhere!, 'elsewhere')] };
  const r = await show({ ...open, md: { body: { type: 'root', children: [paragraph] } } });
  const sized = (url: string, w: number) => `/wiki-api/img?url=${encodeURIComponent(url)}&w=${w}`;
  const images = () => [...r.root.querySelectorAll('.wiki-text img')];
  expect(images().map((i) => i.getAttribute('src'))).toEqual([sized(photo!, 960), sized(linked!, 960)]);
  expect([...r.root.querySelectorAll('.wiki-text source')].slice(0, 2).map((s) => s.getAttribute('srcset'))).toEqual([sized(photo!, 1920), sized(photo!, 1440)]);
  // (an image in a link goes where the link does; one from elsewhere is not asked for, its description stands there)
  expect(images().map((i) => i.closest('a')?.getAttribute('href'))).toEqual([photo, 'https://example.com/']);
  expect(r.root.querySelector('.wiki-text')!.textContent).toContain('elsewhere');
  expect(r.root.querySelectorAll('.wiki-text a a')).toHaveLength(0);

  // one that cannot be resized
  images()[0]!.dispatchEvent(new Event('error'));
  await r.settle();
  expect(images()[0]!.getAttribute('src')).toBe(photo);
  expect(images()[0]!.getAttribute('alt')).toBe('photo');
});
