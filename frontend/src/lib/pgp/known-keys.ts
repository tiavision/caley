// Which public keys count, and for which addresses: the stored ones the user trusts, and the user's own as far as the
// vault vouches for them. Signatures on mail (src/actions/mail.ts) and on keys (key-signatures.ts) are checked with them.
import { SinterError } from '@tiaforge-ui/sinter';
import * as openpgp from 'openpgp';
import type { StoredPublicKey } from './public-keys.ts';
import type { VaultData } from './vault.ts';

// openpgp.enums.signature's (its values cannot be read before openpgp, a lazy package, is loaded)
const certGeneric = 0x10 as openpgp.enums.signature.certGeneric;

/** A public key caley knows, with the addresses it is trusted for: the ones it was stored under, or an own key's user IDs. */
export interface KnownKey { key: openpgp.PublicKey; addresses: string[] }

/**
 * The trusted stored keys, one per fingerprint, each with every address it was stored for. The user's own keys (the
 * vault's `unlocked` ones, and the records `own` vouches for, ownKeyFilter) count for every address their user
 * IDs name: the server keeps an own key under its first user ID's address only, and mail is signed with it for any.
 */
export async function knownKeys(
  records: StoredPublicKey[], unlocked: openpgp.PrivateKey[] = [], own: (r: StoredPublicKey) => boolean = () => false,
): Promise<KnownKey[]> {
  const mine = new Map(unlocked.map((k) => [k.getFingerprint().toUpperCase(), k.toPublic()]));
  const byFingerprint = new Map<string, { armored: string; own: boolean; addresses: Set<string> }>();
  for (const r of records) {
    if (r.trust !== 'trusted') continue;
    const fp = r.fingerprint.toUpperCase();
    const entry = byFingerprint.get(fp) ?? { armored: r.armored, own: false, addresses: new Set<string>() };
    if (r.email) entry.addresses.add(r.email.trim().toLowerCase());
    if (own(r)) Object.assign(entry, { armored: r.armored, own: true });
    byFingerprint.set(fp, entry);
  }
  const out: KnownKey[] = [];
  for (const [fp, key] of mine) {
    out.push({ key, addresses: [...new Set([...byFingerprint.get(fp)?.addresses ?? [], ...await certifiedAddresses(key)])] });
  }
  for (const [fp, entry] of byFingerprint) {
    if (mine.has(fp)) continue;
    try {
      const key = await openpgp.readKey({ armoredKey: entry.armored });
      // an own record's armor comes from the server: only the key the vault vouches for speaks for its user IDs
      const ids = entry.own && key.getFingerprint().toUpperCase() === fp ? await certifiedAddresses(key) : [];
      out.push({ key, addresses: [...new Set([...entry.addresses, ...ids])] });
    } catch (e) {
      if (e instanceof SinterError) throw e;
      // a corrupt stored record cannot verify anything
    }
  }
  return out;
}

/**
 * The addresses of an own key's user IDs that the key itself certifies (reading a key does not check that), revoked
 * ones too: mail that was sent and signed from them is still the user's.
 */
async function certifiedAddresses(key: openpgp.PublicKey): Promise<string[]> {
  const out: string[] = [];
  for (const user of key.users) {
    const email = user.userID?.email?.trim().toLowerCase();
    if (!email) continue;
    const data = { userID: user.userID, userAttribute: null, key: key.keyPacket };
    for (const own of user.selfCertifications) {
      if (await own.verify(key.keyPacket, certGeneric, data).then(() => true, () => false)) { out.push(email); break; }
    }
  }
  return out;
}

/**
 * Which stored keys marked `is_own` are the user's own, for encrypting to them and for the addresses they sign for
 * (knownKeys): `is_own` and the server's vault are what requests in the session wrote, so only the vault vouches for
 * them: the unlocked keys (`unlocked`, opened with a passkey), and the keys of the last manifest this browser validated or wrote (`vouched`, vouchedOwnFingerprints: kept
 * in this browser), of those the server's vault still holds. Without either (this browser never unlocked the vault
 * since the checkpoints kept its keys, or it is no device of the vault) no record is the user's own: nothing is
 * encrypted to keys the server alone names, and compose asks to unlock the vault first (ComposeKeys.unvouched).
 */
export function ownKeyFilter(vault: Pick<VaultData, 'keys'> | null, unlocked: string[], vouched: string[] | null): (r: StoredPublicKey) => boolean {
  const inVault = vault ? new Set(vault.keys.map((k) => k.fingerprint.toUpperCase())) : null;
  const own = new Set([...unlocked, ...(vouched ?? []).filter((fp) => !inVault || inVault.has(fp.toUpperCase()))].map((fp) => fp.toUpperCase()));
  return (r) => r.is_own && own.has(r.fingerprint.toUpperCase());
}
