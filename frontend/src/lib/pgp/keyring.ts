// openpgp.js wrappers for keys: import, generation, identities. Reading mail (decrypting, verifying) is
// steps.ts, for the steps sinter-mail's mail.mime asks for.

import * as openpgp from 'openpgp';
import { m } from '@tiaforge-ui/sinter/messages';

// openpgp.enums.reasonForRevocation's (its values cannot be read before openpgp, a lazy package, is loaded)
const userIDInvalid = 32 as openpgp.enums.reasonForRevocation.userIDInvalid;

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

/** Whether the key's owner has revoked this identity: it stays on the key, and is not to be used any more. */
export async function isRevoked(user: openpgp.User): Promise<boolean> {
  const [own] = user.selfCertifications;
  return !!own && await user.isRevoked(own);
}

/** The key's identities that its owner has not revoked. */
export async function currentUsers(key: openpgp.Key): Promise<openpgp.User[]> {
  const revoked = await Promise.all(key.users.map(isRevoked));
  return key.users.filter((_, i) => !revoked[i]);
}

/** The addresses of the key's identities that are not revoked: lowercase, each once. */
export async function currentEmails(key: openpgp.Key): Promise<string[]> {
  return [...new Set((await currentUsers(key)).map((u) => u.userID?.email?.trim().toLowerCase() ?? '').filter(Boolean))];
}

/** Whether the key's owner no longer uses it for this address: every identity with it is revoked. */
export async function hasLeft(key: openpgp.Key, email: string): Promise<boolean> {
  const address = email.trim().toLowerCase();
  return key.users.some((u) => u.userID?.email?.trim().toLowerCase() === address) && !(await currentEmails(key)).includes(address);
}

/** The email of the key's first identity that is not revoked. */
export async function getPrimaryEmail(key: openpgp.Key): Promise<string> {
  return (await currentUsers(key))[0]?.userID?.email ?? '';
}

export interface KeyIdentity {
  userID: string;
  revoked: boolean;
}

/** Return all textual User IDs on a key, the revoked ones last. */
export async function getKeyIdentities(key: openpgp.Key): Promise<KeyIdentity[]> {
  const all = await Promise.all(key.users.map(async (user) => user.userID ? [{ userID: user.userID.userID, revoked: await isRevoked(user) }] : []));
  return all.flat().sort((a, b) => Number(a.revoked) - Number(b.revoked));
}

/** Self-certify another User ID while retaining existing key certifications. */
export async function addKeyIdentity(
  privateKey: openpgp.PrivateKey,
  identity: openpgp.UserID,
): Promise<openpgp.PrivateKey> {
  const reformatted = await openpgp.reformatKey({ privateKey, userIDs: [identity], format: 'object' });
  // OpenPGP.js takes a revocation as final, whatever is signed after it
  const added = reformatted.publicKey.users[0]?.userID?.userID;
  if ((await getKeyIdentities(privateKey)).some((i) => i.revoked && i.userID === added)) throw new Error(m.pgp_identityWasRevoked());
  return privateKey.update(reformatted.publicKey);
}

/**
 * Marks an identity of the key as no longer valid. It cannot be taken off instead: whoever has the key keeps what is on
 * their copy, and learns only from the revocation that it is over. The last valid one stays, since a key without one is
 * unusable. What was signed before stays valid.
 */
export async function revokeKeyIdentity(privateKey: openpgp.PrivateKey, userID: string): Promise<openpgp.PrivateKey> {
  const key = await openpgp.readPrivateKey({ armoredKey: privateKey.armor() });
  const users = (await currentUsers(key)).filter((u) => u.userID);
  const user = users.find((u) => u.userID?.userID === userID);
  if (!user) throw new Error('no such identity');
  if (users.length < 2) throw new Error(m.pgp_identityLast());
  key.users[key.users.indexOf(user)] = await user.revoke(key.keyPacket as openpgp.SecretKeyPacket, { flag: userIDInvalid });
  return key;
}

/** Return armored public key from a private key. */
export function extractPublicKey(privateKey: openpgp.PrivateKey): string {
  return privateKey.toPublic().armor();
}
