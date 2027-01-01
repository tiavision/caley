// Replies as they are sent and kept: the original mail as it is, its inline images as parts, the text formatted.
import { expect, test, vi } from 'vitest';
import { composeDraft, forwardDraft, type Identity } from '../lib/mail.ts';
import { editDraft, forwardFiles, original, place, saveDraft, send, type ReaderBody } from './mail.ts';
import type { Message } from '../lib/mail.ts';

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

test('a picture put into the text is a part of the mail there, and a kept draft is opened with it', async () => {
  const png = Uint8Array.from(atob('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=='), (c) => c.charCodeAt(0));
  const placed: (string | null)[] = [];
  document.body.innerHTML = '<div id="email-text"><div data-rt-editor></div></div>';
  document.querySelector('[data-rt-editor]')!.addEventListener('rt-place', (e) => { placed.push((e as CustomEvent).detail.markdown); e.preventDefault(); });
  vi.stubGlobal('createImageBitmap', async () => ({ width: 1600, close() {} }));
  const pdf = new File(['%PDF-1.7'], 'a.pdf', { type: 'application/pdf' });
  const took = await place({ files: [{ id: '1', file: new File([png], 'shot.png', { type: 'text/plain' }) }, { id: '2', file: pdf }] });
  expect(took).toMatchObject({ files: [pdf], failed: false });
  const [{ cid, file }] = took.pictures;
  expect(file.type).toBe('image/png');
  expect(placed).toEqual([`![|800](cid:${cid})`, null]);

  let raw = '';
  const ctx = { request: async (_url: string, init: { body: FormData }) => { raw = await (init.body.get('raw_mime') as Blob).text(); return null; } } as unknown as Parameters<typeof send>[3];
  const draft = { ...composeDraft('new', null, identities), to: 'bob@example.com', body: `Look:\n\n${placed[0]}`, pictures: [...took.pictures, { cid: 'gone@caley.local', file }] };
  await send(draft, identities, false, ctx);
  expect(raw).toContain(`Content-Type: image/png; name="shot.png"\r\nContent-Transfer-Encoding: base64\r\nContent-ID: <${cid}>\r\nContent-Disposition: inline; filename="shot.png"`);
  expect(raw).not.toContain('gone@caley.local');

  await saveDraft(draft, identities, ctx);
  const html = /Content-Type: text\/html[^]*?\r\n\r\n([^]*?)\r\n------/.exec(raw)![1].replace(/=\r\n/g, '').replace(/=([0-9A-F]{2})/g, (_, h) => String.fromCharCode(parseInt(h, 16)));
  const msg = { account_id: 'work', mailbox: 'Drafts', uid: 1, to: [], cc: [], attachments: [{ filename: 'shot.png', content_type: 'image/png', size: 1, content_id: cid }], from_address: 'me@example.com', message_id: 'd@x' } as unknown as Message;
  const fetched = vi.spyOn(globalThis, 'fetch').mockImplementation(async () => new Response(png, { headers: { 'content-type': 'image/png' } }));
  const back = await editDraft(msg, { text: '', html }, identities);
  expect(back).toMatchObject({ body: draft.body, files: [], pictures: [{ cid }] });
  expect(back.pictures[0].file.name).toBe('shot.png');
  // another program gave the picture another name: no longer the draft from here
  expect((await editDraft(msg, { text: 'x', html: html.replace(`src="cid:${cid}`, 'src="cid:else') }, identities)).body).toBe('x');
  // a picture that does not load is no reason to lose it
  fetched.mockImplementation(async () => new Response('', { status: 500 }));
  await expect(editDraft(msg, { text: '', html }, identities)).rejects.toThrow();
  fetched.mockRestore();
  vi.unstubAllGlobals();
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

test('a forward says which attachments it lacks, a draft that lacks one is not opened, and the original is named to the server alone', async () => {
  const att = (filename: string) => ({ filename, content_type: 'application/pdf', size: 1, content_id: null });
  const msg = { account_id: 'work', mailbox: 'INBOX', uid: 1, to: [], cc: [], subject: 'Plans', attachments: [att('a.pdf'), att('b.pdf')], message_id: 'orig@x' } as unknown as Message;
  const fetched = vi.spyOn(globalThis, 'fetch').mockImplementation(async (url) => new Response('x', { status: String(url).endsWith('b.pdf') ? 404 : 200 }));
  const got = await forwardFiles(msg, null);
  expect([got.files.map((f) => f.name), got.missing]).toEqual([['a.pdf'], ['b.pdf']]);
  const draft = forwardDraft(msg, null, identities, got.html, got.files, got.missing);
  expect(draft).toMatchObject({ forwards: 'orig@x', in_reply_to: null });
  expect(draft.notice).toBeTruthy();
  await expect(editDraft(msg, { text: '' }, identities)).rejects.toThrow();
  fetched.mockRestore();

  let form = new FormData();
  const ctx = { request: async (_url: string, init: { body: FormData }) => { form = init.body; return null; } } as unknown as Parameters<typeof send>[3];
  const raw = async () => (form.get('raw_mime') as Blob).text();
  await send({ ...draft, to: 'bob@example.com' }, identities, false, ctx);
  expect(form.get('forwards')).toBe('orig@x');
  expect(await raw()).not.toContain('orig@x');
  await saveDraft(draft, identities, ctx);
  expect(await raw()).toContain('X-Forwarded-Message-Id: <orig@x>\r\n');
});
