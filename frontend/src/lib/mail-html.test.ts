import { describe, expect, it } from 'vitest';
import { parse } from '@tiavision/sinter-mail';
import type { Body, Element, Node } from '@tiavision/sinter-mail';
import { cidReferencesFromHtml, ownLayout, withInlineImages } from './mail-html.ts';
import { bodyImages } from './mail.ts';

const ref = { account_id: 'acct 1', mailbox: 'INBOX/Receipts', uid: 42 };

function elements(node: Body | Node, tag: string): Element[] {
  if (node.type === 'text') return [];
  const own = 'tag' in node && node.tag === tag ? [node] : [];
  return [...own, ...node.children.flatMap((c) => elements(c, tag))];
}

describe('bodyImages (email.parse options)', () => {
  it('sends remote images through the proxy, versioned, and lists their origins', async () => {
    const body = await parse('<img src="https://img.example.test/pixel.png?x=1&y=2" alt="pixel">', bodyImages(ref, null, 3));
    expect(elements(body, 'img')[0].attrs.src).toBe('/api/email/proxy-image?v=3&url=https%3A%2F%2Fimg.example.test%2Fpixel.png%3Fx%3D1%26y%3D2');
    expect(body.images.origins).toEqual(['https://img.example.test']);
  });

  it('loads inline images from the message, or from a decrypted message\'s parts', async () => {
    const html = '<img src="cid:logo@example.test">';
    expect(elements(await parse(html, bodyImages(ref, null, 0)), 'img')[0].attrs.src)
      .toBe('/api/email/proxy-image?account_id=acct%201&mailbox=INBOX%2FReceipts&uid=42&cid=logo%40example.test');
    const data = 'data:image/png;base64,iVBORw0KGgo=';
    expect(elements(await parse(html, bodyImages(ref, { 'logo@example.test': data }, 0)), 'img')[0].attrs.src).toBe(data);
  });
});

describe('inline images of a forward', () => {
  it('lists the cid references', () => {
    expect(cidReferencesFromHtml('<img src="cid:logo@example.test"><img src="https://x.test/a.png"><img src=" CID:chart@example.test">'))
      .toEqual(['logo@example.test', 'chart@example.test']);
  });

  it('writes in the decrypted parts, keeping the others', () => {
    expect(withInlineImages('<img src="cid:a.b@x"><img src="cid:c@x">', { 'a.b@x': 'data:image/png;base64,AA==' }))
      .toBe('<img src="data:image/png;base64,AA=="><img src="cid:c@x">');
  });
});

describe('ownLayout (the reader shows the mail edge to edge)', () => {
  const layout = async (html: string) => ownLayout(await parse(html, {}));

  it('takes a newsletter whose outer table spans the width with a colour', async () => {
    expect(await layout(`<body><div style="display:none;max-height:0">Preheader</div>
      <center><table width="100%" bgcolor="#f4f4f4" cellpadding="0"><tr><td align="center">
        <table width="600" style="background:#fff"><tr><td>Hello</td></tr></table>
      </td></tr></table></center>
      <img src="https://t.example.test/o.gif" width="1" height="1"></body>`)).toBe(true);
  });

  it('takes a full-width table on a coloured <body>, and a coloured <div> around the mail', async () => {
    expect(await layout('<body style="background-color:#eeeeee"><table role="presentation" style="width:100%"><tr><td><table width="600" align="center"><tr><td>Hi</td></tr></table></td></tr></table></body>')).toBe(true);
    expect(await layout('<div style="background-color:#0b1f33;padding:24px"><div style="max-width:600px;margin:0 auto;color:#fff">News</div></div>')).toBe(true);
  });

  it('takes several full-width bands, one after the other', async () => {
    expect(await layout('<table width="100%" bgcolor="#222"><tr><td>Header</td></tr></table><table width="100%" bgcolor="#fff"><tr><td>Body</td></tr></table>')).toBe(true);
  });

  it('keeps the padding for replies, Gmail and Outlook ones with fonts and colours included', async () => {
    expect(await layout('<div dir="ltr">Thanks, see you then.<div><br></div><div class="gmail_quote">On Mon … wrote:<blockquote>Earlier</blockquote></div></div>')).toBe(false);
    expect(await layout(`<body lang="EN-US" link="#0563C1"><div class="WordSection1">
      <p class="MsoNormal"><span style="font-family:Calibri;color:#1F497D">Hi Tia,</span></p>
      <p class="MsoNormal"><span style="color:#1F497D">Best regards</span></p></div></body>`)).toBe(false);
    expect(await layout('<div style="font-family: Aptos; font-size: 12pt; color: rgb(0, 0, 0);">Sounds good.</div>')).toBe(false);
  });

  it('keeps it for a banner over plain text, a fixed-width table, and a full-width table that paints nothing', async () => {
    expect(await layout('<table width="100%" bgcolor="#FFEB9C"><tr><td>CAUTION: external sender</td></tr></table><div>Hi, the invoice is attached.</div>')).toBe(false);
    expect(await layout('<table width="600" bgcolor="#ffffff" align="center"><tr><td>Receipt</td></tr></table>')).toBe(false);
    expect(await layout('<table width="100%"><tr><td>Name</td><td>Alice</td></tr></table>')).toBe(false);
    expect(await layout('Plain words<br>and more')).toBe(false);
    expect(await layout('')).toBe(false);
    expect(ownLayout(null)).toBe(false);
  });

  it('keeps it when only part of a row is coloured', async () => {
    expect(await layout('<table width="100%"><tr><td bgcolor="#eee">Side</td><td>Text beside it</td></tr></table>')).toBe(false);
  });
});
