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
