// Other people's signatures on a public key (OpenPGP certifications: "this key belongs to this identity"), for the
// settings to show. They are shown only: no key is trusted because of one.
import { SinterError } from '@tiaforge-ui/sinter';
import * as openpgp from 'openpgp';
import type { KnownKey } from './known-keys.ts';

/** What one signer's latest signature on one identity of a key says. */
export interface KeySignature {
  /** the signer's key ID as the signature names it (uppercase hex): a claim, unless the signature is verified */
  keyId: string;
  /** the user ID it confirms */
  identity: string;
  /**
   * `verified` with a key the user trusts; `withdrawn` by its signer; `expired`; `failed`: it names a trusted key but
   * does not check out with it; `unknown`: made with a key the user does not trust or have
   */
  state: 'verified' | 'withdrawn' | 'expired' | 'failed' | 'unknown';
  /** the addresses the signer's key is trusted for; empty while the signature is not proven to be the signer's */
  signer: string[];
  /** made with one of the user's own keys */
  own: boolean;
}

/** A key's signatures, those of trusted signers first, and how many of unknown signers `list` leaves out. */
export interface KeySignatures { list: KeySignature[]; more: number }

// Anyone can add signatures to a public key, so a key can come with thousands of them.
const MAX_CHECKED = 200;
const MAX_UNKNOWN = 20;

// openpgp.enums.signature's (its values cannot be read before openpgp, a lazy package, is loaded)
const certGeneric = 0x10 as openpgp.enums.signature.certGeneric;
const certRevocation = 0x30 as openpgp.enums.signature.certRevocation;

const ORDER = { verified: 0, withdrawn: 1, expired: 2, failed: 3, unknown: 4 } as const;

/** `key`'s signatures by others, checked with the keys that count (knownKeys); `mine`: the user's own fingerprints. */
export async function signaturesOn(key: openpgp.Key, signers: KnownKey[], mine: ReadonlySet<string>): Promise<KeySignatures> {
  const byId = new Map(signers.map((s) => [s.key.getKeyID().toHex(), s]));
  const known: KeySignature[] = [];
  const unknown = new Map<string, KeySignature>();
  let checked = 0;
  for (const user of key.users) {
    const identity = user.userID?.userID;
    // an identity the key itself does not (or no longer) claim is nobody's to confirm
    if (!identity || !await user.verify().then(() => true, unproven)) continue;
    const bySigner = new Map<string, openpgp.SignaturePacket[]>();
    for (const signature of user.otherCertifications) {
      const id = signature.issuerKeyID.toHex();
      if (byId.has(id)) bySigner.set(id, [...bySigner.get(id) ?? [], signature]);
      else unknown.set(`${id} ${identity}`, { keyId: id.toUpperCase(), identity, state: 'unknown', signer: [], own: false });
    }
    for (const [id, signatures] of bySigner) {
      const signer = byId.get(id)!;
      let state: KeySignature['state'] = 'failed';
      // the latest one that is the signer's counts, whatever forged ones stand beside it
      for (const signature of signatures.sort((a, b) => Number(b.created) - Number(a.created))) {
        if (checked++ >= MAX_CHECKED) break;
        state = await check(user, key, signature, signer.key);
        if (state !== 'failed') break;
      }
      const proven = state !== 'failed';
      known.push({
        keyId: id.toUpperCase(), identity, state,
        signer: proven ? signer.addresses : [],
        own: proven && mine.has(signer.key.getFingerprint().toUpperCase()),
      });
    }
  }
  known.sort((a, b) => ORDER[a.state] - ORDER[b.state]);
  return { list: [...known, ...[...unknown.values()].slice(0, MAX_UNKNOWN)], more: Math.max(0, unknown.size - MAX_UNKNOWN) };
}

/**
 * One signature, checked with the signer's primary key, which is the one that signs keys. (openpgp's
 * user.verifyCertificate refuses a primary key that may sign keys but no messages, as many people's are, and takes a
 * signature renewed after a withdrawal for a withdrawn one.)
 */
async function check(user: openpgp.User, key: openpgp.Key, signature: openpgp.SignaturePacket, signer: openpgp.PublicKey): Promise<KeySignature['state']> {
  const data = { userID: user.userID, userAttribute: null, key: key.keyPacket };
  const holds = (s: openpgp.SignaturePacket, type: openpgp.enums.signature, date: Date | null) =>
    s.verify(signer.keyPacket, type, data, date as Date).then(() => true, unproven);
  // null: without its expiry, which is told apart from a signature that is not the signer's
  if (!await holds(signature, certGeneric, null)) return 'failed';
  // a signer's key revoked or expired by then signs nothing any more
  if (!signature.created || !await signer.verifyPrimaryKey(signature.created).then(() => true, unproven)) return 'failed';
  for (const revocation of user.revocationSignatures) {
    if (!revocation.issuerKeyID.equals(signature.issuerKeyID) || Number(revocation.created) < Number(signature.created)) continue;
    if (await holds(revocation, certRevocation, null)) return 'withdrawn';
  }
  return await holds(signature, certGeneric, new Date()) ? 'verified' : signature.isExpired() ? 'expired' : 'failed';
}

function unproven(e: unknown): false {
  if (e instanceof SinterError) throw e;   // openpgp could not be loaded: says nothing about the signature
  return false;
}
