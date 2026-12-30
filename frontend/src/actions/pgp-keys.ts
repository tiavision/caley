// `pgpKeys` actions: senders' public keys on the settings page (src/components/pgp-settings.html).
// keyFile() reads a key file for the import dialogs' textareas. Parsing a key needs openpgp (a lazy package, loaded by
// sinter on the first call); listing, storing, accepting and deleting are plain requests in the markup.
import { armorBinaryKey, isQuantumSafe } from '../lib/pgp/keyring.ts';
import { signaturesOn, type KeySignatures } from '../lib/pgp/key-signatures.ts';
import { knownKeys, ownKeyFilter } from '../lib/pgp/known-keys.ts';
import { getKeys } from '../lib/pgp/session.ts';
import type { VaultView } from '../lib/pgp/vault-steps.ts';
import { readVault, vouchedOwnFingerprints } from '../lib/pgp/vault.ts';
import { keyFacts, parsePublicKey, publicKeyBody, type StoredPublicKey } from '../lib/pgp/public-keys.ts';
import { keyChanges, type KeyCandidate, type KeyFacts } from '../lib/pgp-keys.ts';
import { SinterError } from '@tiaforge-ui/sinter';
import { m } from '@tiaforge-ui/sinter/messages';

/**
 * Reads an armored public key for the import dialog, which shows its fingerprint and user IDs before it is stored
 * (POST /pgp/key, trusted) for the address chosen there: the key's first, unless the user picks another of its own.
 * `all` (the stored keys) gives its key changes: the key's addresses another sender's key is trusted for, warned of
 * in the dialog and replaced only then (`replace`).
 */
export async function publicKey(armored: string, all: StoredPublicKey[] = []): Promise<KeyCandidate> {
  const key = await parsePublicKey(armored);
  const facts = await keyFacts(key);
  const changes = facts.emails.filter((email) => keyChanges({ fingerprint: facts.fingerprint, email }, all));
  return { body: { ...await publicKeyBody(key, 'imported'), email: facts.emails[0] ?? '' }, facts, sender: '', claimsAddress: true, changes };
}

/** What a stored key says of itself, for the dialog that accepts it; rejects a record whose armor is another key. */
export async function storedKeyFacts(record: StoredPublicKey): Promise<KeyFacts> {
  const facts = await keyFacts(await parsePublicKey(record.armored));
  if (facts.fingerprint !== record.fingerprint.toUpperCase()) throw new Error(m.pgp_storedKeyMismatch());
  return facts;
}

/** The fingerprints of the stored keys that are safe to encrypt to against quantum computers. */
export async function quantumSafe(records: StoredPublicKey[]): Promise<string[]> {
  const safe = await Promise.all(records.map((r) => parsePublicKey(r.armored).then(isQuantumSafe).catch((e) => { if (e instanceof SinterError) throw e; return false; })));
  return records.filter((_, i) => safe[i]).map((r) => r.fingerprint);
}

/**
 * Other people's signatures on the stored keys, by the keys' fingerprints; keys without any are left out. An unlocked
 * own key is read from the vault, not from the server's copy of it (`_view`, the page's vault: read again as it changes).
 */
export async function signatures(records: StoredPublicKey[], _view: VaultView): Promise<Record<string, KeySignatures>> {
  const vault = await readVault().catch(() => null);
  const unlocked = new Map(getKeys().map((k) => [k.getFingerprint().toUpperCase(), k]));
  const own = ownKeyFilter(vault, [...unlocked.keys()], vouchedOwnFingerprints(vault));
  const signers = await knownKeys(records, [...unlocked.values()], own);
  const mine = new Set([...unlocked.keys(), ...records.filter(own).map((r) => r.fingerprint.toUpperCase())]);
  const found = await Promise.all(records.map(async (r) => {
    const fingerprint = r.fingerprint.toUpperCase();
    try {
      const key = unlocked.get(fingerprint) ?? await parsePublicKey(r.armored);
      if (key.getFingerprint().toUpperCase() !== fingerprint) return null;
      return [r.fingerprint, await signaturesOn(key, signers, mine)] as const;
    } catch (e) {
      if (e instanceof SinterError) throw e;
      return null;   // a corrupt stored key
    }
  }));
  return Object.fromEntries(found.filter((f) => f !== null && f[1].list.length > 0) as [string, KeySignatures][]);
}

/**
 * The armored text of a chosen key file (.asc as it is, a binary .gpg/.pgp key armored here), for an import
 * dialog's textarea; '' when the picker was cancelled. Rejects when the file holds no OpenPGP key.
 */
export async function keyFile(file: File | undefined): Promise<string> {
  if (!file) return '';
  const bytes = new Uint8Array(await file.arrayBuffer());
  const text = new TextDecoder().decode(bytes);
  if (text.includes('-----BEGIN PGP ')) return text.trim();
  return armorBinaryKey(bytes);
}
