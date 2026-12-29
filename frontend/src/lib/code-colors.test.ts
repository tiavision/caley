import { expect, test } from 'vitest';
import * as md from '@tiaforge-ui/sinter-markdown';
import { colored, highlighter } from './code-colors.ts';
import { wikiCodeLanguages, wikiHasCode, wikiIsDiagram, wikiIsFormula } from './wiki.ts';

const kinds = (code: string, lang: string) => Object.fromEntries((highlighter(code, lang) ?? []).filter(([k]) => k).map(([k, t]) => [t, k]));

test('code in pieces: keywords, strings, comments, nothing lost', () => {
  const ts = "const a = 'x'; // why";
  expect(highlighter(ts, 'ts')!.map(([, t]) => t).join('')).toBe(ts);
  expect(kinds(ts, 'TS')).toMatchObject({ const: 'keyword', "'x'": 'string', '// why': 'comment' });
  expect(kinds('FROM node:22', 'dockerfile')).toMatchObject({ FROM: 'keyword' });
  expect(kinds('{ "a": 1 }', 'json')).toMatchObject({ '"a"': 'property', 1: 'number' });
});

test('a language not known stays plain', () => {
  expect(highlighter('x', 'klingon')).toBeNull();
  const doc = md.parse('```klingon\nx\n```');
  expect(colored(doc)).toBe(doc);
});

test('only a text with code in a named language needs the colours, also inside a list', () => {
  expect(wikiHasCode(md.parse('- step\n\n  ```sh\n  ls\n  ```'))).toBe(true);
  expect(wikiHasCode(md.parse('```\nplain\n```\n\n`inline`'))).toBe(false);
  expect(wikiHasCode(null)).toBe(false);
});

test('every language the editor offers is coloured', () => {
  const all = wikiCodeLanguages('').filter((l) => !wikiIsDiagram({ lang: l.value }) && !wikiIsFormula({ lang: l.value }));
  expect(all.flatMap((l) => [l.value, ...l.also ?? []]).filter((w) => highlighter('x', w) === null)).toEqual([]);
  expect(all.length).toBeGreaterThan(20);
  // (drawn by the server, which never sees an encrypted wiki's text)
  expect(wikiCodeLanguages('e.S1').some((l) => l.value === 'd2')).toBe(false);
});
