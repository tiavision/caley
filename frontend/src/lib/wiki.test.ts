import { expect, test } from 'vitest';
import { wikiPublicLink, wikiSpace, wikiWritable, wikiConflict, wikiDropRefused, wikiFileInsert, wikiHref, wikiLastIn, wikiLeaves, wikiLinkHref, wikiMovePlan, wikiPageLink, wikiPathAfter, wikiSubtree, type WikiNode } from './wiki.ts';

const n = (id: string, path: string, parent: string | null, children = 0): WikiNode =>
  ({ id, title: id.toUpperCase(), slug: path.split('/').pop()!, path, parent_id: parent, depth: path.split('/').length, children });
const tree = [n('a', 'a', null, 2), n('b', 'a/b', 'a', 1), n('c', 'a/b/c', 'b'), n('d', 'a/d', 'a'), n('e', 'e', null)];

test('addresses', () => {
  expect(wikiHref('a/b', '')).toBe('/wiki/?path=a/b');
  expect(wikiHref('a', '', 'x & y')).toBe('/wiki/?path=a&q=x+%26+y');
  expect(wikiHref(null, '')).toBe('/wiki/');
  expect(wikiHref('a/b', 'S1', 'x')).toBe('/wiki/?space=S1&path=a/b&q=x');
  expect(wikiLinkHref('/wiki/?space=home&path=a/b')).toBe('/wiki/?path=a/b');
  expect(wikiLinkHref('/wiki/?space=S1&path=a/b')).toBe('/wiki/?space=S1&path=a/b');
  expect(wikiPublicLink('#missing')).toBeNull();
  expect(wikiPublicLink('/s/x1')).toBe('/s/x1');
  expect(wikiLinkHref('entry:1')).toBeNull();
  expect(wikiLinkHref('#missing')).toBe('#missing');
});

test('whose wiki it is, and who writes there', () => {
  const spaces = [{ id: 'home', name: '', personal: true, role: 'owner' as const }, { id: 'S1', name: 'Family', personal: false, role: 'viewer' as const }, { id: 'S2', name: 'Club', personal: false, role: 'editor' as const }];
  expect(wikiSpace(spaces, '')?.id).toBe('home');
  expect(wikiSpace(spaces, 'S1')?.name).toBe('Family');
  expect(wikiSpace(spaces, 'S3')).toBeNull();
  expect(['', 'S1', 'S2', 'S3'].map((s) => wikiWritable(spaces, s))).toEqual([true, false, true, false]);
});

test('where a page may go', () => {
  expect(wikiSubtree(tree, 'a')).toEqual(['a', 'b', 'c', 'd']);
  expect(wikiDropRefused(tree, 'b', 'c')).toBe(true);
  expect(wikiDropRefused(tree, 'b', 'b')).toBe(true);
  expect(wikiDropRefused(tree, 'b', 'a')).toBe(true);
  expect(wikiDropRefused(tree, 'b', 'e')).toBe(false);
  expect(wikiDropRefused(tree, 'b', '')).toBe(false);
  expect(wikiDropRefused(tree, 'a', '')).toBe(true);
  expect(wikiMovePlan(tree, 'd')).toMatchObject({ parent: 'a', after: 'b' });
  expect(wikiLastIn(tree, 'e', 'a')).toMatchObject({ parent: 'a', after: 'd' });
});

test('the page shown follows a move of it or of a page above', () => {
  const moved = { from: 'a/b', to: 'e/b' };
  expect(wikiPathAfter('a/b/c', moved)).toBe('e/b/c');
  expect(wikiPathAfter('a/b', moved)).toBe('e/b');
  expect(wikiPathAfter('a/bc', moved)).toBe('a/bc');
});

test('what goes in at the cursor', () => {
  expect(wikiPageLink({ ...tree[0]!, title: 'A [b]' })).toBe('[A \\[b\\]](entry:a)');
  const file = { url: '/wiki-api/media/1/x.png', filename: 'x.png', alt: '', mime_type: 'image/png' };
  expect(wikiFileInsert(file)).toEqual({ text: '![x](/wiki-api/media/1/x.png)', block: true });
  expect(wikiFileInsert({ ...file, filename: 'x.pdf', mime_type: 'application/pdf' })).toEqual({ text: '[x.pdf](/wiki-api/media/1/x.png)', block: false });
});

test('only a stale revision is a conflict', () => {
  expect(wikiConflict({ status: 409, body: { code: 'conflict', current: { rev: 4 } } })).toEqual({ rev: 4 });
  expect(wikiConflict({ status: 409, body: { code: 'has_children' } })).toBeNull();
  expect(wikiConflict({ status: 500, body: null })).toBeNull();
});

test('leaving the page is another page, not a dialog\'s entry or a search', () => {
  const from = 'http://x/en/wiki/?path=a';
  expect(wikiLeaves({ from, to: from })).toBe(false);
  expect(wikiLeaves({ from, to: `${from}&q=tram` })).toBe(false);
  expect(wikiLeaves({ from, to: 'http://x/en/wiki/?path=b' })).toBe(true);
  expect(wikiLeaves({ from, to: 'http://x/en/wiki/' })).toBe(true);
  expect(wikiLeaves({ from, to: 'http://x/en/wiki/?space=S1&path=a' })).toBe(true);
  expect(wikiLeaves({ from, to: 'http://x/en/mail/' })).toBe(true);
});
