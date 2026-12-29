// openpgp.js wrappers for keys: import, generation, identities. Reading mail (decrypting, verifying) is
// steps.ts, for the steps sinter-mail's mail.mime asks for.

import * as openpgp from 'openpgp';

/** Import and decrypt a private key from armored text + passphrase. */
export async function importPrivateKey(armored: string, passphrase: string): Promise<openpgp.PrivateKey> {
  const key = await openpgp.readPrivateKey({ armoredKey: armored });
  if (key.isDecrypted()) return key;
  const decrypted = await openpgp.decryptKey({ privateKey: key, passphrase });
  return decrypted;
}

/**
 * Generate a new private key (no expiry) for one User ID: Ed25519 signing, and two encryption subkeys, Curve25519 for
 * programs that know no other and ML-KEM-768+X25519 (RFC 9980, safe against quantum computers), which those that know
 * it use. Signatures stay Ed25519: post-quantum ones need a v6 key, which most programs refuse whole.
 */
export async function generatePrivateKey(identity: openpgp.UserID): Promise<openpgp.PrivateKey> {
  const { privateKey } = await openpgp.generateKey({ type: 'ecc', curve: 'curve25519Legacy', userIDs: [identity], format: 'object',
    subkeys: [{ type: 'ecc', curve: 'curve25519Legacy' }, { type: 'pqc' }] });
  return privateKey;
}

/** Whether what is encrypted to the key now is safe against quantum computers (its subkey for that is ML-KEM). */
export async function isQuantumSafe(key: openpgp.Key): Promise<boolean> {
  const to = await key.getEncryptionKey().catch(() => null);
  return to?.getAlgorithmInfo().algorithm === 'mlkem768X25519';
}

/** The key with a post-quantum encryption subkey besides its own ones: its fingerprint stays, and so does what the
 *  others open. */
export async function addQuantumSubkey(privateKey: openpgp.PrivateKey): Promise<openpgp.PrivateKey> {
  return await privateKey.addSubkey({ type: 'pqc' });
}

/**
 * The stored key `known` with what a newer copy of it (`found`, in a mail) adds: encryption and signing subkeys, and
 * newer signatures on its own user IDs. null when that is nothing. The key itself must have signed what is added, so
 * the copy need not be trusted; new user IDs are left out.
 */
export async function withNewerCopy(known: openpgp.PublicKey, found: openpgp.PublicKey): Promise<openpgp.PublicKey | null> {
  if (known.getFingerprint() !== found.getFingerprint()) return null;
  const copy = await openpgp.readKey({ binaryKey: found.write() });
  const ids = new Set(known.users.map((u) => u.userID?.userID));
  copy.users = copy.users.filter((u) => u.userID && ids.has(u.userID.userID));
  const signed = await Promise.all(copy.subkeys.map((s) => s.verify().then(() => true, () => false)));
  copy.subkeys = copy.subkeys.filter((_, i) => signed[i]);
  const merged = await known.update(copy);
  return merged.write().length > known.write().length ? merged : null;
}

/** The first key of a binary (unarmored) key file, ASCII-armored; a protected private key stays protected. */
export async function armorBinaryKey(binaryKey: Uint8Array): Promise<string> {
  const [key] = await openpgp.readKeys({ binaryKeys: binaryKey });
  if (!key) throw new Error('no key in file');
  return key.armor();
}

/** Return the primary fingerprint (uppercase hex) of a private or public key. */
export function getFingerprint(key: openpgp.Key): string {
  return key.getFingerprint().toUpperCase();
}

/** Return the primary email from the key's User ID. */
export function getPrimaryEmail(key: openpgp.Key): string {
  const uid = key.users[0]?.userID?.email ?? '';
  return uid;
}

export interface KeyIdentity {
  name: string;
  email: string;
  comment: string;
  userID: string;
}

/** Return all textual User IDs certified on a key. */
export function getKeyIdentities(key: openpgp.Key): KeyIdentity[] {
  return key.users.flatMap(user => user.userID ? [{
    name: user.userID.name,
    email: user.userID.email,
    comment: user.userID.comment,
    userID: user.userID.userID,
  }] : []);
}

/** Self-certify another User ID while retaining existing key certifications. */
export async function addKeyIdentity(
  privateKey: openpgp.PrivateKey,
  identity: openpgp.UserID,
): Promise<openpgp.PrivateKey> {
  const reformatted = await openpgp.reformatKey({ privateKey, userIDs: [identity], format: 'object' });
  return privateKey.update(reformatted.publicKey);
}

/** Return armored public key from a private key. */
export function extractPublicKey(privateKey: openpgp.PrivateKey): string {
  return privateKey.toPublic().armor();
}
