// What the pages show of OpenPGP public keys before one is trusted (src/components/pgp-key-facts.html, the settings'
// key list, the reader's key import, compose's waiting keys): pure, no openpgp (every page imports the helpers).
// A key counts (signatures, encryption) only once the user trusted it: imported it, or accepted one found in mail,
// after seeing its full fingerprint and user IDs; and only for the address it was stored for.
import { m } from '@tiaforge-ui/sinter/messages';
import type { PublicKeyBody, StoredPublicKey } from './pgp/public-keys.ts';
import type { KeySignature, KeySignatures } from './pgp/key-signatures.ts';
import type { Message } from './MailTypes.ts';
import { folderKind } from './mailUtils.ts';

/** What a key says of itself: its fingerprint and user IDs (`Name <addr>`), and the addresses among them. */
export interface KeyFacts { fingerprint: string; userIds: string[]; emails: string[] }

/**
 * A key about to be stored as trusted (the settings' import, the reader's import button): the body of POST /pgp/key,
 * what the key says of itself, the address it is offered for (`sender`: the message's sender, Message.from_address,
 * '' when it has no single one; '' in Settings), whether the key names it (`claimsAddress`: then `body.email` is that
 * address; else the user chooses one of `facts.emails`, `body.email` empty until then), and the key's addresses for
 * which another key is trusted (`changes`: importing it for one is a key change, which replaces that key).
 */
export interface KeyCandidate { body: PublicKeyBody; facts: KeyFacts; sender: string; claimsAddress: boolean; changes: string[] }

/**
 * A key attached to a message from `sender` (Message.from_address), to import: for the sender's address only when the
 * key names it; `all` the stored keys, for its key changes.
 */
export function attachedKey(body: PublicKeyBody, facts: KeyFacts, sender: string | null, all: StoredPublicKey[] = []): KeyCandidate {
  const address = sender?.trim().toLowerCase() ?? '';
  const claimsAddress = !!address && facts.emails.includes(address);
  const changes = facts.emails.filter((email) => keyChanges({ fingerprint: facts.fingerprint, email }, all));
  return { body: { ...body, email: claimsAddress ? address : '' }, facts, sender: address, claimsAddress, changes };
}

/**
 * Whether the Autocrypt key of an opened message is kept (stored waiting to be accepted) for its sender's address: not
 * from a mail the account's own mail server says failed its sender's check (`sender.auth` `fail`), nor from one in a
 * Junk or Trash mailbox (the message's own, also in a virtual folder): anyone can write a From, and such mail is the
 * forged kind. A key attached to the mail is still imported when the user chooses to.
 */
export function harvestsAutocrypt(msg: Pick<Message, 'mailbox' | 'from_address' | 'sender'>): boolean {
  if (!msg.from_address || msg.sender?.auth?.result === 'fail') return false;
  const kind = folderKind(msg.mailbox);
  return kind !== 'junk' && kind !== 'trash';
}

/** A key found in mail that waits to be accepted; `change`: another key is trusted for its address. */
export interface PendingKey { fingerprint: string; email: string; userIds: string[]; change: boolean }

/** A fingerprint in groups of four, as people compare them: `ABCD 1234 …`. */
export function fingerprintText(fingerprint: string): string {
  return fingerprint.toUpperCase().replace(/[^0-9A-F]/g, '').replace(/(.{4})(?=.)/g, '$1 ');
}

/** The stored key's state: 'own', 'trusted', 'waiting' (found in mail) or 'change' (waiting, while another key is trusted for its address). */
export function keyState(key: StoredPublicKey, all: StoredPublicKey[]): 'own' | 'trusted' | 'waiting' | 'change' {
  if (key.is_own) return 'own';
  if (key.trust === 'trusted') return 'trusted';
  return keyChanges(key, all) ? 'change' : 'waiting';
}

/** Whether another key, trusted and not the user's own, is stored for this key's address. */
export function keyChanges(key: Pick<StoredPublicKey, 'fingerprint' | 'email'>, all: StoredPublicKey[]): boolean {
  const email = key.email.trim().toLowerCase();
  return !!email && all.some((k) => !k.is_own && k.trust === 'trusted' && k.email.trim().toLowerCase() === email &&
    k.fingerprint.toUpperCase() !== key.fingerprint.toUpperCase());
}

export function keyStateLabel(state: 'own' | 'trusted' | 'waiting' | 'change'): string {
  switch (state) {
    case 'trusted': return m.pgp_keyTrusted();
    case 'waiting': return m.pgp_keyWaiting();
    case 'change': return m.pgp_keyChanged();
    default: return '';
  }
}

/** Who made a signature on a key: "You", the addresses the signer's key is trusted for, else only the key ID it names. */
export function signerName(s: KeySignature): string {
  if (s.own) return m.pgp_signedByYou();
  return s.signer.join(', ') || m.pgp_signerKeyId({ id: fingerprintText(s.keyId) });
}

export function signatureLabel(state: KeySignature['state']): string {
  switch (state) {
    case 'verified': return m.pgp_signatureVerified();
    case 'withdrawn': return m.pgp_signatureWithdrawn();
    case 'expired': return m.pgp_signatureExpired();
    case 'failed': return m.pgp_signatureFailed();
    default: return m.pgp_signatureUnknown();
  }
}

/** The line that opens a key's signatures: how many there are, and how many of them are verified. */
export function signaturesTitle(s: KeySignatures): string {
  const verified = s.list.filter((x) => x.state === 'verified').length;
  const count = String(s.list.length + s.more);
  return verified ? m.pgp_signaturesVerified({ count, verified: String(verified) }) : m.pgp_signatures({ count });
}
