import * as openpgp from 'openpgp';
import { entryAddress, entryName } from '../addresses.ts';

export interface ComposeIdentity {
  name: string;
  email: string;
}

export interface ProtectedComposeMessage {
  identity: ComposeIdentity;
  /** entries as the fields hold them: `Name <addr>` or the address alone */
  to: string[];
  cc: string[];
  subject: string;
  body: string;
  bodyHtml?: string;
  inlineImages?: Array<{ cid: string; contentType: string; bytes: Uint8Array; /** what a mail program saves it as */ name?: string }>;
  inReplyTo: string | null;
  references: string | null;
  attachments: File[];
  encrypt: boolean;
  sign: boolean;
  encryptionKeys: openpgp.PublicKey[];
  signingKey: openpgp.PrivateKey | null;
  /** the Message-ID (bare, without `<>`): a draft's, kept across its saves and when it is sent; a new one without */
  messageId?: string | null;
  /** written only into a draft (kept on the user's own server, where the Bcc is read back when it is edited): a
   * message to send never has a Bcc header */
  draftBcc?: string[];
  /** written only into a draft, as the Bcc is: the mail it passes on, which is no business of its recipients */
  draftForwards?: string | null;
}

const encoder = new TextEncoder();

function safeHeader(value: string): string {
  return value.replace(/[\r\n]+/g, ' ').trim();
}

function asciiHeader(value: string): string {
  return safeHeader(value).replace(/[^\x20-\x7e]/g, '');
}

function hasNonAscii(value: string): boolean {
  return /[^\x00-\x7f]/.test(value);
}

/** the most of a header line written as it is: RFC 5322 allows 998, and the field's name stands before it */
const MAX_PLAIN = 900;

/**
 * A subject, or a name that needs no quotes: as encoded words when it is not ASCII (or would read as one, or as a line too
 * long), each at most 75 characters (RFC 2047), on lines of their own, never through the middle of a character.
 */
function encodedWord(value: string): string {
  const safe = safeHeader(value).replace(/[\x00-\x1f\x7f]/g, '');
  if (!hasNonAscii(safe) && !safe.includes('=?') && safe.length <= MAX_PLAIN) return safe;
  const words: string[] = [];
  let part = '';
  for (const c of safe) {
    if (encoder.encode(part + c).length > 42) { words.push(part); part = ''; }
    part += c;
  }
  words.push(part);
  return words.map((w) => `=?UTF-8?B?${base64Lines(encoder.encode(w))}?=`).join('\r\n ');
}

/** A person's name before an address: quoted when it holds what means something there (`Doe, Jane` would be two people). */
function personName(value: string): string {
  const safe = safeHeader(value).replace(/[\x00-\x1f\x7f]/g, '');
  return !hasNonAscii(safe) && /[()<>[\]:;@\\,."]/.test(safe) && !safe.includes('=?') ? `"${safe.replace(/[\\"]/g, '\\$&')}"` : encodedWord(safe);
}

function domainToAscii(domain: string): string {
  if (!hasNonAscii(domain)) return domain;
  try {
    return new URL(`http://${domain}`).hostname;
  } catch {
    return domain.replace(/[^\x21-\x7e]/g, '');
  }
}

function asciiAddrSpec(value: string): string | null {
  const address = entryAddress(safeHeader(value));
  const at = address.lastIndexOf('@');
  if (at <= 0 || at === address.length - 1) return null;
  const local = address.slice(0, at);
  const domain = domainToAscii(address.slice(at + 1));
  if (!local || !domain || /[^\x21-\x7e]|[<>,;]/.test(local) || /[^\x21-\x7e]|[<>,;]/.test(domain)) return null;
  return `${local}@${domain}`;
}

function boundary(label: string): string {
  return `----caley-${label}-${crypto.randomUUID().replace(/-/g, '')}`;
}

// Map an OpenPGP hash-algorithm id (RFC 4880 §9.4) to its RFC 3156 micalg token.
const MICALG_BY_HASH: Record<number, string> = {
  1: 'pgp-md5', 2: 'pgp-sha1', 3: 'pgp-ripemd160',
  8: 'pgp-sha256', 9: 'pgp-sha384', 10: 'pgp-sha512', 11: 'pgp-sha224',
};

function micalgForSignature(signature: openpgp.Signature): string {
  const hashAlgorithm = signature.packets[0]?.hashAlgorithm;
  return (hashAlgorithm !== undefined && MICALG_BY_HASH[hashAlgorithm]) || 'pgp-sha256';
}

function base64Lines(bytes: Uint8Array): string {
  let binary = '';
  for (let offset = 0; offset < bytes.length; offset += 0x8000) {
    binary += String.fromCharCode(...bytes.subarray(offset, offset + 0x8000));
  }
  return (btoa(binary).match(/.{1,76}/g) ?? []).join('\r\n');
}

function mailbox(identity: ComposeIdentity): string {
  const email = asciiAddrSpec(identity.email) ?? asciiHeader(identity.email);
  const name = personName(identity.name);
  return name ? `${name} <${email}>` : email;
}

/** one address a line: a list of any length stays within what a header line may hold */
function addressListHeader(addresses: string[]): string {
  const normalized = addresses.flatMap((entry) => {
    const address = asciiAddrSpec(entry);
    if (!address) return [];
    const name = personName(entryName(entry));
    return [name ? `${name} <${address}>` : address];
  });
  return normalized.length > 0 ? normalized.join(',\r\n ') : 'undisclosed-recipients:;';
}

/** Message-IDs (the API gives them bare), one a line, each in its `<>`: without those no mail program finds the mail answered. */
const idList = (ids: string) => asciiHeader(ids).split(/\s+/).map((id) => `<${id.replace(/[<>]/g, '')}>`).filter((id) => id !== '<>').join('\r\n ');

/**
 * The type an attachment goes as. What came with a file (from the browser, or the mail it was in) is written only when it
 * is one; a message (`.eml`) or another mail's parts may not be base64 in a mail (RFC 2046 5.2.1), so those go as a file.
 */
function attachmentType(type: string): string {
  const safe = safeHeader(type);
  return /^[\w.+-]+\/[\w.+-]+(;[\x20-\x7e]*)?$/.test(safe) && !/^(message|multipart)\//i.test(safe) ? safe : 'application/octet-stream';
}

function quotedPrintable(value: string): string {
  const bytes = encoder.encode(value.replace(/\r?\n/g, '\r\n'));
  const lines: string[] = [];
  let line = '';

  const push = (chunk: string) => {
    if (line.length + chunk.length > 75) {
      lines.push(`${line}=`);
      line = '';
    }
    line += chunk;
  };

  for (let i = 0; i < bytes.length; i += 1) {
    const byte = bytes[i];
    if (byte === 13 && bytes[i + 1] === 10) {
      lines.push(line);
      line = '';
      i += 1;
      continue;
    }

    const next = bytes[i + 1];
    const isLineEnd = next === 13 || next === undefined;
    if ((byte >= 33 && byte <= 60) || (byte >= 62 && byte <= 126) || ((byte === 9 || byte === 32) && !isLineEnd)) {
      push(String.fromCharCode(byte));
    } else {
      push(`=${byte.toString(16).toUpperCase().padStart(2, '0')}`);
    }
  }
  lines.push(line);
  return lines.join('\r\n');
}

/**
 * A MIME parameter (a file name): an ASCII value as a quoted-string, a backslash and `"` written as quoted-pairs (RFC 2045,
 * RFC 5322 3.2.4), other control characters left out; any other as RFC 2231's `name*=UTF-8''…`, percent-encoded.
 */
function parameterValue(name: string, value: string): string {
  const safe = safeHeader(value).replace(/[\x00-\x08\x0a-\x1f\x7f]/g, '');
  if (!hasNonAscii(safe)) return `${name}="${safe.replace(/[\\"]/g, '\\$&')}"`;
  return `${name}*=UTF-8''${encodeURIComponent(safe).replace(/[!'()*]/g, char => `%${char.charCodeAt(0).toString(16).toUpperCase()}`)}`;
}

function messageHeaderLines(message: ProtectedComposeMessage, date: string, messageId: string): string[] {
  const headers = [
    `Date: ${date}`,
    `Message-ID: ${messageId}`,
    `From: ${mailbox(message.identity)}`,
    `To: ${addressListHeader(message.to)}`,
    ...(message.cc.length ? [`Cc: ${addressListHeader(message.cc)}`] : []),
    ...(message.draftBcc?.length ? [`Bcc: ${addressListHeader(message.draftBcc)}`] : []),
    ...(message.draftForwards ? [`X-Forwarded-Message-Id: ${idList(message.draftForwards)}`] : []),
    `Subject: ${encodedWord(message.subject)}`,
    'MIME-Version: 1.0',
  ];
  if (message.inReplyTo) headers.push(`In-Reply-To: ${idList(message.inReplyTo)}`);
  if (message.references) headers.push(`References: ${idList(message.references)}`);
  const autocrypt = autocryptHeader(message);
  if (autocrypt) headers.push(autocrypt);
  return headers;
}

/** The outer Subject of an encrypted message (RFC 9788's placeholder); the real one is inside. */
export const HIDDEN_SUBJECT = '[...]';

function messageHeaders(headers: string[]): string {
  return `${headers.join('\r\n')}\r\n`;
}

function protectedHeaders(headers: string[]): string {
  return headers
    .filter(header => {
      const name = header.split(':', 1)[0].toLowerCase();
      return name !== 'mime-version' && name !== 'autocrypt';
    })
    .join('\r\n');
}

// Advertise the sender's key via an Autocrypt header instead of attaching it to
// the signed body. K-9 / Thunderbird for Android fails signature verification
// when a public key is attached to a signed message (thundernest/k-9#6511); the
// header sits outside the signature, so it avoids that bug while still letting
// receivers (including caley's own autocryptKeys harvester) import the key.
function autocryptHeader(message: ProtectedComposeMessage): string | null {
  if (!message.signingKey) return null;
  const addr = asciiAddrSpec(message.identity.email);
  if (!addr) return null;
  // RFC 5322 folding: continuation lines start with whitespace; Autocrypt
  // parsers strip the folding before base64-decoding the keydata.
  const keydata = base64Lines(message.signingKey.toPublic().write()).replace(/\r\n/g, '\r\n ');
  return `Autocrypt: addr=${addr};\r\n keydata=${keydata}`;
}

/**
 * `entity` (its first line its Content-Type) as the root of a payload with protected headers (the autocrypt
 * protected-headers draft, `protected-headers="v1"`): the parameter on its Content-Type, the message's real header
 * fields after it. Unchanged without `fields`.
 */
function withProtectedHeaders(entity: string, fields: string | null): string {
  if (!fields) return entity;
  const eol = entity.indexOf('\r\n');
  return `${entity.slice(0, eol)};\r\n protected-headers="v1"\r\n${fields}${entity.slice(eol)}`;
}

/** The payload: the body (text, or text and HTML), with the attachments when there are any; its root carries `protectedHeaderFields`. */
async function innerEntity(message: ProtectedComposeMessage, protectedHeaderFields: string | null = null): Promise<string> {
  const attachments = [...message.attachments];

  const textPart =
    `Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n` +
    `${quotedPrintable(message.body)}\r\n`;

  let bodyPart: string;
  if (message.bodyHtml) {
    const htmlBody = message.bodyHtml.replace(/\r?\n/g, '\r\n');
    let htmlPart: string;
    if (message.inlineImages && message.inlineImages.length > 0) {
      const relBoundary = boundary('related');
      htmlPart =
        `Content-Type: multipart/related; boundary="${relBoundary}"\r\n\r\n` +
      `--${relBoundary}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n${quotedPrintable(htmlBody)}\r\n`;
      for (const img of message.inlineImages) {
        const ct = asciiHeader(img.contentType || 'image/jpeg');
        const cid = asciiHeader(img.cid);
        htmlPart +=
          `--${relBoundary}\r\nContent-Type: ${ct}${img.name ? `; ${parameterValue('name', img.name)}` : ''}\r\nContent-Transfer-Encoding: base64\r\n` +
          `Content-ID: <${cid}>\r\nContent-Disposition: inline${img.name ? `; ${parameterValue('filename', img.name)}` : ''}\r\n\r\n${base64Lines(img.bytes)}\r\n`;
      }
      htmlPart += `--${relBoundary}--\r\n`;
    } else {
      htmlPart = `Content-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n${quotedPrintable(htmlBody)}\r\n`;
    }
    const altBoundary = boundary('alternative');
    bodyPart =
      `Content-Type: multipart/alternative; boundary="${altBoundary}"\r\n\r\n` +
      `--${altBoundary}\r\n${textPart}` +
      `--${altBoundary}\r\n${htmlPart}` +
      `--${altBoundary}--\r\n`;
  } else {
    bodyPart = textPart;
  }

  if (attachments.length === 0) {
    return withProtectedHeaders(bodyPart, protectedHeaderFields);
  }

  const mixedBoundary = boundary('mixed');
  let entity = `Content-Type: multipart/mixed; boundary="${mixedBoundary}"\r\n\r\n`;
  entity += `--${mixedBoundary}\r\n${bodyPart}`;
  for (const attachment of attachments) {
    const filename = parameterValue('name', attachment.name);
    const dispositionFilename = parameterValue('filename', attachment.name);
    const contentType = attachmentType(attachment.type);
    const content = new Uint8Array(await attachment.arrayBuffer());
    entity += `--${mixedBoundary}\r\nContent-Type: ${contentType}; ${filename}\r\n`;
    entity += `Content-Disposition: attachment; ${dispositionFilename}\r\nContent-Transfer-Encoding: base64\r\n\r\n`;
    entity += `${base64Lines(content)}\r\n`;
  }
  entity += `--${mixedBoundary}--\r\n`;
  return withProtectedHeaders(entity, protectedHeaderFields);
}

/** A Message-ID (bare) for a mail from this address, in its domain: one that does not exist looks like spam to some servers. */
export function newMessageId(from: string): string {
  const domain = asciiAddrSpec(from)?.split('@').pop() ?? '';
  return `${crypto.randomUUID()}@${/^[\w.-]+$/.test(domain) ? domain : 'caley.local'}`;
}

export async function buildProtectedMime(message: ProtectedComposeMessage): Promise<Uint8Array> {
  const date = new Date().toUTCString();
  const messageId = `<${message.messageId ? asciiHeader(message.messageId).replace(/[<>\s]/g, '') : newMessageId(message.identity.email)}>`;
  const headerLines = messageHeaderLines(message, date, messageId);
  // An encrypted message keeps its real headers inside the ciphertext (the payload's root, protected-headers="v1"):
  // outside, the Subject is "[...]", so a reply to or forward of a protected subject does not send it in clear.
  // The transport needs the rest (From, To, Cc, Date, Message-ID, In-Reply-To, References); Bcc is written only into
  // a draft (draftBcc), which is never sent as it is.
  const headers = messageHeaders(message.encrypt ? messageHeaderLines({ ...message, subject: HIDDEN_SUBJECT }, date, messageId) : headerLines);
  const hasAttachments = message.attachments.length > 0;
  const inner = await innerEntity(
    message,
    message.encrypt || (message.sign && hasAttachments) ? protectedHeaders(headerLines) : null,
  );

  if (message.encrypt) {
    const pgpMessage = await openpgp.createMessage({ binary: encoder.encode(inner) });
    const ciphertext = await openpgp.encrypt({
      message: pgpMessage,
      encryptionKeys: message.encryptionKeys,
      ...(message.sign && message.signingKey ? { signingKeys: message.signingKey } : {}),
      format: 'armored',
    });
    const encryptedBoundary = boundary('encrypted');
    const body =
      `Content-Type: multipart/encrypted; protocol="application/pgp-encrypted"; boundary="${encryptedBoundary}"\r\n\r\n` +
      `--${encryptedBoundary}\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n` +
      `--${encryptedBoundary}\r\nContent-Type: application/octet-stream; name="encrypted.asc"\r\n\r\n${ciphertext}\r\n` +
      `--${encryptedBoundary}--\r\n`;
    return encoder.encode(headers + body);
  }

  if (!message.sign || !message.signingKey) {
    // Plain message: return headers + inner entity directly.
    return encoder.encode(headers + inner);
  }
  // RFC 3156 allows signed material to follow the OpenPGP convention of ending
  // with CRLF when the signed and transmitted bytes are identical. For nested
  // multipart/mixed attachment bodies, keep that terminator and add a separate
  // delimiter CRLF before the outer signature boundary, matching Thunderbird's
  // secure attachment-bearing PGP/MIME shape. Simpler non-attachment bodies keep
  // excluding the delimiter CRLF for broad compatibility.
  const signedContent = hasAttachments ? inner : inner.replace(/\r\n$/, '');
  const signedMessage = await openpgp.createMessage({ binary: encoder.encode(signedContent) });
  const signatureObject = await openpgp.sign({
    message: signedMessage,
    signingKeys: message.signingKey,
    detached: true,
    format: 'object',
  });
  // micalg MUST name the hash actually used (RFC 3156 §5). Ed25519 keys hash with
  // SHA-512, not SHA-256 — a hardcoded value makes strict verifiers reject the
  // signature. The armor uses bare LF; MIME requires CRLF throughout the entity.
  const micalg = micalgForSignature(signatureObject);
  const signature = signatureObject.armor().replace(/\r?\n/g, '\r\n');
  const signedBoundary = boundary('signed');
  const signaturePart = hasAttachments
    ? `Content-Type: application/pgp-signature; name="OpenPGP_signature.asc"\r\nContent-Description: OpenPGP digital signature\r\nContent-Disposition: attachment; filename="OpenPGP_signature"\r\n\r\n${signature}\r\n`
    : `Content-Type: application/pgp-signature; name="signature.asc"\r\nContent-Disposition: attachment; filename="signature.asc"\r\n\r\n${signature}\r\n`;
  const body =
    `Content-Type: multipart/signed; protocol="application/pgp-signature"; micalg=${micalg}; boundary="${signedBoundary}"\r\n\r\n` +
    `--${signedBoundary}\r\n${signedContent}\r\n` +
    `--${signedBoundary}\r\n${signaturePart}` +
    `--${signedBoundary}--\r\n`;
  return encoder.encode(headers + body);
}
