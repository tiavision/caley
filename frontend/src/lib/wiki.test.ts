import { expect, test } from 'vitest';
import { parse } from '@tiaforge-ui/sinter-markdown';
import { wikiImageSize, wikiSteady, wikiTasks, wikiTickAdded, wikiTickDone, wikiTicked, wikiTickedText, wikiUnticked, wikiTemplates, wikiTemplatesPage, wikiAmongTemplates, wikiPublicLink, wikiSpace, wikiWritable, wikiConflict, wikiDidDays, wikiDidNames, wikiDids, wikiDropRefused, wikiFileInsert, wikiHref, wikiImage, wikiImageLinked, wikiImageShown, wikiLastIn, wikiLeaves, wikiLinkHref, wikiMovePlan, wikiPageLink, wikiPathAfter, wikiSubtree, type WikiLogged, type WikiNode } from './wiki.ts';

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

test('only pictures of the wiki are asked for', () => {
  for (const url of ['/wiki-api/media/1/a%20b.jpg', 'data:image/png;base64,AA']) expect(wikiImageShown(url), url).toBe(true);
  for (const url of [
    '/api/agents/request?client_id=https://evil.example/what-it-read', '/api/email/autodiscover?email=a@what-it-read.evil.example',
    '/api/email/proxy-image?url=https://evil.example/x', '/wiki-api/media/../../api/x', '/wiki-api/media/%2e%2E/api/x', '/wiki-api/media/1/a.jpg?x',
    '//evil.example/wiki-api/media/1/a.jpg', 'https://evil.example/a.jpg', 'api/x', '',
  ]) expect(wikiImageShown(url), url).toBe(false);
});

test('how wide an image is shown is read as the editor writes it', () => {
  const cases: [string, string, number | null][] = [['Beach|300', 'Beach', 300], ['Beach', 'Beach', null], ['|80', '', 80], ['a|b|640x480', 'a|b', 640],
    ['Beach|0', 'Beach|0', null], ['Beach|x', 'Beach|x', null], ['a\nb|20', 'a\nb', 20]];
  for (const [text, alt, width] of cases) expect(wikiImageSize(text)).toEqual({ alt, width });
});

test('an uploaded image is asked for in a size, one from elsewhere is not', () => {
  expect(wikiImage('/wiki-api/media/1/a%20b.jpg', 960)).toBe('/wiki-api/img?url=%2Fwiki-api%2Fmedia%2F1%2Fa%2520b.jpg&w=960');
  expect(wikiImage('https://example.com/wiki-api/media/1/a.jpg', 960)).toBeNull();
  const doc = parse('![a](/a.jpg)\n\n- [**![b](/b.jpg)**](https://example.com/)');
  expect(['/a.jpg', '/b.jpg', '/c.jpg'].map((u) => wikiImageLinked(doc, u))).toEqual([false, true, false]);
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

const checklist = (source: string) => wikiTasks(parse(source));

test('a tick changes its own brackets only', () => {
  const page = '# [ ] no\n\nText [ ] here, `[ ] code`.\n\n```\n- [ ] in code\n```\n\n- [ ] A [link](entry:x)\n  1. [x] below\n- plain\n\n> * [ ] quoted\r\n';
  expect(checklist(page)).toEqual([{ text: 'A link', checked: false }, { text: 'below', checked: true }, { text: 'quoted', checked: false }]);
  expect(wikiTickedText(page, { index: 0, text: 'A link', checked: true }, parse)).toBe(page.replace('- [ ] A', '- [x] A'));
  expect(wikiTickedText(page, { index: 1, text: 'below', checked: false }, parse)).toBe(page.replace('[x] below', '[ ] below'));
  expect(wikiTickedText(page, { index: 2, text: 'quoted', checked: true }, parse)).toBe(page.replace('[ ] quoted', '[x] quoted'));
  // ticked already
  expect(wikiTickedText(page, { index: 1, text: 'below', checked: true }, parse)).toBe(page);
});

test('a tick finds its item in a page changed meanwhile, or none', () => {
  const page = '- [ ] new\n- [ ] a\n- [ ] twice\n- [ ] twice\n';
  expect(wikiTickedText(page, { index: 0, text: 'a', checked: true }, parse)).toBe(page.replace('[ ] a', '[x] a'));
  expect(wikiTickedText(page, { index: 0, text: 'gone', checked: true }, parse)).toBeNull();
  expect(wikiTickedText(page, { index: 1, text: 'twice', checked: true }, parse)).toBeNull();
});

test('a tick is shown until the page is there with it', () => {
  const doc = parse('- [ ] a\n- [ ] b');
  const a = { index: 0, text: 'a', checked: true };
  let ticks = wikiTickAdded([], 'p', a);
  const shown = (rev: number, id = 'p') => wikiTicked(wikiTasks(doc), id, rev, ticks).map((t) => t.checked);
  expect(shown(3)).toEqual([true, false]);
  expect(shown(3, 'other')).toEqual([false, false]);
  ticks = wikiTickDone(ticks, a, 4);
  expect(shown(3)).toEqual([true, false]);
  expect(shown(4)).toEqual([false, false]);
  // one that could not be saved goes
  expect(wikiTickDone(wikiTickAdded([], 'p', a), a, null)).toEqual([]);
  // unticked again before the first was saved
  const both = wikiTickAdded(wikiTickAdded([], 'p', a), 'p', { ...a, checked: false });
  expect(wikiTickDone(both, a, 4)).toEqual([{ ...a, checked: false, id: 'p', rev: null }]);
});

test('a page is drawn anew when its text changed, not for a tick', () => {
  const doc = parse('- [ ] a');
  expect(wikiSteady(doc)).toBe(doc);
  expect(wikiSteady(parse('- [x] a'))).toBe(doc);
  const other = parse('- [x] b');
  expect(wikiSteady(other)).toBe(other);
});

test('the templates are the pages directly below the top-level page of that address', () => {
  const at = (id: string, slug: string, parent: string | null = null): WikiNode => ({ id, title: id, slug, path: slug, parent_id: parent, depth: parent ? 2 : 1, children: 0 });
  const pages = [at('h', 'home'), at('x', 'templates', 'h'), at('y', 'no', 'x'), at('v', 'vorlagen'), at('a', 'trip', 'v'), at('b', 'below', 'a'), at('c', 'talk', 'v')];
  expect(wikiTemplates(pages).map((n) => n.id)).toEqual(['a', 'c']);
  expect(wikiTemplatesPage(pages)).toBe('v');
  expect(['h', 'x', 'v', 'a', 'b'].map((id) => wikiAmongTemplates(pages, id))).toEqual([false, false, true, true, true]);
  expect([wikiTemplates(pages.slice(0, 3)), wikiTemplatesPage(pages.slice(0, 3))]).toEqual([[], '']);
});

test('a template has nothing ticked, and the rest of its text as it was', () => {
  expect(wikiUnticked('- [x] a\n- [ ] b\n  - [X] c\n\n`- [x] d`\n', parse)).toBe('- [ ] a\n- [ ] b\n  - [ ] c\n\n`- [x] d`\n');
});

test('the log of changes as what people did: by publishing and deleting alone, which readers get too', () => {
  let seq = 0;
  const log = (op: string, id: string, rev: number, more: Partial<WikiLogged> = {}): WikiLogged =>
    ({ seq: ++seq, at: `2026-12-05T10:${String(seq).padStart(2, '0')}:00`, op, id, title: id.toUpperCase(), path: id, old_path: null, rev, by: 'u1', by_name: 'Ana', exists: true, ...more });
  const all = [
    log('create', 'a', 1), log('publish', 'a', 1), log('update', 'a', 2), log('publish', 'a', 2), log('publish', 'a', 3), log('publish', 'b', 7, { by_name: null }),
    log('publish', 'a', 4, { by_name: 'Ben' }), log('publish', 'a', 5, { path: 'b/a', old_path: 'a' }), log('publish', 'a', 5, { path: 'b/a' }),
    log('publish', 'a', 6, { path: 'b/c', old_path: 'b/a' }), log('delete', 'a', 6, { path: 'b/c' }), log('publish', 'a', 7, { path: 'b/c', at: '2026-12-06T09:00:00' }),
  ];
  // (newest first, as the server gives them)
  const dids = wikiDids([...all].reverse());
  expect(dids.map((c) => [c.did, c.id, c.name, c.times, c.from, c.rev])).toEqual([
    ['restored', 'a', 'Ana', 1, 7, 7], ['deleted', 'a', 'Ana', 1, 6, 6], ['renamed', 'a', 'Ana', 1, 6, 6], ['moved', 'a', 'Ana', 1, 5, 5],
    ['changed', 'a', 'Ben', 1, 4, 4], ['changed', 'b', 'u1', 1, 7, 7], ['changed', 'a', 'Ana', 2, 2, 3], ['created', 'a', 'Ana', 1, 1, 1],
  ]);
  expect(wikiDidDays(dids).map((d) => d.items.length)).toEqual([1, 7]);
  expect([wikiDidNames(dids, false), wikiDidNames(dids.slice(0, 2), false), wikiDidNames(dids.slice(0, 2), true)]).toEqual([true, false, true]);
});
