import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { drawD2 } from './d2.ts';

const asked: { url: string; body: unknown }[] = [];
let answer: Response;

beforeEach(() => {
  asked.length = 0;
  vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
    asked.push({ url, body: JSON.parse(init.body as string) });
    return answer;
  });
  // (jsdom decodes no images)
  HTMLImageElement.prototype.decode = async () => {};
});
afterEach(() => vi.unstubAllGlobals());

test('a drawing is an image, with its size and its labels', async () => {
  const svg = '<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><script>alert(1)</script><image href="https://example.com/i.png"/><image href="data:image/png;base64,AA=="/><text>a &amp; b</text><text> </text><text>c#</text></svg>';
  answer = Response.json({ svg, line: 0 });
  const drawn = await drawD2('a -> b', { dark: true });
  if (!('image' in drawn)) throw new Error('not drawn');
  expect([drawn.image.width, drawn.image.height, drawn.image.alt]).toEqual([120, 80, 'a & b, c#']);
  expect(decodeURIComponent(drawn.image.src)).toBe(`data:image/svg+xml,${svg.replace('<image href="https://example.com/i.png"/>', '')}`);
  expect(asked).toEqual([{ url: '/api/diagram', body: { text: 'a -> b', dark: true } }]);
});

test('a visitor names the public page', async () => {
  answer = Response.json({ mistake: 'maps must be terminated with }', line: 2 });
  expect(await drawD2('a\nb: {', { page: 'p1' })).toEqual({ mistake: 'maps must be terminated with }', line: 2 });
  expect(asked).toEqual([{ url: '/api/public/diagram', body: { text: 'a\nb: {', dark: false, page: 'p1' } }]);
});

test('a server that cannot draw is no mistake of the text', async () => {
  answer = Response.json({ error: 'unavailable' }, { status: 503 });
  await expect(drawD2('a')).rejects.toThrow('503');
});
