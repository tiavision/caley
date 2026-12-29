// `pgpKeys` actions: senders' public keys on the settings page (src/components/pgp-settings.html).
// keyFile() reads a key file for the import dialogs' textareas. Parsing a key needs openpgp (a lazy package, loaded by
// sinter on the first call); listing, storing, accepting and deleting are plain requests in the markup.
import { armorBinaryKey, isQuantumSafe } from '../lib/pgp/keyring.ts';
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
  const facts = keyFacts(key);
  const changes = facts.emails.filter((email) => keyChanges({ fingerprint: facts.fingerprint, email }, all));
  return { body: { ...publicKeyBody(key, 'imported'), email: facts.emails[0] ?? '' }, facts, sender: '', claimsAddress: true, changes };
}

/** What a stored key says of itself, for the dialog that accepts it; rejects a record whose armor is another key. */
export async function storedKeyFacts(record: StoredPublicKey): Promise<KeyFacts> {
  const facts = keyFacts(await parsePublicKey(record.armored));
  if (facts.fingerprint !== record.fingerprint.toUpperCase()) throw new Error(m.pgp_storedKeyMismatch());
  return facts;
}

/** The fingerprints of the stored keys that are safe to encrypt to against quantum computers. */
export async function quantumSafe(records: StoredPublicKey[]): Promise<string[]> {
  const safe = await Promise.all(records.map((r) => parsePublicKey(r.armored).then(isQuantumSafe).catch((e) => { if (e instanceof SinterError) throw e; return false; })));
  return records.filter((_, i) => safe[i]).map((r) => r.fingerprint);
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
