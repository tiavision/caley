// Replies as they are sent and kept: the original mail as it is, its inline images as parts, the text formatted.
import { expect, test } from 'vitest';
import { composeDraft, type Identity } from '../lib/mail.ts';
import { original, saveDraft, send, type ReaderBody } from './mail.ts';

const identities = [{ identity_id: 'i1', account_id: 'work', name: 'Me', email: 'me@example.com', is_default: true, sort_order: 0 } as Identity];

test('a reply goes out with the original as it is, its inline images as parts, and the text formatted', async () => {
  const b = { html: '<style>p{color:#c00}</style><p>Hello <img src="cid:logo@x"></p>', mode: 'html', parts: [{ kind: 'html', depth: 0, opened: false, html: '' }], forwardCids: null } as unknown as ReaderBody;
  const html = await original(b);
  expect(html).toMatch(/<p style="color:#c00"[^>]*>Hello <img src="cid:logo@x"/);
  expect(await original({ ...b, mode: 'text' } as ReaderBody)).toBeNull();
  expect(await original({ ...b, forwardCids: { 'logo@x': 'data:image/png;base64,iVBORw0KGgo=' } } as ReaderBody)).toContain('src="data:image/png;base64,iVBORw0KGgo="');

  let raw = '';
  const ctx = { request: async (_url: string, init: { body: FormData }) => { raw = await (init.body.get('raw_mime') as Blob).text(); return { mailbox: 'Drafts', message_id: 'd@x' }; } } as unknown as Parameters<typeof send>[3];
  const reply = { ...composeDraft('new', null, identities), to: 'bob@example.com', body: 'Hi **Bob**', originalHtml: '<p>Hello <img src="data:image/png;base64,iVBORw0KGgo="></p>', originalText: '\n\n> Hello' };
  await send(reply, identities, false, ctx);
  expect(raw).toContain('Hi Bob\r\n\r\n> Hello');
  expect(raw).toContain('<strong>Bob</strong>');
  expect(raw).not.toContain('data-caley');
  const cid = /src=3D"cid:([^"]+)"/.exec(raw.replace(/=\r\n/g, ''))![1];
  expect(raw).toContain(`Content-ID: <${cid}>`);
  expect(raw).toContain('iVBORw0KGgo=');
  await saveDraft(reply, identities, ctx);
  expect(raw).toContain('data-caley-text');
  await send({ ...reply, body: 'Hi', originalHtml: null }, identities, false, ctx);
  expect(raw).not.toContain('text/html');
});

test('nothing the sender wrote becomes markup or a style of the reply', async () => {
  const quoted = async (html: string) => {
    const out = (await original({ html, mode: 'html', parts: [{ kind: 'html', depth: 0, opened: false, html: '' }], forwardCids: null } as unknown as ReaderBody))!;
    return new DOMParser().parseFromString(out, 'text/html');
  };
  // the address that stands for an inline image meanwhile, written by the sender: in the text, a link, an image
  const doc = await quoted('<p>https://cid.invalid/%3Cstyle%3E*%7Bcolor:red%7D%3C/style%3E <a href="https://cid.invalid/%22%3E%3Cscript%3E1%3C/script%3E">x</a><img src="https://cid.invalid/%"><img src=\'cid:a"onerror="1\'></p>');
  expect(doc.querySelector('style, script, [onerror]')).toBeNull();
  expect(doc.querySelector('a')!.getAttribute('href')).toBe('https://cid.invalid/%22%3E%3Cscript%3E1%3C/script%3E');
  expect(doc.querySelectorAll('img')[1]!.getAttribute('src')).toBe('cid:a"onerror="1');
  // an address that would end the quotes it stands in
  const style = (await quoted(`<div style="background-image:url(&quot;https://x.example/a');position:fixed;inset:0;(&quot;);width:200px;height:50px">x</div>`)).querySelector('div')!.getAttribute('style')!;
  expect(style).toContain("url('https://x.example/a%27%29;position:fixed;inset:0;%28')");
  expect(style.replace(/url\('[^']*'\)/, '')).not.toContain('position:fixed');
});
