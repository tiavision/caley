// @vitest-environment node
import { expect, test } from 'vitest';
import { byRank, rank, searchable, snippet, stemsOf, wanted, type Stem } from './sealed-search.ts';

const shown = (text: string, q: string, stem: Stem | null = null) =>
  snippet(text, wanted(q, stem), stem).map((p) => (p.hit ? `[${p.text}]` : p.text)).join('');
/** The titles of the pages `q` finds, the best first. */
const find = (pages: [string, string][], q: string, stem: Stem | null = null) =>
  pages.map(([title, text]) => ({ title, rank: rank(searchable(title, text, stem), wanted(q, stem)) }))
    .flatMap(({ title, rank }) => (rank ? [{ title, rank }] : [])).sort((a, b) => byRank(a.rank, b.rank)).map((p) => p.title);

test('a search result shows the words where they stand', () => {
  expect(shown('Take the Tram\nto Belém', ' tram belem ')).toBe('Take the [Tram] to [Belém]');
  expect(shown('Take the Tram to Bele\u0301m', 'belém')).toBe('Take the Tram to [Belém]');
  expect(shown('no such word', 'tram')).toBe('no such word');
  expect(shown('', 'tram')).toBe('');
  const long = shown(`${'before '.repeat(40)}tram ${'after '.repeat(60)}`, 'tram');
  expect(long).toMatch(/^…before .*\[tram\] after .*…$/);
  expect(long.length).toBeLessThan(200);
  // (folded, these are longer than they are written)
  expect(shown('İstanbul, Straße, tram', 'tram strasse')).toBe('İstanbul, [Straße], [tram]');
  expect(shown('a tram tramway', 'tram tramway')).toBe('a [tram] [tramway]');
});

test('accents and case do not matter, and parts of words are found, without a language', () => {
  const pages: [string, string][] = [['a', 'Köln'], ['b', 'Krankenhaus'], ['c', 'Lehrer']];
  expect(find(pages, 'KOLN')).toEqual(['a']);
  expect(find(pages, 'haus')).toEqual(['b']);
  expect(find(pages, 'Lehrerinnen')).toEqual([]);
});

test('other forms of a word are found in the language of the search', async () => {
  const stem = await stemsOf('german');
  const pages: [string, string][] = [['a', 'in Köln'], ['b', 'das Krankenhaus'], ['c', 'der Lehrer'], ['d', 'Rechnungsnummer']];
  for (const q of ['Koeln', 'Koln', 'köln', 'Koeln,']) expect(find(pages, q, stem)).toEqual(['a']);
  expect(find(pages, 'Häuser', stem)).toEqual(['b']);
  expect(find(pages, 'Lehrerinnen', stem)).toEqual(['c']);
  expect(find(pages, 'Rechnungen', stem)).toEqual(['d']);
  expect(find(pages, 'Lehrerinnen Koeln', stem)).toEqual([]);
  expect(shown('Zwei Häuser, ein Haus', 'Hauses', stem)).toBe('Zwei [Häuser], ein [Haus]');
});

test('the title first, then the word itself before its parts and forms, then how often', async () => {
  const stem = await stemsOf('german');
  expect(find([
    ['form', 'viele Häuser'], ['part', 'ein Krankenhaus'], ['once', 'das Haus'], ['made with it', 'ein Hausmeister'],
    ['often', 'Haus, Haus und Haus'], ['Haus', ''],
  ], 'Haus', stem)).toEqual(['Haus', 'often', 'once', 'form', 'part', 'made with it']);
});

test('every language SEARCH_MODE may name has its rules', async () => {
  // (backend/src/search.rs, LANGUAGES)
  for (const l of ['arabic', 'danish', 'dutch', 'english', 'finnish', 'french', 'german', 'greek', 'hungarian', 'italian', 'norwegian', 'portuguese', 'romanian', 'russian', 'spanish', 'swedish', 'tamil', 'turkish']) {
    expect((await stemsOf(l))?.('abc'), l).toBeTruthy();
  }
  for (const l of [null, 'klingon', 'constructor']) expect(await stemsOf(l)).toBeNull();
});
