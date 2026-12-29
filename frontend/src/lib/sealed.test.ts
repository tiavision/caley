// @vitest-environment node
import { expect, test } from 'vitest';
import { importWikiKey, newSlug, newWikiKey, seal, sealHead, searchWords, snippet, unseal, unsealHead } from './sealed.ts';

test('a text opens only as what it was sealed as: its wiki, its page, its field, its key', async () => {
  const key = await importWikiKey(newWikiKey()), slug = newSlug();
  expect(slug).toMatch(/^[0-9a-f]{32}$/);
  const sealed = await seal(key, 'S', slug, 'body', 'Grüße 🔒');
  // what the server's model takes (backend/src/wiki/sealed.yaml), an empty text included
  expect(sealed).toMatch(/^1\.[A-Za-z0-9_-]{38,}$/);
  expect(await seal(key, 'S', slug, 'body', '')).toMatch(/^1\.[A-Za-z0-9_-]{38,}$/);
  expect(await seal(key, 'S', slug, 'body', 'Grüße 🔒')).not.toBe(sealed);
  expect(await unseal(key, 'S', slug, 'body', sealed)).toBe('Grüße 🔒');
  await expect(unseal(key, 'T', slug, 'body', sealed)).rejects.toThrow();
  await expect(unseal(key, 'S', newSlug(), 'body', sealed)).rejects.toThrow();
  await expect(unseal(key, 'S', slug, 'head', sealed)).rejects.toThrow();
  await expect(unseal(await importWikiKey(newWikiKey()), 'S', slug, 'body', sealed)).rejects.toThrow();
  await expect(unseal(key, 'S', slug, 'body', sealed.replace('1.', '2.'))).rejects.toThrow('version');
  const at = 30, other = sealed[at] === 'A' ? 'B' : 'A';
  await expect(unseal(key, 'S', slug, 'body', sealed.slice(0, at) + other + sealed.slice(at + 1))).rejects.toThrow();
});

test('a head is a title and a status', async () => {
  const key = await importWikiKey(newWikiKey());
  for (const stage of ['open', null]) {
    expect(await unsealHead(key, 'S', 'p', await sealHead(key, 'S', 'p', { title: 'Lisbon', stage }))).toEqual({ title: 'Lisbon', stage });
  }
});

test('a search result shows the words where they stand', () => {
  const shown = (text: string, q: string) => snippet(text, searchWords(q)).map((p) => (p.hit ? `[${p.text}]` : p.text)).join('');
  expect(shown('Take the Tram\nto Belém', ' tram belém ')).toBe('Take the [Tram] to [Belém]');
  expect(shown('no such word', 'tram')).toBe('no such word');
  expect(shown('', 'tram')).toBe('');
  const long = shown(`${'before '.repeat(40)}tram ${'after '.repeat(60)}`, 'tram');
  expect(long).toMatch(/^…before .*\[tram\] after .*…$/);
  expect(long.length).toBeLessThan(200);
  // (lower case is longer than the text here)
  expect(shown('İstanbul tram', 'tram')).toBe('İstanbul tram');
});
