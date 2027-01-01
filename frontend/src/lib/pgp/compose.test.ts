import { describe, expect, it, vi } from 'vitest';
import { buildProtectedMime } from './compose';

vi.mock('openpgp', () => ({}));

const baseMessage = {
  identity: { name: 'Müller Mail', email: 'sender@example.com' },
  to: ['recipient@example.com'],
  cc: [],
  inReplyTo: null,
  references: null,
  encrypt: false,
  sign: false,
  encryptionKeys: [],
  signingKey: null,
};

async function raw(message: Parameters<typeof buildProtectedMime>[0]): Promise<string> {
  return new TextDecoder().decode(await buildProtectedMime(message));
}

describe('buildProtectedMime', () => {
  it('writes a draft\'s Message-ID and Bcc only when given', async () => {
    const draft = await raw({ ...baseMessage, subject: 's', body: 'b', attachments: [], messageId: 'd-1@caley.local', draftBcc: ['eve@example.com'] });
    expect(draft).toMatch(/^Message-ID: <d-1@caley\.local>\r$/m);
    expect(draft).toMatch(/^Bcc: eve@example\.com\r$/m);
    const sent = await raw({ ...baseMessage, subject: 's', body: 'b', attachments: [] });
    expect(sent).toMatch(/^Message-ID: <[0-9a-f-]+@example\.com>\r$/m);
    expect(sent).not.toMatch(/^Bcc:/m);
  });

  it('keeps names, quotes what needs it, and folds long headers', async () => {
    const mime = await raw({
      ...baseMessage, identity: { name: 'Doe, Jane', email: 'jane@example.com' },
      to: ['"Roe, Rob" <rob@x.example>', 'Jörg <joerg@x.example>', 'plain@x.example'],
      cc: Array.from({ length: 100 }, (_, i) => `person-number-${i}@some-longer-domain.example`),
      inReplyTo: 'b@x', references: 'a@x <b@x>', subject: 'Ä'.repeat(300), body: 'b', attachments: [],
    });
    expect(mime).toMatch(/^From: "Doe, Jane" <jane@example\.com>\r$/m);
    expect(mime).toContain('To: "Roe, Rob" <rob@x.example>,\r\n =?UTF-8?B?SsO2cmc=?= <joerg@x.example>,\r\n plain@x.example\r\n');
    expect(mime).toMatch(/^In-Reply-To: <b@x>\r$/m);
    expect(mime).toContain('References: <a@x>\r\n <b@x>\r\n');
    expect(Math.max(...mime.split('\r\n').map((l) => l.length))).toBeLessThan(100);
    const words = [...mime.matchAll(/=\?UTF-8\?B\?([^?]+)\?=/g)];
    expect(words.every((w) => w[0].length <= 75)).toBe(true);
    const subject = mime.slice(mime.indexOf('Subject:')).match(/^Subject: ((?:=\?[^ ]+\?=(?:\r\n )?)+)/)![1];
    expect([...subject.matchAll(/B\?([^?]+)\?=/g)].map((w) => new TextDecoder().decode(Uint8Array.from(atob(w[1]), (c) => c.charCodeAt(0)))).join('')).toBe('Ä'.repeat(300));
  });

  it('sends an attached mail as a file, since a message may not be base64', async () => {
    const mime = await raw({ ...baseMessage, subject: 's', body: 'b', attachments: [new File(['From: a@x'], 'a.eml', { type: 'message/rfc822' })] });
    expect(mime).toMatch(/^Content-Type: application\/octet-stream;/m);
    expect(mime).not.toContain('message/rfc822');
  });

  it('encodes non-ASCII headers and text body as ASCII MIME', async () => {
    const mime = await raw({
      ...baseMessage,
      subject: 'Fwd: Grüße vom Büro',
      body: 'Hallo Müller,\nSchöne Grüße',
      attachments: [],
    });

    expect(mime).toMatch(/^From: =\?UTF-8\?B\?/m);
    expect(mime).toContain('Subject: =?UTF-8?B?');
    expect(mime).toContain('Content-Transfer-Encoding: quoted-printable');
    expect(mime).toContain('Gr=C3=BC=C3=9Fe');
    expect(/[\u0080-\uffff]/.test(mime)).toBe(false);
  });

  it('punycodes internationalized recipient domains in address headers', async () => {
    const mime = await raw({
      ...baseMessage,
      to: ['person@bücher.example'],
      subject: 'Hello',
      body: 'Body',
      attachments: [],
    });

    expect(mime).toContain('To: person@xn--bcher-kva.example');
    expect(/[\u0080-\uffff]/.test(mime)).toBe(false);
  });

  it('encodes non-ASCII attachment filenames as RFC 2231 parameters', async () => {
    const mime = await raw({
      ...baseMessage,
      subject: 'Attachment',
      body: 'See attached',
      attachments: [new File(['content'], 'büro.txt', { type: 'text/plain' })],
    });

    expect(mime).toContain("name*=UTF-8''b%C3%BCro.txt");
    expect(mime).toContain("filename*=UTF-8''b%C3%BCro.txt");
    expect(/[\u0080-\uffff]/.test(mime)).toBe(false);
  });

  it('writes a backslash or quote in an ASCII file name as a quoted-pair, so the parameter ends where it should', async () => {
    const mime = await raw({
      ...baseMessage,
      subject: 'Attachment',
      body: 'See attached',
      attachments: [new File(['a'], 'x\\', { type: 'text/plain' }), new File(['b'], 'say "hi".txt', { type: 'text/plain' })],
    });

    expect(mime).toContain('; name="x\\\\"\r\n');
    expect(mime).toContain('; filename="x\\\\"\r\n');
    expect(mime).toContain('; filename="say \\"hi\\".txt"\r\n');
  });

  it('percent-encodes a backslash in a non-ASCII file name', async () => {
    const mime = await raw({ ...baseMessage, subject: 'A', body: 'B', attachments: [new File(['c'], 'ü\\', { type: 'text/plain' })] });
    expect(mime).toContain("filename*=UTF-8''%C3%BC%5C\r\n");
  });
});
