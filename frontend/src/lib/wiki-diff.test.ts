import { expect, test } from 'vitest';
import { parse, type MdNode } from '@tiaforge-ui/sinter-markdown';
import { changedBetween } from './wiki-diff.ts';
import { wikiCompared, wikiFormulas, type WikiMarked, type WikiPart } from './wiki.ts';

const page = (body: string, title = 'T', stage: string | null = null) => ({ title, body: wikiFormulas(parse(body))!, stage });
const compare = (a: string, b: string) => changedBetween(page(a), page(b), { ticked: 'ticked', unticked: 'unticked' });

/** A tree as text: [-removed-], {+added+}, the kind of each block in front. */
function show(n: MdNode): string {
  const c = n as unknown as WikiMarked & { children?: MdNode[]; alt?: string };
  const inside = () => (c.children ?? []).map(show).join('');
  const said = (s: string) => (c.changed === 'added' ? `{+${s}+}` : c.changed === 'removed' ? `[-${s}-]` : s);
  switch (n.type) {
    case 'text': return n.value;
    case 'inlineCode': return said(c.as === 'note' ? `(${n.value})` : c.as ? n.value : '`' + n.value + '`');
    case 'image': return said(`!${c.alt}`);
    case 'strong': return `**${inside()}**`;
    case 'link': return `<${inside()} ${n.url}>`;
    case 'code': return c.lines ? c.lines.map((l) => `${l.changed === 'added' ? '+' : l.changed ? '-' : ' '}${l.parts.map((p) => (p.hit ? `[${p.text}]` : p.text)).join('')}`).join('\n') : said(n.value);
    case 'listItem': return `• ${inside()}\n`;
    case 'tableRow': return `${n.children.map(show).join(' | ')}\n`;
    case 'heading': return `# ${inside()}`;
    default: return inside();
  }
}
const shown = (parts: WikiPart[]) => parts.map((p) => (p.folded ? `… ${p.doc.children.length}` : p.doc.children.map(show).join('\n').trim()));

test('the changed words of a paragraph are marked, neighbours as one change', () => {
  expect(shown(compare('The quick fox jumps over it.', 'The slow fox jumps over it.').parts)).toEqual(['The [-quick-]{+slow+} fox jumps over it.']);
  expect(shown(compare('We meet at the old town hall on Monday.', 'We meet at a new place on Monday.').parts)).toEqual(['We meet at [-the old town hall-]{+a new place+} on Monday.']);
});

test('formatting, links, code and formulas count as changes', () => {
  expect(shown(compare('This is important for us.', 'This is **important** for us.').parts)).toEqual(['This is [-important-]**{+important+}** for us.']);
  expect(shown(compare('See [the plan](https://a.example) now.', 'See [the plan](https://b.example) now.').parts))
    .toEqual(['See <[-the plan-] https://a.example><{+the plan+} https://b.example> now.']);
  expect(shown(compare('Run `a` and $`x`$ then.', 'Run `b` and $`y`$ then.').parts)).toEqual(['Run [-`a`-]{+`b`+} and [-`x`-]{+`y`+} then.']);
});

test('blocks put in, taken out and rewritten', () => {
  expect(shown(compare('One thing.\n\nTwo things.', 'One thing.\n\nSomething in between.\n\nTwo things.').parts)).toEqual(['One thing.\n{+Something in between.+}\nTwo things.']);
  expect(shown(compare('Alpha beta gamma.', 'Entirely other words.').parts)).toEqual(['[-Alpha beta gamma.-]\n{+Entirely other words.+}']);
  expect(shown(compare('', 'New.').parts)).toEqual(['{+New.+}']);
  expect(shown(compare('Gone.\n\n---', '').parts)).toEqual(['[-Gone.-]\n[-———-]']);
});

test('an item ticked, changed or put into a list; the unchanged rest of a long one is folded', () => {
  const items = (n: number, more = '') => Array.from({ length: n }, (_, i) => `- [ ] item number ${'abcdefghijklmnop'[i]}`).join('\n') + more;
  const ticked = compare(items(10), items(10).replace('[ ] item number a', '[x] item number a'));
  expect(shown(ticked.parts)).toEqual(['• item number a {+(ticked)+}\n• item number b', '… 1']);
  expect(shown(compare('- milk\n- bread', '- milk\n- butter\n- bread').parts)).toEqual(['• milk\n• {+butter+}\n• bread']);
  expect(shown(compare('- [x] a\n- [ ] b', '- [ ] a\n- [ ] b').parts)).toEqual(['• a {+(unticked)+}\n• b']);
  // a numbered list goes on with its numbers after what is folded
  const numbers = (end: string) => `${Array.from({ length: 8 }, (_, i) => `${i + 1}. step ${i}`).join('\n')}\n9. ${end}`;
  const last = compare(numbers('the end'), numbers('the real end')).parts.at(-1)!.doc.children[0]!;
  expect(last).toMatchObject({ type: 'list', start: 8 });
});

test('tables: a cell, a row, a column', () => {
  const head = '| Name | City |\n| --- | --- |\n';
  expect(shown(compare(`${head}| Ann | Rome |\n| Ben | Oslo |`, `${head}| Ann | Paris |\n| Ben | Oslo |`).parts)).toEqual(['Name | City\nAnn | [-Rome-]{+Paris+}\nBen | Oslo']);
  expect(shown(compare(`${head}| Ann | Rome |`, `${head}| Ann | Rome |\n| Cleo | Bern |`).parts)).toEqual(['Name | City\nAnn | Rome\n{+Cleo+} | {+Bern+}']);
  expect(shown(compare(`${head}| Ann | Rome |`, '| Name | Age | City |\n| --- | --- | --- |\n| Ann | 40 | Rome |').parts)).toEqual(['Name | {+Age+} | City\nAnn | {+40+} | Rome']);
});

test('code line by line, and pictures', () => {
  expect(shown(compare('```js\nlet a = 1;\nrun(a);\n```', '```js\nlet a = 2;\nrun(a);\n```').parts)).toEqual(['-let a = [1];\n+let a = [2];\n run(a);']);
  expect(shown(compare('![Beach|300](/a)', '![Beach|400](/a)').parts)).toEqual(['[-!Beach|300-]{+!Beach|400+}']);
});

test('what is far from a change is folded, a single block is not', () => {
  const text = (last: string) => ['a one', 'b two', 'c three', 'd four', last].join('\n\n');
  expect(shown(compare(text('end here now'), text('end here then')).parts)).toEqual(['… 3', 'd four\nend here [-now-]{+then+}']);
  expect(shown(compare('a one\n\nb two\n\nend here now', 'a one\n\nb two\n\nend here then').parts)).toEqual(['a one\nb two\nend here [-now-]{+then+}']);
});

test('title and status; nothing when all is the same', () => {
  const words = { ticked: '', unticked: '' };
  const c = changedBetween(page('x', 'Trip to Rome', 'open'), page('x', 'Trip to Paris'), words);
  expect(c.title).toEqual([{ text: 'Trip to ', changed: null }, { text: 'Rome', changed: 'removed' }, { text: 'Paris', changed: 'added' }]);
  expect(c).toMatchObject({ stage: { from: 'open', to: null }, parts: [], nothing: false });
  expect(compare('# A\n\nb', '# A\n\nb')).toMatchObject({ nothing: true, parts: [] });
});

test('a long page rewritten is compared in reasonable time', () => {
  const long = (w: string) => Array.from({ length: 400 }, (_, i) => `${w} ${i} ${'some words that are here '.repeat(20)}`).join('\n\n');
  const start = performance.now();
  expect(compare(long('before'), long('after')).parts.length).toBe(1);
  expect(performance.now() - start).toBeLessThan(5000);
});

test('which versions are compared: the one before, or any other, the older first', () => {
  const list = [{ rev: 7 }, { rev: 5 }, { rev: 2 }];
  expect(wikiCompared(list, 7, 0)).toEqual({ from: 5, to: 7 });
  expect(wikiCompared(list, 5, 7)).toEqual({ from: 5, to: 7 });
  expect(wikiCompared(list, 5, 5)).toEqual({ from: 2, to: 5 });
  expect(wikiCompared(list, 2, 0)).toBeNull();
  expect(wikiCompared([], 2, 0)).toBeNull();
});
