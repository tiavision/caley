import { parse } from '@tiavision/sinter-mail';
import { expect, test } from 'vitest';
import { mailBody, originalHtml, textAsHtml, signedBody } from './mail-format.ts';
import { draftFromHtml, draftHtml } from './mail-html.ts';
import { m } from '@tiaforge-ui/sinter/messages';
import { withoutPicture, withoutPictures } from './mail-pictures.ts';
import { mailTemplateName, pageForMail, textAsMarkdown } from './mail-text.ts';

test('a formatted mail is sent as HTML and reads well as plain text', () => {
  const body = mailBody('## Hello\n\nThank you for *your* **mail**,\\\nsee [our site](https://x.example/a?b&c).\n\n- one\n- two\n  1. a\n  2. b\n\n> said\n\n| a | b |\n|---|--:|\n| 1 | 2 |\n');
  expect(body.plain).toBe(false);
  expect(body.text).toBe([
    'Hello', 'Thank you for your mail,\nsee our site (https://x.example/a?b&c).', '- one\n- two\n  1. a\n  2. b', '> said', 'a | b\n1 | 2',
  ].join('\n\n'));
  const doc = new DOMParser().parseFromString(body.html, 'text/html');
  expect(doc.querySelector('a')!.getAttribute('href')).toBe('https://x.example/a?b&c');
  expect(doc.querySelector('ul > li > ol')!.children.length).toBe(2);
  expect(doc.querySelector('td + td')!.getAttribute('style')).toContain('text-align:right');
});

test('what others wrote stays text, and links into Caley or to a script are none', () => {
  const { html } = mailBody('<img src=x onerror=alert(1)> [a](/wiki/?path=x) [b](entry:1~p) [c](javascript:alert(1)) ![d](/wiki-api/media/1/l.png)');
  const doc = new DOMParser().parseFromString(html, 'text/html');
  expect(doc.querySelector('img, a, script')).toBeNull();
  expect(doc.body.textContent).toContain('<img src=x onerror=alert(1)> a b');
});

test('a picture of the mail is shown, as wide as chosen; any other is what it shows, in words', () => {
  const { html, text, plain } = mailBody('![A "boat"|300](cid:1@caley.local)\n\n![](cid:2@caley.local)\n\n![else](cid:3@caley.local)', new Set(['1@caley.local', '2@caley.local']));
  const imgs = [...new DOMParser().parseFromString(html, 'text/html').querySelectorAll('img')];
  expect(imgs.map((i) => [i.getAttribute('src'), i.alt, i.getAttribute('width')])).toEqual([['cid:1@caley.local', 'A "boat"', '300'], ['cid:2@caley.local', '', null]]);
  expect(text).toBe(`[A "boat"]\n\n[${m.mail_picture()}]\n\nelse`);
  expect(plain).toBe(false);
});

test('a picture is taken out of the text as the editor wrote it', () => {
  const body = 'a ![x \\] y|20](https://x.example/a.png?b=(1) "t") b\n\n![](cid:1@caley.local)';
  expect(withoutPicture(body, 'https://x.example/a.png?b=(1)')).toBe('a  b\n\n![](cid:1@caley.local)');
  expect(withoutPictures(body).trim()).toBe(body.split('\n')[0]);
});

test('a mail without formatting needs no HTML', () => {
  expect(mailBody('Hi,\n\nsee <https://x.example/>.\n\n> said').plain).toBe(true);
  expect(mailBody('').plain).toBe(true);
  expect(mailBody('see [here](https://x.example/)').plain).toBe(false);
});

test('plain text, quotes in quotes included, comes back as it was', () => {
  const text = 'Hi *you*,\n1. no list\n\n# no heading, see https://x.example/a_b.\n\n> Date: today\n>\n> <b>one</b>\n>\n> > two\n\nBye\nTia';
  const body = mailBody(textAsMarkdown(text));
  expect(body).toMatchObject({ text, plain: true });
  expect(new DOMParser().parseFromString(textAsHtml(text), 'text/html').querySelector('blockquote blockquote')!.textContent!.trim()).toBe('two');
});

test('the original mail keeps its look without its stylesheet, and its scripts are gone', async () => {
  const html = originalHtml(await parse(`<html><head><style>.a{color:#c00;padding:4px} @media (prefers-color-scheme: dark){.a{color:#fff}}</style></head>
    <body bgcolor="#eeeeee"><p class="a" onclick="x()">Hi "you" &lt;there&gt;</p><script>x()</script><img src="https://img.example/a.png?x=1&amp;y=2" width="40" height="20"></body></html>`, { images: 'allow' }));
  const doc = new DOMParser().parseFromString(html, 'text/html');
  expect(doc.querySelector('p')!.getAttribute('style')).toMatch(/color:#c00/);
  expect(html).not.toMatch(/light-dark|script|onclick|class=/);
  expect((doc.body.firstElementChild as HTMLElement).getAttribute('style')).toContain('background-color');
  expect(doc.querySelector('img')!.getAttribute('src')).toBe('https://img.example/a.png?x=1&y=2');
  expect(doc.querySelector('p')!.textContent).toBe('Hi "you" <there>');
});

test('a draft kept in the Drafts folder is found as it was, unless another program changed it', () => {
  const asHtml = (md: string, signature = '') => signedBody(md, signature).html;
  const read = (html: string) => draftFromHtml(html, asHtml, textAsHtml);
  const rich = { body: 'Say **"hi"**\n\n- <b>', signature: '**Tia** "x"\nHere', originalHtml: '<blockquote><p>Hello</p></blockquote>', originalText: '\n\n> Hello' };
  const kept = draftHtml(rich, asHtml(rich.body, rich.signature), rich.originalHtml);
  expect(read(kept)).toEqual(rich);
  expect(read(kept.replace('<strong>', '<strong>oh '))).toBeNull();
  const plain = { body: 'Hi', signature: '', originalHtml: null, originalText: '\n\n> Hello' };
  expect(read(draftHtml(plain, asHtml('Hi'), textAsHtml(plain.originalText)))).toEqual(plain);
  const none = { body: '', signature: '', originalHtml: null, originalText: null };
  expect(read(draftHtml(none, '', ''))).toEqual(none);
  expect(read('<p>Hello</p>')).toBeNull();
});

test('the signature goes below the text, its lines as they are, whatever the text leaves open', () => {
  expect(signedBody('Hi', 'Tia\nHere')).toEqual({ text: 'Hi\n\nTia\nHere', html: '<p style="margin:0 0 1em">Hi</p>\n<p style="margin:0 0 1em">Tia<br>\nHere</p>', plain: true });
  expect(signedBody('Hi', '')).toEqual(mailBody('Hi'));
  expect(signedBody('', 'Tia').text).toBe('Tia');
  expect(signedBody('Hi', '**Tia**').plain).toBe(false);
  expect(signedBody('```\ncode', '**Tia**').html).toContain('</pre>\n<p style="margin:0 0 1em"><strong>Tia</strong>');
});

test('a wiki page as a mail\'s text: no images, no links into Caley', () => {
  expect(pageForMail('Hi **you** ![logo](/wiki-api/media/1/l.png), [page](entry:1~p), [mail](/mail/?mid=x), [site](https://x.example)\n')).toBe('Hi **you** , page, mail, [site](https://x.example)');
  expect(mailTemplateName('Re: AW: Offer: Rust')).toBe('Offer: Rust');
});
