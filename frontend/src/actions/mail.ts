// `mail` actions (mail/index.html, mail/view/index.html, src/components/mail-*.html): the mail page's imperative work —
// MIME parsing, OpenPGP, the vault, building and sending raw MIME, opening a window. Plain requests (flags, moves,
// deletions, bulk changes, folders, image origins, storing a key) are in the markup.
// Each returns data; the markup puts it where it belongs (data-sn-then, <sn-resource call>).
import type { CallContext } from '@tiaforge-ui/sinter';
import { apiFetch } from '../lib/api.ts';
import {
  attachmentUrl, canEncrypt, messageKey, missingKeys, refOf, shownAttachments, signatureOf, textSegments, unvouchedNote, type Autodiscovery, type ComposeDraft, type ComposeKeys, type Identity, type Message, type MessageRef, type PendingCompose,
} from '../lib/mail.ts';
import { decryptedFiles, nameApart } from '../lib/decrypted-files.ts';
import { cidReferencesFromHtml, draftFromHtml, draftHtml, htmlToPlainText, withInlineImages } from '../lib/mail-html.ts';
import { pictureMarkdown, picturesIn, type ComposePicture } from '../lib/mail-pictures.ts';
import { fileType } from '../lib/file-type.ts';
import { withoutLocation } from '../lib/photo-location.ts';
import { placeFile, type RtFiles } from '@tiavision/sinter-richtext';
import { HOLD_SECS, type Held } from '../lib/mail-undo.ts';
import { loadErrorOr } from '../lib/errors.ts';
import type { KeptDraft } from '../lib/mail-drafts.ts';
import { textAsMarkdown } from '../lib/mail-text.ts';
import { htmlAddsValue, isPgpPublicKeyAttachment } from '../lib/mailUtils.ts';
import { linkKey, linkPrompts } from '../lib/mail-checks.ts';
import {
  addressText, checkedSender, messageBadges, protectedSubject, headerText, quotable, readerParts, replyAddresses, replyAllAddresses, senderDiffers, type ReaderPart,
} from '../lib/mail-reader.ts';
import * as mail from '@tiavision/sinter-mail';
import type { FileRisk, LinkCheck, ImageType, Message as MimeMessage, MimeOptions, Ref } from '@tiavision/sinter-mail';
// openpgp is a lazy package (sinter({ lazy }) in vite.config.ts): these modules import it as usual, sinter loads it
// on the first call, and a failed load is a SinterError (stale when a deploy removed it).
import { getKeys, isUnlocked, onLock } from '../lib/pgp/session.ts';
import { unlockVault } from '../lib/pgp/unlock.ts';
import { autocryptKeys } from '../lib/pgp/autocrypt.ts';
import {
  keyFacts, listPublicKeys, parsePublicKey, publicKeyBody, savePublicKey, trustedKeys, type PublicKeyBody, type StoredPublicKey,
} from '../lib/pgp/public-keys.ts';
import { currentEmails, hasLeft, isQuantumSafe, withNewerCopy } from '../lib/pgp/keyring.ts';
import { attachedKey, harvestsAutocrypt, keyChanges, type KeyCandidate, type PendingKey } from '../lib/pgp-keys.ts';
import { knownKeys, ownKeyFilter, type KnownKey } from '../lib/pgp/known-keys.ts';
import { settle, type Results } from '../lib/pgp/steps.ts';
import {
  localActiveDevice, readVault, vouchedOwnFingerprints, type VaultData,
} from '../lib/pgp/vault.ts';
import { buildProtectedMime, newMessageId } from '../lib/pgp/compose.ts';
import { isPlainAddress, parseEnvelopeAddresses, splitAddressList } from '../lib/addresses.ts';
import type * as openpgp from 'openpgp';
import { SinterError } from '@tiaforge-ui/sinter';
import { m } from '@tiaforge-ui/sinter/messages';
import { pagePath } from '../lib/locale-path.ts';
import { MAX_MESSAGE_BYTES } from '../lib/storage.ts';
import { parseMailto } from '../lib/launch.ts';
import { mailOpened } from '../lib/opened-mails.ts';
import { backTo } from '../lib/history-back.ts';
import { dialogsClosed } from '../lib/dialog-history.ts';

// Locking the vault drops what its keys decrypted: the plaintexts mail.mime keeps in its cache.
onLock(() => void mail.forget());

// ── Accounts ──────────────────────────────────────────────────────────────────

/** The IMAP and SMTP servers of an address, for the account form's details step (src/components/email-account.html). */
export function autodiscover(email: string, ctx: CallContext): Promise<Autodiscovery> {
  return ctx.request(`/api/email/autodiscover?email=${encodeURIComponent(email)}`) as Promise<Autodiscovery>;
}

// ── Reading ───────────────────────────────────────────────────────────────────

// The URLs this module requests itself (the bytes of a message, an attachment or an inline image): attachmentUrl() and
// these.
const messageUrl = (path: 'message' | 'message/raw' | 'proxy-image', ref: MessageRef) =>
  `/api/email/${path}?account_id=${encodeURIComponent(ref.account_id)}&mailbox=${encodeURIComponent(ref.mailbox)}&uid=${ref.uid}`;

// The last message fetched, shared by open() and body(), which load together when a message is opened.
let lastFetch: { key: string; message: Promise<Message> } | null = null;

/**
 * The message with what opening each attachment may do (sinter-mail's mail.fileRisk of its name): the reader asks
 * before it downloads one that runs code, opens as a web page or holds macros. Here, not in the markup: sinter-mail is
 * a lazy package, so the markup could only call it in a let, which is empty until the package has loaded.
 */
async function withRisks(msg: Message): Promise<Message> {
  const attachments = await Promise.all(msg.attachments.map(async (a) => ({ ...a, risk: await mail.fileRisk(a.filename) })));
  return { ...msg, attachments };
}

function fetchMessage(ref: MessageRef, ctx: CallContext, fresh: boolean): Promise<Message> {
  const key = messageKey(ref);
  if (fresh || lastFetch?.key !== key) {
    lastFetch = { key, message: (ctx.request(messageUrl('message', ref)) as Promise<Message>).then(withRisks) };
    lastFetch.message.catch(() => { if (lastFetch?.key === key) lastFetch = null; });
  }
  return lastFetch.message;
}

/** The full message, fetched again (body() shares the fetch). The reader marks it read (src/components/email-reader-data.html). */
export function open(ref: MessageRef, ctx: CallContext): Promise<Message> {
  const message = fetchMessage(ref, ctx, true);
  message.then(mailOpened, () => {});
  return message;
}

export interface DecryptedFile { filename: string; content_type: string; size: number; content_id: null; url: string; risk: FileRisk | null }

/** What the reader shows for a message body (plain, signed or encrypted). */
export interface ReaderBody {
  key: string;
  /** the message as it was when this body was read: the reader keeps showing it until the next one's body is in */
  message: Message;
  /** the blocks to show in reading order, with a multipart/alternative's HTML (mode 'html') or its text ('text') */
  parts: ReaderPart[];
  textParts: ReaderPart[];
  /** the first HTML body and the text, for forwards and replies (a reply quotes `text` only when `quotable`) */
  html: string;
  text: string;
  /** nothing was decrypted, or a good signature binds the sender shown: a reply may quote it */
  quotable: boolean;
  mode: 'html' | 'text';
  encrypted: boolean;
  /** anything in it was decrypted (sinter-mail's summary.encrypted is not 'none'): a reply or forward starts encrypted */
  decrypted: boolean;
  signed: boolean;
  /** encrypted and no key is unlocked yet: the reader offers to unlock the vault */
  locked: boolean;
  badges: string[];
  /** signed for its sender with a key the server lists as the user's own, which nothing in this browser vouches for yet
   * (ownKeyFilter): not "not verified" (`from_unknown`), the reader says what settles it instead: 'unlock' the vault
   * here, or 'add' this browser to it first; null otherwise */
  ownKey: 'unlock' | 'add' | null;
  /** the sender the signature was checked for, when it is verified and not the From the server reported (then with
   * the `from_differs` badge): the reader shows it instead of the server's From; '' otherwise */
  sender: string;
  /** the protected subject of a decrypted message */
  subject: string;
  /** the From is written in a form that can mislead (sinter-mail's `suspicious`: a name holding another address, an
   * address other software reads differently): a sender hint (src/lib/mail-checks.ts) */
  fromSuspicious: boolean;
  /** whom a reply goes to: for decrypted content only whom the protected message names (maybe none), else protected
   * headers when they say so; null: the server's From and Reply-To */
  reply: string[] | null;
  /** for decrypted content, the others a reply all adds: the protected To and Cc only; null: the server's To and Cc */
  replyCc: string[] | null;
  error: string;
  /** the links of the text blocks (`parts`, `textParts`) that ask before they open (mail.checkLink; linkPrompts), by
   * linkKey(href, text); an HTML block's links are checked by <mail-body> itself (its `mail-link` event) */
  linkChecks: Record<string, LinkCheck>;
  /** decrypted attachments, as blob: URLs */
  files: DecryptedFile[];
  /** the attached public keys not trusted yet, by the name of the attachment that holds them: shown (fingerprint,
   * user IDs) and stored only from the reader's import dialog */
  importable: Record<string, KeyCandidate>;
  /** inline images of a message read here (part id → content id → blob: URL); null: the server serves them */
  cids: Record<string, Record<string, string>> | null;
  /** a decrypted message's inline images as data: URLs by content id, written into a forward; null for other messages */
  forwardCids: Record<string, string> | null;
  /** read from the cut message, a signature unchecked: its signed bytes include a cut attachment, so checking it needs
   * the whole message (`wholeSize` bytes), which the reader fetches when asked (mail.verify) */
  pending: boolean;
  wholeSize: number;
}

let blobUrls: string[] = [];

function forget() {
  for (const url of blobUrls) URL.revokeObjectURL(url);
  blobUrls = [];
  decryptedFiles.clear();
}

function blobUrl(bytes: Uint8Array, type: string): string {
  const url = URL.createObjectURL(new Blob([bytes as BlobPart], { type }));
  blobUrls.push(url);
  return url;
}

async function bytes(url: string): Promise<Uint8Array> {
  const res = await apiFetch(url);
  if (!res.ok) throw new Error(`${res.status}`);
  return new Uint8Array(await res.arrayBuffer());
}

/**
 * Stores the sender's Autocrypt keys, for the sender's address as the server parsed it (Message.from_address; none
 * without a single sender), waiting to be accepted; never from mail its server refused or in Junk or Trash
 * (harvestsAutocrypt). In the background (body() does not wait), errors ignored.
 */
async function harvestAutocrypt(headers: readonly string[], msg: Message) {
  const sender = msg.from_address;
  if (headers.length === 0 || !sender || !harvestsAutocrypt(msg)) return;
  const raw = new TextEncoder().encode(`${headers.map((v) => `Autocrypt: ${v}`).join('\r\n')}\r\n\r\n`);
  const keys = await autocryptKeys(raw, sender);
  const known = keys.length ? trustedKeys(await listPublicKeys()).filter((r) => !r.is_own) : [];
  for (const key of keys) {
    // the key the user trusts already, with something new that it signed itself, such as a post-quantum subkey: kept
    // under the address and trust it has
    const record = known.find((r) => r.fingerprint.toUpperCase() === key.getFingerprint().toUpperCase());
    if (record) {
      const newer = await withNewerCopy(await parsePublicKey(record.armored), key);
      if (newer) await savePublicKey(newer, 'imported', record.email).catch(() => {});
      continue;
    }
    await savePublicKey(key, 'harvested_autocrypt', sender).catch(() => {});
  }
}

/**
 * The public keys attached to the message that the user does not trust yet, by attachment name: each with its
 * fingerprint and user IDs for the reader's import dialog, offered for the sender's address (Message.from_address) only
 * when the key names it, with the addresses importing it would change the trusted key of.
 */
async function importableKeys(msg: Message, files: { filename: string; content_type: string }[]): Promise<Record<string, KeyCandidate>> {
  const candidates = files.filter((f) => isPgpPublicKeyAttachment({ ...f, size: 0, content_id: null }));
  if (candidates.length === 0) return {};
  const stored = await listPublicKeys();
  const trusted = new Set(trustedKeys(stored).map((r) => r.fingerprint.toUpperCase()));
  const out: Record<string, KeyCandidate> = {};
  for (const c of candidates) {
    try {
      const data = decryptedFiles.get(c.filename) ?? await bytes(attachmentUrl(msg, c.filename));
      const key = await parsePublicKey(new TextDecoder().decode(data));
      if (!trusted.has(key.getFingerprint().toUpperCase())) out[c.filename] = attachedKey(await publicKeyBody(key, 'message_attachment'), await keyFacts(key), msg.from_address, stored);
    } catch (e) {
      if (e instanceof SinterError) throw e;
      /* only parsed public keys get an import button */
    }
  }
  return out;
}

/**
 * Stores a key attached to the open message as trusted, for the address the reader's import dialog chose. A key change
 * (`replace`: another key is trusted for that address, KeyCandidate.changes) then takes that key's place in the same
 * request (POST /pgp/key with `replace`: the server stores it and removes the other in one transaction); without it
 * the server refuses a key change (409). Answers the key as stored.
 */
export async function importKey(body: PublicKeyBody, replace: boolean, ctx: CallContext): Promise<StoredPublicKey> {
  return await ctx.request('/api/pgp/key', { method: 'POST', body: replace ? { ...body, replace } : body }) as StoredPublicKey;
}

// ── Messages read here: sinter-mail's mail.mime, and the OpenPGP steps it asks for ──────────────────────────────

// The open message's source (its bytes never changed: mail.mime caches by identity), the encrypted parts the reader
// chose to open in it (by step id; `openIds`: by part id, one whose ciphertext was cut and has no step until the
// whole message is read), and whether it needs the whole message (`whole`: a signature over cut attachments to
// verify, a cut encrypted part to open). Dropped when another message is read.
let current: { key: string; src: Source; open: string[]; openIds?: string[]; whole?: boolean } | null = null;

type Hole = NonNullable<MimeOptions['holes']>[number];

/**
 * A message's source as the server sends it (`/api/email/message/raw`): cut (`omit`: the bodies of attachments over
 * 64 KiB left out, where they were in `Mail-Holes`; sinter-mail's "Large attachments: cut messages"), so its text
 * renders without downloading the attachments first, or whole. Every message is fetched cut first: an armored
 * ciphertext is never cut (so it comes whole in that one request), a base64 one is, and is then fetched whole to
 * decrypt. `etag` is the whole message's, for the Range requests of cut bodies.
 */
interface Source { url: string; raw: Uint8Array; holes: Hole[]; etag: string }

const OMIT = 64 * 1024;

async function source(msg: MessageRef, whole: boolean): Promise<Source> {
  const url = messageUrl('message/raw', msg);
  const res = await apiFetch(whole ? url : `${url}&omit=${OMIT}`);
  if (!res.ok) throw new Error(`${res.status}`);
  const holes = whole ? [] : JSON.parse(res.headers.get('Mail-Holes') ?? '[]') as Hole[];
  return { url, raw: new Uint8Array(await res.arrayBuffer()), holes, etag: res.headers.get('ETag') ?? '' };
}

/** The decoded bytes of a Ref; one that touches a cut body (`missing`) with that range of the whole message fetched. */
async function partBytes(src: Source, ref: Ref, r: Results): Promise<Uint8Array> {
  if (!ref.missing) return mail.bytes(src.raw, ref, r);
  const res = await apiFetch(src.url, { headers: { Range: `bytes=${ref.missing.start}-${ref.missing.end - 1}`, 'If-Range': src.etag } });
  if (res.status !== 206) throw new Error(`the part: HTTP ${res.status}`);
  return mail.bytes(src.raw, ref, { ...r, fetched: new Uint8Array(await res.arrayBuffer()) });
}

/** Every message a message holds: itself and the ones forwarded inline in it. */
function messagesOf(msg: MimeMessage): MimeMessage[] {
  return [msg, ...msg.parts.flatMap((p) => (p.type === 'message' ? messagesOf(p.message) : []))];
}

/** The decoded bytes and their image type, by the magic number (never the declared type, never SVG). */
async function image(src: Source, ref: Ref, r: Results): Promise<{ bytes: Uint8Array; type: ImageType | null }> {
  const data = await partBytes(src, ref, r);
  return { bytes: data, type: await mail.imageType(data) };
}

function dataUrl(data: Uint8Array, type: string): string {
  let binary = '';
  for (let i = 0; i < data.length; i += 0x8000) binary += String.fromCharCode(...data.subarray(i, i + 0x8000));
  return `data:${type};base64,${btoa(binary)}`;
}

/** The keys signatures are checked with: the stored trusted ones, the user's own for all their addresses (knownKeys). */
async function verificationKeys(): Promise<KnownKey[]> {
  const [records, vault] = await Promise.all([listPublicKeys().catch(() => []), readVault().catch(() => null)]);
  return knownKeys(records, getKeys(), ownKeyFilter(vault, unlockedFingerprints(), vouchedOwnFingerprints(vault)));
}

/**
 * ReaderBody.ownKey of a message whose sender nothing proves: whether it would be proven were the keys the server lists
 * as the user's own (`is_own`, and in the vault) really theirs, which an unlocked vault says. With the vault open that is known already.
 */
async function ownKeyWaits(raw: Uint8Array, r: Results): Promise<ReaderBody['ownKey']> {
  if (getKeys().length > 0) return null;
  const [records, vault] = await Promise.all([listPublicKeys().catch(() => []), readVault().catch(() => null)]);
  const own = ownKeyFilter(null, vault?.keys.map((k) => k.fingerprint) ?? [], null);
  if (!vault || !records.some(own)) return null;
  const mime = await settle(raw, { ...r, verdicts: {} }, [], () => knownKeys(records, [], own));
  if (mime.summary.from !== 'matches') return null;
  return localActiveDevice(vault) ? 'unlock' : 'add';
}

/**
 * The reader's body of a message read from its source; null when the source is cut and that is not enough to show
 * it: a cut the reader does not accept (`cut: 'invalid'`), or a ciphertext that was cut (a decrypt step
 * `incomplete`): read the whole message. A signature over a cut body (a verify step `incomplete`) is left
 * unchecked: the body is shown `pending`, the message marked signed, until the reader asks to verify it.
 */
async function fromRaw(msg: Message, src: Source, out: ReaderBody): Promise<ReaderBody | null> {
  const raw = src.raw;
  const r: Results = { decrypted: {}, verdicts: {}, open: [...(current?.open ?? [])], holes: src.holes };
  let mime: MimeMessage;
  try {
    // encrypted parts the reader asked to open while their ciphertext was cut: their steps, now that they have one
    if (current?.openIds?.length) {
      const ids = new Set(current.openIds);
      const steps = messagesOf(await mail.mime(raw, r)).flatMap((x) => x.parts)
        .flatMap((p) => (p.type === 'encrypted' && ids.has(p.id) && p.step ? [p.step] : []));
      r.open = [...new Set([...r.open, ...steps])];
      current.open = r.open;
    }
    mime = await settle(raw, r, getKeys(), verificationKeys);
  } catch (e) {
    // holes the reader refuses (malformed, out of order: a TypeError, as any invalid option): read the whole message
    if (src.holes.length && e instanceof TypeError) return null;
    throw e;
  }
  if (src.holes.length && (mime.cut !== 'valid' || mime.steps.some((s) => s.incomplete && s.kind === 'decrypt'))) return null;
  out.pending = mime.steps.some((s) => s.incomplete);
  out.wholeSize = raw.length + src.holes.reduce((n, h) => n + h.end - h.start, 0);
  const text = await mail.mime(raw, { ...r, prefer: 'text' });
  const decrypts = mime.steps.filter((s) => s.kind === 'decrypt');
  out.encrypted ||= decrypts.length > 0 || mime.parts.some((p) => p.type === 'encrypted');
  out.decrypted = mime.summary.encrypted !== 'none';
  out.signed ||= mime.steps.some((s) => s.kind !== 'decrypt');
  out.badges = messageBadges(mime, msg.from_address ?? null);
  // a verified sender the server's From does not name: the reader shows the one the signature was checked for
  const checked = checkedSender(mime);
  out.sender = checked && senderDiffers(mime, msg.from_address ?? null) ? addressText(checked) : '';
  for (const s of decrypts) {
    const d = r.decrypted[s.id];
    if (d?.status === 'locked') out.locked = true;
    else if (d && d.status !== 'ok') {
      out.badges.push(d.status === 'no-key' ? 'missing_key' : d.status === 'unsupported' ? 'unsupported_alg' : 'decrypt_failed');
      out.error = m.pgp_decryptFailed();
    } else if (s.state === 'failed') out.error = m.pgp_decryptFailed();
  }
  // locked is not failed: nothing was tried yet, and nothing is known of the sender
  out.badges = [...new Set(out.badges)].filter((x) => !out.locked || (x !== 'decrypt_failed' && x !== 'from_unknown'));
  if (out.badges.includes('from_unknown')) out.ownKey = await ownKeyWaits(raw, r);
  if (out.ownKey) out.badges = out.badges.filter((x) => x !== 'from_unknown');
  if (out.pending) out.badges.push('signed');
  out.subject = protectedSubject(mime);
  out.fromSuspicious = mime.outer.from.some((a) => a.suspicious);
  out.reply = replyAddresses(mime);
  out.replyCc = replyAllAddresses(mime);
  out.quotable = quotable(mime);
  out.parts = readerParts(mime);
  out.textParts = readerParts(text).map((p) => (p.kind === 'html' ? { ...p, kind: 'text', text: htmlToPlainText(p.html), html: '' } : p));
  out.html = out.parts.find((p) => p.kind === 'html' && p.depth === 0 && !p.opened)?.html ?? '';
  out.text = out.textParts.filter((p) => p.kind === 'text' && p.depth === 0 && !p.opened).map((p) => p.text).join('\n\n');
  out.mode = out.parts.some((p) => p.kind === 'html' && htmlAddsValue(p.html)) ? 'html' : 'text';
  out.linkChecks = await textLinkChecks([...out.parts, ...out.textParts]);

  // inline images: a decrypted one as a data: URL of its bytes' own image type (the CSP's img-src allows 'self' and
  // data:), per HTML part, and for a forward; any other the server serves by content id (bodyImages), so the body
  // renders without waiting for it and a cut one is never fetched here
  const all = messagesOf(mime);
  const attachment = (id: string) => all.flatMap((x) => x.attachments).find((a) => a.id === id);
  out.cids = {};
  for (const x of all) {
    for (const p of x.parts) {
      if (p.type !== 'html') continue;
      const inline = p.inline.map((i) => ({ contentId: i.contentId, a: attachment(i.attachment) }))
        .filter((i): i is { contentId: string; a: NonNullable<typeof i.a> } => !!i.a?.protection.encrypted);
      if (!inline.length) continue;
      const cid: Record<string, string> = {};
      for (const { contentId, a } of inline) {
        const { bytes: data, type } = await image(src, a.ref, r);
        if (!type) continue;
        cid[contentId] = dataUrl(data, `image/${type}`);
        if (x === mime) (out.forwardCids ??= {})[contentId] = cid[contentId];
      }
      out.cids[p.id] = cid;
    }
  }

  // decrypted attachments (the server has only the ciphertext): offered as files, an image shown by its bytes' type
  const declared: { filename: string; content_type: string }[] = [];
  for (const a of mime.attachments) {
    if (!a.protection.encrypted || a.kind === 'related') continue;
    const { bytes: data, type } = await image(src, a.ref, r);
    const filename = nameApart(a.filename, decryptedFiles);
    decryptedFiles.set(filename, data);
    declared.push({ filename, content_type: a.kind === 'pgp-keys' ? 'application/pgp-keys' : a.contentType });
    const shownType = type ? `image/${type}` : 'application/octet-stream';
    out.files.push({ filename, content_type: shownType, size: a.size, content_id: null, url: blobUrl(data, shownType), risk: a.risk });
  }
  out.importable = await importableKeys(msg, out.encrypted ? declared : msg.attachments);
  void harvestAutocrypt(mime.outer.autocrypt, msg).catch(() => {});
  return out;
}

/**
 * The links of text blocks that ask before they open (sinter-mail's mail.checkLink; a URL written out with a user name
 * before its host, a numeric host, mixed alphabets), by linkKey(): the markup could call mail.checkLink only in a let,
 * which is empty until the lazy package has loaded, so the reader's text links read these.
 */
async function textLinkChecks(parts: ReaderPart[]): Promise<Record<string, LinkCheck>> {
  const out: Record<string, LinkCheck> = {};
  for (const p of parts) {
    if (p.kind !== 'text') continue;
    for (const seg of textSegments(p.text)) {
      if (!seg.href) continue;
      const check = await mail.checkLink(seg.href, seg.text);
      if (linkPrompts(check)) out[linkKey(seg.href, seg.text)] = check;
    }
  }
  return out;
}

function blank(msg: Message): ReaderBody {
  return {
    key: messageKey(msg), message: msg, parts: [], textParts: [], html: '', text: '', quotable: true, mode: 'text',
    encrypted: msg.is_encrypted, decrypted: false, signed: msg.is_signed, locked: false, badges: [], ownKey: null, sender: '', subject: '', fromSuspicious: false, reply: null, replyCc: null, error: '',
    linkChecks: {}, files: [], importable: {}, cids: null, forwardCids: null, pending: false, wholeSize: 0,
  };
}

/**
 * The reader's body of `msg`, read here from its source by sinter-mail's mail.mime, its OpenPGP steps run with the
 * unlocked and trusted keys: from the cut message (its large attachments left on the server), whole when the cut is
 * not enough to show it (a cut ciphertext among them). A signature over a cut attachment is checked once the reader
 * asks (`pending`, mail.verify()): that downloads the attachments.
 */
export async function body(ref: MessageRef, ctx: CallContext): Promise<ReaderBody> {
  const msg = await fetchMessage(ref, ctx, false);
  ctx.signal.throwIfAborted();
  forget();
  const key = messageKey(msg);
  if (current?.key !== key) current = null;
  try {
    const want = current?.whole && current.src.holes.length > 0;
    let src = (!want && current?.src) || await source(msg, !!want);
    ctx.signal.throwIfAborted();
    current = { key, src, open: current?.open ?? [], openIds: current?.openIds, whole: current?.whole };
    let out = await fromRaw(msg, src, blank(msg));
    if (!out) {
      // the cut is not enough (one the reader does not accept, or a step that needs a cut body): the whole message
      ctx.signal.throwIfAborted();
      forget();
      src = await source(msg, true);
      ctx.signal.throwIfAborted();
      current = { ...current, key, src };
      out = await fromRaw(msg, src, blank(msg));   // never null: a whole message has no holes
    }
    ctx.signal.throwIfAborted();
    return out ?? blank(msg);
  } catch (e) {
    if (ctx.signal.aborted) throw ctx.signal.reason;
    // openpgp that could not be loaded (offline, or removed by a deploy) is not a decryption failure
    if (e instanceof SinterError) return { ...blank(msg), error: m.pgp_loadError() };
    if (e instanceof Error && /^\d+$/.test(e.message)) return { ...blank(msg), error: m.mail_bodyError() };
    throw e;
  }
}

/**
 * The header fields of a message as they were received (folded lines and all), from the source its body was read
 * from, else fetched cut: a cut leaves out attachments' bodies only. An encrypted message's are the outer ones.
 */
export async function headers(ref: MessageRef): Promise<string> {
  const src = current?.key === messageKey(ref) ? current.src : await source(ref, false);
  return headerText(src.raw);
}

/** Puts a text on the clipboard. */
export async function copyText(text: string): Promise<void> {
  await navigator.clipboard.writeText(text);
}

/** Asks to verify the signature of the open message (a `pending` body): the reader then reloads its body, read whole. */
export function verify(ref: MessageRef): void {
  if (current?.key === messageKey(ref)) current.whole = true;
}

/**
 * Drops what the open message decrypted (the page was hidden or left): its attachments' blob: URLs and bytes, and the
 * plaintexts sinter-mail's mail.mime keeps in its cache. The reader reads the body again when it is shown.
 */
export function wipe(): void {
  forget();
  void mail.forget();
}

/**
 * Closes the open message as Back would (src/lib/history-back.ts): back to the list it was opened from (null), or,
 * when it was not opened from one (a link, a notification), the query without it, for the page to replace its entry
 * with. Under an open dialog (the draft being written was saved anew, so the copy the reader shows is gone) it waits until that
 * is closed: its history entry is the newer one. `leave` (the overlay's back button): a message that a link on another page opened leads back to that page.
 */
export async function closeMessage(leave?: unknown): Promise<string | null> {
  await dialogsClosed();
  // (without an argument the page gives the call's context here)
  return backTo('uid', leave === true);
}

/**
 * Opens an encrypted part inside the open message (one the reader chose: not the message's own root), by its step,
 * or, in a cut message, by its part id in the whole message (a cut message's steps take no result); the reader then
 * reloads its body.
 */
export function openPart(ref: MessageRef, step: string, part = ''): void {
  if (current?.key !== messageKey(ref)) return;
  if (step && !step.endsWith('#cut')) {
    if (!current.open.includes(step)) current.open = [...current.open, step];
  } else if (part) {
    // a cut message's step (`<part>#cut`, which no step of the whole message matches) or none (its ciphertext was
    // cut, reason 'incomplete'): the whole message is read, the part opened in it by its id
    current.whole = true;
    current.openIds = [...(current.openIds ?? []), part];
  }
}

/** Unlocks the synced OpenPGP vault with this device's passkey; the reader then reloads its body. */
export async function unlock(): Promise<boolean> {
  return await unlockVault();
}

export function unlocked(): boolean {
  return isUnlocked();
}

/** A calendar attachment as a File, for the import dialog (src/components/import-dialog.html). */
export async function icsFile(msg: MessageRef, filename: string, contentType: string): Promise<File> {
  try {
    const data = decryptedFiles.get(filename) ?? await bytes(attachmentUrl(msg, filename));
    return new File([data as BlobPart], filename, { type: contentType || 'text/calendar' });
  } catch {
    throw new Error(m.cal_importError());
  }
}

/** Opens the message in its own window (/mail/view/). */
export function popout(msg: MessageRef | null): void {
  if (!msg) return;
  const params = new URLSearchParams({ account_id: msg.account_id, mailbox: msg.mailbox, uid: String(msg.uid) });
  window.open(pagePath(`/mail/view/?${params}`), '_blank', 'popup=yes,width=980,height=760,noopener,noreferrer');
}

// ── Compose ───────────────────────────────────────────────────────────────────

/**
 * The keys compose may encrypt to: each trusted key with the address it was stored for (an own key with the
 * addresses its user IDs name, matched to the identity), the keys found in mail that wait to be accepted (`pending`,
 * with their user IDs, for compose to offer accepting them), the vault's key fingerprints and the unlocked keys' emails;
 * `unvouched`: the server lists own trusted keys that this browser cannot vouch for until it unlocks the vault.
 */
export async function composeKeys(): Promise<ComposeKeys> {
  const [records, vault] = await Promise.all([listPublicKeys().catch(() => []), readVault().catch(() => null)]);
  const unlockedFps = unlockedFingerprints();
  const vouched = vouchedOwnFingerprints(vault);
  const own = ownKeyFilter(vault, unlockedFps, vouched);
  const keys = [];
  const pending: PendingKey[] = [];
  for (const record of records) {
    try {
      const key = await parsePublicKey(record.armored);
      // a record whose armor is another key than its fingerprint says is no key; an own record the vault does not
      // vouch for counts for nothing (see ownKeyFilter)
      const facts = await keyFacts(key);
      if (facts.fingerprint !== record.fingerprint.toUpperCase()) continue;
      if (record.trust === 'trusted' && (!record.is_own || own(record))) {
        const emails = record.is_own ? facts.emails : [record.email.trim().toLowerCase()].filter(Boolean);
        // (a contact who revoked the address on their key does not want mail to it encrypted to that key any more)
        if (!record.is_own && await hasLeft(key, record.email)) continue;
        keys.push({ fingerprint: record.fingerprint, emails, is_own: record.is_own, quantum: await isQuantumSafe(key) });
      } else if (!record.is_own && record.email) {
        pending.push({ fingerprint: record.fingerprint, email: record.email.trim().toLowerCase(), userIds: facts.userIds, change: keyChanges(record, records) });
      }
    } catch (e) {
      if (e instanceof SinterError) throw e;
      /* skip unreadable keys */
    }
  }
  const unlockedEmails = (await Promise.all(getKeys().map(currentEmails))).flat();
  return {
    keys,
    pending,
    vault: vault && localActiveDevice(vault) ? vault.keys.map((r) => r.fingerprint.toUpperCase()) : [],
    unlocked: unlockedEmails,
    unvouched: unlockedFps.length === 0 && vouched === null && records.some((r) => r.is_own && r.trust === 'trusted'),
  };
}

const unlockedFingerprints = () => getKeys().map((k) => k.getFingerprint().toUpperCase());

/**
 * The keys a message is encrypted to: for each recipient the trusted keys stored for exactly that address (never a
 * key that merely names it in a user ID), and the sender's own trusted keys that `ownKey` matches to the identity.
 */
export function encryptionRecords(records: StoredPublicKey[], recipients: string[], ownKey: (r: StoredPublicKey) => boolean): StoredPublicKey[] {
  const wanted = new Set(recipients.map((e) => e.trim().toLowerCase()));
  return trustedKeys(records).filter((r) => (r.is_own ? ownKey(r) : wanted.has(r.email.trim().toLowerCase())));
}

/**
 * The mail as HTML for a reply or forward to carry (src/lib/mail-format.ts), its inline images still by content id: a
 * decrypted message's (`forwardCids`) written in as data: URLs, since the server has no parts to send for them. null: it
 * has none, or for a reply (`whole`) more than that, such as a list's footer beside it: its text says all then.
 */
export async function original(b: ReaderBody | null, whole = true): Promise<string | null> {
  if (!b?.html || (whole && (b.mode !== 'html' || b.parts.filter((p) => p.depth === 0 && !p.opened && (p.kind === 'html' || p.kind === 'text')).length !== 1))) return null;
  const legacyDisplay = b.parts.some((p) => p.html === b.html && p.legacyDisplay);
  const cids = cidReferencesFromHtml(b.html);
  const body = await mail.parse(b.html, { images: 'allow', cid: Object.fromEntries(cids.map((cid, i) => [cid, b.forwardCids?.[cid] ?? `${CID}${i}`])), dataImages: 32 * 1024 * 1024, legacyDisplay });
  const { originalHtml } = await import('../lib/mail-format.ts');
  // (in the tree's images alone: replaced in the HTML, whatever the sender wrote after such an address would be HTML too)
  return originalHtml(body, (src) => {
    const cid = src.startsWith(CID) ? cids[Number(src.slice(CID.length))] : undefined;
    return cid === undefined ? src : `cid:${cid}`;
  });
}

/** stands for `cid:` while sinter-mail has the tree, which keeps no address of that scheme; then which of the mail's it is */
const CID = 'https://cid.invalid/';

/** The attachments a forward carries (all but the inline images the HTML body references), the names of those that could not be loaded, and the HTML it forwards. */
export async function forwardFiles(msg: Message, b: ReaderBody | null): Promise<{ files: File[]; missing: string[]; html: string | null }> {
  const html = await original(b, false);
  return { ...await attachedFiles(msg, b, new Set(b?.html ? cidReferencesFromHtml(b.html) : [])), html };
}

/**
 * The attachments of the message the reader shows as files, but for the inline images (`inline`, by content id): of an
 * opened encrypted one those that were in it, not the parts that carry the encryption.
 */
async function attachedFiles(msg: Message, b: { files?: DecryptedFile[]; decrypted?: boolean } | null, inline: Set<string>): Promise<{ files: File[]; missing: string[] }> {
  const files: File[] = [];
  const missing: string[] = [];
  for (const att of shownAttachments(msg, !!b?.decrypted)) {
    if (att.content_id && inline.has(att.content_id)) continue;
    try {
      files.push(new File([await bytes(attachmentUrl(msg, att.filename)) as BlobPart], att.filename, { type: att.content_type || 'application/octet-stream' }));
    } catch { missing.push(att.filename); }
  }
  for (const f of b?.files ?? []) {
    const data = decryptedFiles.get(f.filename);
    if (data) files.push(new File([data as BlobPart], f.filename, { type: f.content_type }));
    else missing.push(f.filename);
  }
  return { files, missing };
}

/** An image in the HTML of a message on the server, by its content id; null: it has none of that id. One that could not be asked for is an error: a mail or a draft without it would say less than it shows. */
async function inlineImage(ref: MessageRef, cid: string): Promise<{ type: string; bytes: Uint8Array } | null> {
  const res = await apiFetch(`${messageUrl('proxy-image', ref)}&cid=${encodeURIComponent(cid)}`).catch(() => null);
  if (!res || res.status >= 500) throw new Error(m.mail_pictureError());
  return res.ok ? { type: res.headers.get('content-type') ?? 'image/jpeg', bytes: new Uint8Array(await res.arrayBuffer()) } : null;
}

/** Unlocks the vault for sending (signing, telling the own keys); a failure is the caller's to report. */
async function tryUnlock() {
  try { await unlock(); } catch (e) { if (e instanceof SinterError) throw e; /* the caller reports the missing key */ }
}

/**
 * Builds the (signed, encrypted) MIME message of the draft and sends it with POST /api/email/send-raw, which holds it for
 * HOLD_SECS: until then DELETE /api/email/outgoing takes it back. null: it is sent already.
 */
export async function send(draft: ComposeDraft, identities: Identity[], sign: boolean, ctx: CallContext): Promise<Held | null> {
  // (a save under way would leave its copy in the drafts folder, kept after the sent mail's draft was deleted)
  await draftWork;
  const identity = identities.find((i) => i.identity_id === draft.identity_id);
  if (!identity) throw new Error(m.pgp_composeIdentityMissing());
  const to = parseEnvelopeAddresses(draft.to);
  const cc = parseEnvelopeAddresses(draft.cc);
  const bcc = parseEnvelopeAddresses(draft.bcc);
  const all = [...to, ...cc, ...bcc];
  if (all.length === 0) throw new Error(m.pgp_composeNoRecipients());
  const wrong = all.find((a) => !isPlainAddress(a));
  if (wrong !== undefined) throw new Error(m.mail_badAddress({ address: wrong }));
  const isFrom = async (key: openpgp.Key) => (await currentEmails(key)).includes(identity.email.trim().toLowerCase());
  const signingKeyFor = async () => { for (const k of getKeys()) if (await isFrom(k)) return k; return null; };
  let signingKey = sign ? await signingKeyFor() : null;
  if (sign && !signingKey) {
    await tryUnlock();
    signingKey = await signingKeyFor();
  }
  if (sign && !signingKey) throw new Error(isUnlocked() ? m.pgp_composeNoSigningKey() : m.pgp_composeUnlockSigningKey());

  let encryptionKeys: openpgp.PublicKey[] = [];
  if (draft.encrypt) {
    let keys = await composeKeys();
    // the own keys are known only once the vault was unlocked in this browser: never encrypt to recipients only
    if (keys.unvouched) {
      await tryUnlock();
      keys = await composeKeys();
    }
    if (keys.unvouched) throw new Error(unvouchedNote(keys));
    if (!canEncrypt(draft, identities, keys)) throw new Error(m.pgp_composeMissingKeys({ emails: missingKeys(draft, identities, keys).join(', ') }));
    const [records, vault] = await Promise.all([listPublicKeys(), readVault().catch(() => null)]);
    const own = ownKeyFilter(vault, unlockedFingerprints(), vouchedOwnFingerprints(vault));
    const parsed = new Map<string, openpgp.PublicKey>();
    const mine = new Map(getKeys().map((k) => [k.getFingerprint().toUpperCase(), k]));
    for (const r of trustedKeys(records)) {
      const key = await parsePublicKey(r.armored).catch((e) => { if (e instanceof SinterError) throw e; return null; });
      // a record whose armor is another key than its fingerprint says is no key at all
      if (key && key.getFingerprint().toUpperCase() === r.fingerprint.toUpperCase()) parsed.set(r.fingerprint, (r.is_own && mine.get(r.fingerprint.toUpperCase())?.toPublic()) || key);
    }
    const from = new Set<string>();
    for (const [fp, key] of parsed) if (await isFrom(key)) from.add(fp);
    const ownMatches = (r: StoredPublicKey) => own(r) && from.has(r.fingerprint);
    encryptionKeys = encryptionRecords(records, [...to, ...cc, ...bcc], ownMatches).flatMap((r) => parsed.get(r.fingerprint) ?? []);
  }

  const raw = await buildProtectedMime({
    ...await plainMessage(draft, identity),
    encrypt: draft.encrypt,
    sign,
    encryptionKeys,
    signingKey,
  });
  const form = new FormData();
  form.append('identity_id', draft.identity_id);
  form.append('envelope_to', JSON.stringify(to));
  form.append('envelope_cc', JSON.stringify(cc));
  form.append('envelope_bcc', JSON.stringify(bcc));
  if (raw.length > MAX_MESSAGE_BYTES) throw new Error(m.mail_tooLarge());
  form.append('raw_mime', new Blob([raw as BlobPart], { type: 'message/rfc822' }), 'message.eml');
  if (draft.message_id) form.append('draft_message_id', draft.message_id);
  if (draft.forwards) form.append('forwards', draft.forwards);
  form.append('hold', String(HOLD_SECS));
  return await ctx.request('/api/email/send-raw', { method: 'POST', body: form }) as Held | null;
}

/**
 * The parts of a draft's message that do not depend on OpenPGP: headers, bodies, the pictures in the text and the original, attachments.
 * It is sent as plain text, and as HTML too when that says more: the user formatted something, or the original is HTML.
 * A copy to `keep` always has the HTML, marked so that editing it again finds the draft as it was (draftFromHtml).
 */
async function plainMessage(draft: ComposeDraft, identity: Identity, keep = false) {
  const { signedBody, textAsHtml } = await import('../lib/mail-format.ts');
  const signature = signatureOf(draft, [identity]);
  const pictures = picturesIn(draft);
  const own = signedBody(draft.body, signature, new Set(pictures.map((p) => p.cid)));
  const originalText = draft.originalText ?? '';
  let originalHtml = draft.originalHtml ?? (originalText ? textAsHtml(originalText) : '');

  const inlineImages: { cid: string; contentType: string; bytes: Uint8Array; name?: string }[] = [];
  for (const { cid, file } of pictures) inlineImages.push({ cid, contentType: file.type, bytes: new Uint8Array(await file.arrayBuffer()), name: file.name });
  if (draft.originalHtml && draft.originalRef) {
    for (const cid of cidReferencesFromHtml(draft.originalHtml)) {
      const image = await inlineImage(draft.originalRef, cid);
      if (image) inlineImages.push({ cid, contentType: image.type, bytes: image.bytes });
    }
  }
  if (draft.originalHtml) {
    // (images written into the HTML, a decrypted mail's or an edited draft's, as parts: many mail programs show no data: URLs)
    originalHtml = originalHtml.replace(/ src="data:(image\/[\w.+-]+);base64,([^"]+)"/g, (_, contentType: string, data: string) => {
      const cid = `${crypto.randomUUID()}@caley.local`;
      inlineImages.push({ cid, contentType, bytes: Uint8Array.from(atob(data), (c) => c.charCodeAt(0)) });
      return ` src="cid:${cid}"`;
    });
  }

  const withHtml = keep || !own.plain || draft.originalHtml !== null;
  return {
    identity,
    to: splitAddressList(draft.to),
    cc: splitAddressList(draft.cc),
    subject: draft.subject,
    body: own.text + originalText,
    bodyHtml: withHtml ? (keep ? draftHtml({ ...draft, signature }, own.html, originalHtml) : `<div>${own.html}</div>${originalHtml}`) : undefined,
    inlineImages,
    inReplyTo: draft.in_reply_to,
    references: draft.references,
    attachments: draft.files,
    messageId: draft.message_id,
  };
}

/**
 * A draft's Message-ID when the server can find the draft by it (as its `bare_message_id`: printable ASCII without
 * spaces, quotes, backslashes or `<>`, an `@`, at most 250 characters); null otherwise, and saving gives it a new one.
 */
export function draftId(id: string | null): string | null {
  const bare = id?.trim().replace(/^<(.*)>$/, '$1') ?? '';
  return bare.length <= 250 && bare.includes('@') && /^[\x21-\x7e]+$/.test(bare) && !/["\\<>]/.test(bare) ? bare : null;
}

/** A signature as the Markdown of the mail's text, to change it there (signatureInText). */
export async function signatureText(signature: string): Promise<string> {
  return (await import('../lib/note-text.ts')).noteForEditor(signature);
}

/** Saves and deletions of drafts, one after another: a later save replaces the earlier copy, a deletion finds it. */
let draftWork: Promise<unknown> = Promise.resolve();
function inTurn<T>(work: () => Promise<T>): Promise<T> {
  const done = draftWork.then(work);
  draftWork = done.catch(() => {});
  return done;
}

/** saveDraft() for the draft that keeps itself: it may be closed by the time this fails, so a failure is an answer too. */
export async function keepDraft(draft: ComposeDraft, identities: Identity[], ctx: CallContext): Promise<KeptDraft> {
  try {
    await inTurn(() => saveDraft(draft, identities, ctx));
    return { draft, error: '', noFolder: false };
  } catch (e) {
    const { status = null, detail = null, stale = false, message = '' } = e as Partial<SinterError>;
    const noFolder = status === 409;
    const why = noFolder ? m.mail_noDraftsMailbox() : e instanceof SinterError ? detail ?? m.mail_draftSaveError() : message || m.mail_draftSaveError();
    return { draft, error: loadErrorOr({ stale }, why), noFolder };
  }
}

/** Deletes the draft's saved copy, if there is one (DELETE /api/email/draft); answers the draft and `undo`, whether it can be opened again. */
export async function dropDraft(draft: ComposeDraft, undo: boolean, ctx: CallContext): Promise<{ draft: ComposeDraft; undo: boolean }> {
  const { identity_id, message_id } = draft;
  if (message_id) await inTurn(() => ctx.request(`/api/email/draft?${new URLSearchParams({ identity_id, message_id })}`, { method: 'DELETE' }));
  return { draft, undo };
}

/** Where a draft was kept (POST /api/email/draft). */
export interface DraftSaved { mailbox: string; message_id: string }

/**
 * Keeps the draft in its identity's account's Drafts folder (POST /api/email/draft), replacing the copy saved before
 * (`message_id`, which the markup keeps from the result). Never an encrypted draft, nor one with decrypted content: the
 * server would keep it in clear (the compose dialog does not offer it then).
 */
export async function saveDraft(draft: ComposeDraft, identities: Identity[], ctx: CallContext): Promise<DraftSaved> {
  if (draft.encrypt || draft.decrypted) throw new Error(m.mail_draftNotEncrypted());
  const identity = identities.find((i) => i.identity_id === draft.identity_id);
  if (!identity) throw new Error(m.pgp_composeIdentityMissing());
  const message_id = draft.message_id ?? newMessageId(identity.email);
  const raw = await buildProtectedMime({
    ...await plainMessage({ ...draft, message_id }, identity, true),
    draftBcc: splitAddressList(draft.bcc),
    draftForwards: draft.forwards,
    encrypt: false,
    sign: false,
    encryptionKeys: [],
    signingKey: null,
  });
  const form = new FormData();
  form.append('identity_id', draft.identity_id);
  if (raw.length > MAX_MESSAGE_BYTES) throw new Error(m.mail_tooLarge());
  form.append('raw_mime', new Blob([raw as BlobPart], { type: 'message/rfc822' }), 'draft.eml');
  return await ctx.request('/api/email/draft', { method: 'POST', body: form }) as DraftSaved;
}

/** What a draft saved here holds (draftFromHtml), the original's inline images written in: saving it again replaces the message they are in. */
async function keptDraft(msg: Message, html: string) {
  const { signedBody, textAsHtml } = await import('../lib/mail-format.ts');
  const cids = new Set(cidReferencesFromHtml(html));
  const kept = draftFromHtml(html, (markdown, signature) => signedBody(markdown, signature, cids).html, textAsHtml);
  if (!kept) return null;
  const pictures: ComposePicture[] = [];
  for (const cid of cids) {
    if (!kept.body.includes(`](cid:${cid}`)) continue;
    // (one that does not load is no draft to go on with: saving it would replace the only copy)
    const res = await apiFetch(`${messageUrl('proxy-image', msg)}&cid=${encodeURIComponent(cid)}`);
    if (!res.ok) throw new Error(m.mail_bodyError());
    const type = res.headers.get('content-type') ?? 'image/png';
    const name = msg.attachments.find((a) => a.content_id === cid)?.filename || `image.${type.slice(6)}`;
    pictures.push({ cid, file: new File([await res.arrayBuffer()], name, { type }) });
  }
  const images: Record<string, string> = {};
  for (const cid of cidReferencesFromHtml(kept.originalHtml ?? '')) {
    const image = await inlineImage(msg, cid);
    if (image) images[cid] = dataUrl(image.bytes, image.type);
  }
  return { ...kept, pictures, originalHtml: kept.originalHtml && withInlineImages(kept.originalHtml, images), originalRef: kept.originalText === null ? null : refOf(msg) };
}

/**
 * A saved draft (a message of a Drafts folder) as the compose dialog's draft: its recipients (the Bcc from
 * Message.draft), subject, what was written and the original below it (draftFromHtml; a draft of another program: the reader's text,
 * `b.text`), the message it answers, its attachments as files, and its
 * Message-ID, so saving it again replaces it and sending it deletes it. From the identity of its sender's address.
 */
export async function editDraft(msg: Message, b: { text: string; html?: string; decrypted?: boolean; files?: DecryptedFile[] } | null, identities: Identity[]): Promise<ComposeDraft> {
  // the draft's own account's identity: saving or sending it from another account would leave it behind
  const own = identities.filter((i) => i.account_id === msg.account_id);
  const from = msg.from_address?.toLowerCase() ?? '';
  const identity = own.find((i) => i.email.toLowerCase() === from) ?? own.find((i) => i.is_default) ?? own[0];
  const kept = b?.html ? await keptDraft(msg, b.html) : null;
  const { files, missing } = await attachedFiles(msg, b, new Set(kept && b?.html ? cidReferencesFromHtml(b.html) : []));
  // (opened without one, it would be saved without it in place of the only copy)
  if (missing.length) throw new Error(m.mail_attachmentsNotLoaded({ names: missing.join(', ') }));
  const cc = msg.cc.join(', ');
  const bcc = (msg.draft?.bcc ?? []).join(', ');
  const encrypted = msg.is_encrypted || !!b?.decrypted;
  return {
    mode: 'new', identity_id: identity?.identity_id ?? '',
    to: msg.to.join(', '), cc, bcc, subject: msg.subject ?? '', body: textAsMarkdown(b?.text ?? ''), ccOpen: !!(cc || bcc),
    in_reply_to: msg.draft?.in_reply_to ?? null, references: msg.draft?.references ?? null,
    originalHtml: null, originalText: null, originalRef: null, pictures: [], ...kept, files,
    // (the identity's own again, so that it goes with the sender chosen; another program's draft has it in its text)
    signature: kept && kept.signature === identity?.signature ? null : kept?.signature ?? '',
    // an encrypted draft (another client's) stays encrypted: its text was decrypted here, and is not saved in clear
    encrypt: encrypted, decrypted: encrypted, sign: false, signOptOut: false,
    message_id: draftId(msg.message_id), forwards: msg.draft?.forwards ?? null,
  };
}

/**
 * Takes the files pasted, dropped or chosen in the editor in `#email-text`: a picture stands in the text where it was put, any
 * other file is to be attached. A photo in the text does not say where it was taken. One that cannot be read leaves nothing in the
 * text (`failed`).
 */
export async function place({ files }: RtFiles): Promise<{ pictures: ComposePicture[]; files: File[]; failed: boolean }> {
  const editor = document.getElementById('email-text');
  const took = { pictures: [] as ComposePicture[], files: [] as File[] };
  let failed = false;
  for (const { id, file } of files) {
    try {
      const type = fileType(new Uint8Array(await file.slice(0, 32).arrayBuffer()));
      if (!type?.startsWith('image/')) {
        took.files.push(file);
        await placeFile(editor, id, null);
        continue;
      }
      const picture = new File([withoutLocation(new Uint8Array(await file.arrayBuffer())) as BlobPart], file.name, { type });
      const bitmap = await createImageBitmap(picture).catch(() => null);
      const cid = `${crypto.randomUUID()}@caley.local`;
      took.pictures.push({ cid, file: picture });
      await placeFile(editor, id, pictureMarkdown(cid, bitmap?.width ?? null), { block: true });
      bitmap?.close();
    } catch (e) {
      if (e instanceof SinterError) throw e;
      failed = true;
      await placeFile(editor, id, null);
    }
  }
  return { ...took, failed };
}

/**
 * A message another page asked to compose (share as e-mail: subject and one attachment), once; or the `mailto:` link
 * the page was opened with (`?compose=`, the URL of a mailto handler, `registerProtocolHandler`),
 * taken out of the URL so a reload does not open it again.
 */
export function pendingCompose(): PendingCompose | null {
  const url = new URL(location.href);
  if (url.searchParams.has('compose')) {
    const mailto = parseMailto(url.searchParams.get('compose'));
    url.searchParams.delete('compose');
    history.replaceState(history.state, '', url);
    if (mailto) return { ...mailto, files: [] };
  }
  const pending = sessionStorage.getItem('caley_compose');
  if (!pending) return null;
  sessionStorage.removeItem('caley_compose');
  try {
    const { subject, filename, mimeType, content } = JSON.parse(pending);
    return { subject, files: [new File([content], filename, { type: mimeType })] };
  } catch {
    return null;
  }
}
