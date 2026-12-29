// What the mail reader tells about a message that may not be what it says (src/components/email-reader.html,
// email-link-check.html): links whose text is not where they go, the sender (SenderFacts from the server, sinter-mail's
// `suspicious` From), a Reply-To elsewhere, attachments that run code. Pure: the checks themselves are sinter-mail's
// (mail.checkLink, the `mail-link` event, mail.fileRisk, called from the markup) and the server's (Message.sender); this
// module only decides what is shown and words it. Types only from sinter-mail: helper modules never import its functions.
import { m } from '@tiaforge-ui/sinter/messages';
import type { FileRisk, LinkCheck, LinkFlag, LinkInfo } from '@tiavision/sinter-mail';
import type { Message } from './MailTypes.ts';
import { bareMailbox } from './mailUtils.ts';

// ── Links ─────────────────────────────────────────────────────────────────────

/** Whether opening the link asks first: any flag but `idn` alone (an internationalized name is ordinary: müller.de). */
export function linkPrompts(link: LinkCheck): boolean {
  return link.flags.some((f) => f !== 'idn');
}

const FLAGS: readonly LinkFlag[] = ['host-mismatch', 'address-mismatch', 'userinfo', 'ip', 'idn', 'homograph'];

/**
 * The link of a `mail-link` event (sinter-mail's <mail-body>, or the reader's text links) when opening it asks first;
 * null otherwise. For a handler on an element around the source, where the event is not typed: its detail is checked.
 */
export function promptedLink(e: Event): LinkInfo | null {
  const d: unknown = e instanceof CustomEvent ? e.detail : null;
  if (!d || typeof d !== 'object') return null;
  const { href, text, host, shown, flags } = d as Record<string, unknown>;
  if (typeof href !== 'string' || typeof text !== 'string' || !Array.isArray(flags)) return null;
  const link: LinkInfo = {
    href, text, host: typeof host === 'string' ? host : null, shown: typeof shown === 'string' ? shown : null,
    flags: flags.filter((f): f is LinkFlag => FLAGS.includes(f as LinkFlag)),
  };
  return linkPrompts(link) ? link : null;
}

/** A text body's link by its target and text: the key of ReaderBody.linkChecks. */
export function linkKey(href: string, text: string): string {
  return `${href}\n${text}`;
}

/** A mailto: link's address(es), decoded and lowercase; '' when it has none. */
export function mailtoAddress(href: string): string {
  if (!/^mailto:/i.test(href)) return '';
  const raw = href.slice(7).split('?')[0] ?? '';
  try {
    return decodeURIComponent(raw).trim().toLowerCase();
  } catch {
    return raw.trim().toLowerCase();
  }
}

/** The user name written before a web link's host (`https://bank.example@evil.example/`: `bank.example`), or ''. */
export function linkUser(href: string): string {
  try {
    const url = new URL(href);
    return decodeURIComponent(url.username || url.password);
  } catch {
    return '';
  }
}

/** What the link dialog shows: where the link goes (its host, a mailto link's address), what its text claims, and why it asks. */
export interface LinkFacts {
  /** the host in ASCII form (punycode), a mailto link's address, else the href */
  target: string;
  mailto: boolean;
  /** what the text claims, when that is not where the link goes; null otherwise */
  shown: string | null;
  /** one sentence per flag found (none for `idn`) */
  reasons: string[];
}

export function linkFacts(link: LinkCheck): LinkFacts {
  const mailto = /^mailto:/i.test(link.href);
  const target = link.host ?? (mailto ? mailtoAddress(link.href) || link.href : link.href);
  const mismatch = link.flags.includes('host-mismatch') || link.flags.includes('address-mismatch');
  const shown = mismatch && link.shown ? link.shown : null;
  const reasons: string[] = [];
  for (const flag of link.flags) {
    if (flag === 'host-mismatch' && shown) reasons.push(m.mail_linkHostMismatch({ shown, host: target }));
    else if (flag === 'address-mismatch' && shown) reasons.push(m.mail_linkAddressMismatch({ shown, address: target }));
    else if (flag === 'userinfo') {
      const user = linkUser(link.href);
      reasons.push(user ? m.mail_linkUserinfo({ user, host: target }) : m.mail_linkUserinfoPlain({ host: target }));
    } else if (flag === 'ip') reasons.push(m.mail_linkIp({ host: target }));
    else if (flag === 'homograph') reasons.push(m.mail_linkHomograph({ host: target }));
  }
  return { target, mailto, shown, reasons };
}

// ── The sender ────────────────────────────────────────────────────────────────

/** An address's domain, lowercase; '' without one. */
export function domainOf(address: string): string {
  const at = address.lastIndexOf('@');
  return at < 0 ? '' : address.slice(at + 1).trim().toLowerCase().replace(/\.$/, '');
}

/** The same domain, or one a subdomain of the other on a label boundary (`mail.acme.example` and `acme.example`). */
export function sameSite(a: string, b: string): boolean {
  return a === b || a.endsWith(`.${b}`) || b.endsWith(`.${a}`);
}

/** Where replies to a received message go when that is not its sender: the Reply-To addresses, and whether one is on another domain. */
export interface ReplyToNote { addresses: string; otherDomain: boolean }

/** The Reply-To of a received message (`sent`: the user's own, nothing) when it names an address other than the sender's. */
export function replyToNote(msg: Message, sent: boolean): ReplyToNote | null {
  if (sent) return null;
  const from = msg.from_address ?? '';
  const others = [...new Set((msg.reply_to ?? []).map((r) => bareMailbox(r)).filter((a) => a.includes('@') && a !== from))];
  if (others.length === 0) return null;
  const fromDomain = domainOf(from);
  return { addresses: others.join(', '), otherDomain: !!fromDomain && others.some((a) => !sameSite(domainOf(a), fromDomain)) };
}

/** One finding of the reader's warning about the sender. */
export interface SenderHint { kind: 'auth' | 'impersonates' | 'resembles' | 'suspicious' | 'reply-to'; text: string }

/**
 * What is wrong with a received message's sender, each finding one sentence with its values: the account's mail server
 * refused it (DMARC failed), the name of a contact or of the user on another address, a domain that looks like one the
 * user trusts, a From written in a misleading form (sinter-mail's `suspicious` on the From), and replies going to
 * another domain (the Reply-To, shown here rather than in its own line). None for the user's own sent messages.
 */
export function senderHints(msg: Message, sent: boolean, suspicious: boolean): SenderHint[] {
  if (sent) return [];
  const out: SenderHint[] = [];
  const facts = msg.sender;
  const address = msg.from_address ?? '';
  const domain = domainOf(address);
  if (facts?.auth?.result === 'fail') out.push({ kind: 'auth', text: m.mail_hintAuthFail({ domain: domain || address }) });
  const imp = facts?.impersonates;
  if (imp) {
    const known = imp.addresses.join(', ');
    out.push({
      kind: 'impersonates',
      text: imp.own ? m.mail_hintImpersonatesOwn({ name: imp.name, address, known }) : m.mail_hintImpersonatesContact({ name: imp.name, address, known }),
    });
  }
  if (facts?.resembles && domain) out.push({ kind: 'resembles', text: m.mail_hintResembles({ domain, trusted: facts.resembles }) });
  if (suspicious) out.push({ kind: 'suspicious', text: m.mail_hintSuspicious() });
  const reply = replyToNote(msg, sent);
  if (reply?.otherDomain) out.push({ kind: 'reply-to', text: m.mail_hintReplyTo({ address: reply.addresses, domain: domain || address }) });
  return out;
}

/** The details' row on the account's mail server's check: '' when there is none, or it failed (a warning says so). */
export function authDetail(msg: Message): string {
  const auth = msg.sender?.auth;
  if (auth?.result === 'pass') return m.mail_authPass({ domain: auth.domain ?? domainOf(msg.from_address ?? '') });
  if (auth?.result === 'none') return m.mail_authNone();
  return '';
}

// ── Attachments ───────────────────────────────────────────────────────────────

/** What opening an attachment of this kind (mail.fileRisk) may do, for its confirmation; '' for none. */
export function fileRiskText(risk: FileRisk | null, name: string): string {
  switch (risk) {
    case 'program': return m.mail_fileRiskProgram({ name });
    case 'page': return m.mail_fileRiskPage({ name });
    case 'macro': return m.mail_fileRiskMacro({ name });
    default: return '';
  }
}

/** A risky attachment the reader asks about before it is downloaded: its name, where it is, what it can do. */
export interface RiskyFile { name: string; href: string; risk: FileRisk }

// ── The account's authserv-ids ────────────────────────────────────────────────

/** The ids of an authserv-id field (spaces or commas between them). */
export function authservIds(value: string): string[] {
  return value.split(/[\s,]+/).filter(Boolean);
}

/** Whether the field holds this id (ASCII case-insensitively, as the server compares them). */
export function hasAuthserv(value: string, id: string): boolean {
  return authservIds(value).some((v) => v.toLowerCase() === id.toLowerCase());
}

/** The field with the id added, or taken out when it is there (a suggestion clicked). */
export function toggledAuthserv(value: string, id: string): string {
  const ids = authservIds(value);
  return hasAuthserv(value, id) ? ids.filter((v) => v.toLowerCase() !== id.toLowerCase()).join(' ') : [...ids, id].join(' ');
}
