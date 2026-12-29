// What the app is opened with from outside (pure: sinter helpers and tests): a `mailto:` link, the mail page's `?compose=`
// (the URL of a mailto handler, `navigator.registerProtocolHandler`).

/** What a `mailto:` URL (RFC 6068) asks to write; null for anything else. */
export interface MailtoDraft {
  to: string;
  cc: string;
  bcc: string;
  subject: string;
  body: string;
}

const decode = (s: string) => {
  try {
    return decodeURIComponent(s);
  } catch {
    return s;
  }
};

export function parseMailto(href: string | null | undefined): MailtoDraft | null {
  if (!href || !/^mailto:/i.test(href)) return null;
  const rest = href.slice('mailto:'.length);
  const q = rest.indexOf('?');
  const path = q < 0 ? rest : rest.slice(0, q);
  const draft: MailtoDraft = { to: '', cc: '', bcc: '', subject: '', body: '' };
  const to = path ? [decode(path)] : [];
  const cc: string[] = [];
  const bcc: string[] = [];
  if (q >= 0) {
    for (const pair of rest.slice(q + 1).split('&')) {
      const eq = pair.indexOf('=');
      if (eq < 0) continue;
      // `+` is a plus in mailto (RFC 6068 6.2), not a space
      const name = decode(pair.slice(0, eq)).toLowerCase();
      const value = decode(pair.slice(eq + 1));
      if (name === 'to') to.push(value);
      else if (name === 'cc') cc.push(value);
      else if (name === 'bcc') bcc.push(value);
      else if (name === 'subject') draft.subject = value;
      else if (name === 'body') draft.body = value.replace(/\r\n/g, '\n');
    }
  }
  const list = (parts: string[]) => parts.flatMap((p) => p.split(',')).map((a) => a.trim()).filter(Boolean).join(', ');
  draft.to = list(to);
  draft.cc = list(cc);
  draft.bcc = list(bcc);
  return draft;
}
