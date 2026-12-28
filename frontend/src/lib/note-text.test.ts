import { expect, test } from 'vitest';
import { noteHasFormat, noteLine } from './note-plain.ts';
import { noteDoc, noteForEditor, noteFromEditor } from './note-text.ts';

test('a line that ends in a note is a line break in the editor, and stored as the end of a line', () => {
  expect(noteForEditor('Bring:\nbread\nmilk\n\nThanks')).toBe('Bring:\\\nbread\\\nmilk\n\nThanks');
  expect(noteFromEditor('Bring:\\\nbread\\\nmilk\n\nThanks')).toBe('Bring:\nbread\nmilk\n\nThanks');
  expect(noteForEditor('- one\n  more\n- two\n\n> a\n> b')).toBe('- one\\\n  more\n- two\n\n> a\\\n> b');
});

test.each([
  '', 'One line', 'a\nb', 'a \nb', '- a\n- b', '1. a\n   b\n2. c', '# Title\nText\nmore', 'Title\n---\nText', '- [ ] a\n- [x] b\nlazy',
  '```\nmake \\\n  all\n```\nafter\nthat', '    code \\\n    more', '> a\n> b\n>\n> - c\n>   d', '| a | b |\n| --- | --- |\n| 1 | 2 |', 'a `b\nc` d\ne',
  '<b>Hi</b><br>\nthere\nyou', 'From: James <james@acme.example>\nDate: today\nSubject: *Hi*', '\n\n a\n  b\n\n\nc\n', 'a\r\nb', '-::~:~::~\nJoin: https://meet.example/a_b\n-::~:~::~',
])('a note goes into the editor and back as it was: %j', (note) => {
  expect(noteFromEditor(noteForEditor(note))).toBe(note);
});

test('code keeps its backslashes', () => {
  const note = '```\nmake \\\n  all\n```\n\nand\nso';
  expect(noteForEditor(note)).toBe('```\nmake \\\n  all\n```\n\nand\\\nso');
});

test('links lead out of the app and say where; images are not loaded', () => {
  const links = (text: string) => (noteDoc(text).children as any)[0].children.map((n: any) => (n.type === 'link' ? [n.url, n.children[0].value] : n.value));
  expect(links('[the plan](https://acme.example/plan)')).toEqual([['https://acme.example/plan', 'the plan']]);
  expect(links('https://acme.example/a')).toEqual([['https://acme.example/a', 'https://acme.example/a']]);
  expect(links('www.acme.example')).toEqual([['http://www.acme.example', 'www.acme.example']]);
  expect(links('[https://bank.example/login](https://evil.example)')).toEqual([['https://evil.example', 'https://evil.example']]);
  expect(links('[bank.example](https://bank.example@evil.example/)')).toEqual([['https://bank.example@evil.example/', 'https://bank.example@evil.example/']]);
  expect(links('[out](/logout)')).toEqual(['out']);
  expect(links('[out](//evil.example)')).toEqual(['out']);
  expect(links('![a cat](https://track.example/x.png)')).toEqual([['https://track.example/x.png', 'a cat']]);
});

test('plain text needs no parser, and a list shows a note in one line', () => {
  for (const t of ['Prepare the slides.', 'Bus leaves at 13:00.\nBring lunch - for 2 (or 3).']) expect(noteHasFormat(t)).toBe(false);
  for (const t of ['**a**', 'x\n- a', '1. a', '# a', '> a', 'see https://a.example', 'me@a.example', 'A\n---']) expect(noteHasFormat(t)).toBe(true);
  expect(noteLine('# Plan\n- [ ] **call** [Ann](https://a.example)\n- 5 \\* 3')).toBe('Plan call Ann 5 * 3');
});
