// The keys of the user's encrypted wikis (src/lib/sealed.ts), as the server keeps them: each an OpenPGP message to the
// user's own keys, those of encrypted mail, signed by one of them. The signature and the wiki's id in the message keep
// the server from handing out a key of its own choosing, or one wiki's for another's.
import * as openpgp from 'openpgp';
import { m } from '@tiaforge-ui/sinter/messages';
import { apiFetch } from '../api.ts';
import { b64uDecode, b64uEncode } from './kek.ts';
import { getKeys } from './session.ts';

/** An encrypted wiki the user is in (GET /api/wiki/encrypted). */
export interface EncryptedWiki {
  space: string;
  name: string;
  role: string;
  /** null while none was stored: its making was broken off */
  key: string | null;
}

/** The first key that `can`; expired and revoked ones cannot. */
async function able(keys: readonly openpgp.PrivateKey[], can: (key: openpgp.PrivateKey) => Promise<unknown>): Promise<openpgp.PrivateKey[]> {
  const found = await Promise.all(keys.map((key) => can(key).then(() => key, () => null)));
  return found.filter((key) => key !== null);
}

/** `key`, the key of the wiki `space`, for the holder of `keys`; an error when none of them can be used. */
export async function lockWikiKey(space: string, key: Uint8Array, keys: readonly openpgp.PrivateKey[]): Promise<string> {
  const readers = await able(keys, (k) => k.getEncryptionKey());
  const [signer] = await able(keys, (k) => k.getSigningKey());
  if (!readers.length || !signer) throw new Error(m.sealed_noUsableKey());
  const message = await openpgp.createMessage({ text: JSON.stringify({ v: 1, space, key: b64uEncode(key) }) });
  return await openpgp.encrypt({ message, encryptionKeys: readers.map((k) => k.toPublic()), signingKeys: signer }) as string;
}

/** The key of the wiki `space` from its message; throws when it is not one of the user's own making for that wiki. */
export async function openWikiKey(space: string, armoredMessage: string, keys: openpgp.PrivateKey[]): Promise<Uint8Array> {
  const message = await openpgp.readMessage({ armoredMessage });
  const { data } = await openpgp.decrypt({ message, decryptionKeys: keys, verificationKeys: keys.map((k) => k.toPublic()), expectSigned: true });
  const held = JSON.parse(String(data)) as { v?: number; space?: string; key?: string };
  if (held.v !== 1 || held.space !== space || !held.key) throw new Error('the key of another wiki');
  return b64uDecode(held.key);
}

/** Encrypts the keys of all the user's encrypted wikis to `keys` alone, before the vault loses the others: refused when
 *  none is left that could open them. */
export async function rewrapWikiKeys(keys: openpgp.PrivateKey[]): Promise<void> {
  const answer = await apiFetch('/api/wiki/encrypted');
  if (!answer.ok) throw new Error(m.sealed_rewrapError());
  const rewrapped: { space: string; key: string }[] = [];
  for (const wiki of (await answer.json()) as EncryptedWiki[]) {
    // (one that cannot be opened now is lost already, and does not hold the key back)
    const raw = wiki.key && await openWikiKey(wiki.space, wiki.key, getKeys()).catch(() => null);
    if (!raw) continue;
    if (!keys.length) throw new Error(m.sealed_lastKey());
    rewrapped.push({ space: wiki.space, key: await lockWikiKey(wiki.space, raw, keys) });
  }
  if (!rewrapped.length) return;
  const stored = await apiFetch('/api/wiki/encrypted/keys', {
    method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ keys: rewrapped }),
  });
  if (!stored.ok) throw new Error(m.sealed_rewrapError());
}
