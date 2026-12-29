// The keys of the user's encrypted wikis (src/lib/sealed.ts), as the server keeps them: each an OpenPGP message to the
// user's own keys, those of encrypted mail, signed by one of them. The signature and the wiki's id in the message keep
// the server from handing out a key of its own choosing, or one wiki's for another's. A key that an owner gives someone
// (src/lib/sealed-people.ts) is the same message, to that person's key and signed by the owner.
//
// A wiki has had several keys once someone was taken out: the message holds them all, the newest first, since what was
// written before stays encrypted with the earlier ones.
import * as openpgp from 'openpgp';
import { m } from '@tiaforge-ui/sinter/messages';
import { apiFetch } from '../api.ts';
import { b64uDecode, b64uEncode } from './kek.ts';
import { isQuantumSafe } from './keyring.ts';
import { getKeys } from './session.ts';

/** Someone with their public keys (armored), as the server gives them: whether they are theirs is not its to say. */
export interface WikiPerson { id: string; name: string | null; email: string | null; keys: string[] }

/** An encrypted wiki the user is in (GET /api/wiki/encrypted). */
export interface EncryptedWiki {
  space: string;
  name: string;
  role: string;
  /** null while none was stored: its making was broken off, or an owner's `offer` was not taken yet */
  key: string | null;
  /** the number of the newest key in `key`, and of the wiki's key now */
  key_generation: number;
  generation: number;
  offer: { message: string; from: WikiPerson } | null;
  /** somebody left: an owner is to make a new key */
  renew: boolean;
}

/** The keys that `can`; expired and revoked ones cannot. */
async function able<K extends openpgp.Key>(keys: readonly K[], can: (key: K) => Promise<unknown>): Promise<K[]> {
  const found = await Promise.all(keys.map((key) => can(key).then(() => key, () => null)));
  return found.filter((key) => key !== null);
}

/** Whether the message with a wiki's key opens with a key that is not safe against quantum computers though the user has
 *  one that is (`mine`): it is to be made anew. */
export async function isLockedTheOldWay(armoredMessage: string, mine: readonly openpgp.PrivateKey[]): Promise<boolean> {
  const safe = await filterSafe(mine);
  if (!safe.length) return false;
  const ids = await Promise.all(safe.map(async (k) => (await k.getEncryptionKey()).getKeyID().toHex()));
  const message = await openpgp.readMessage({ armoredMessage });
  return message.getEncryptionKeyIDs().some((id) => !ids.includes(id.toHex()));
}

async function filterSafe<K extends openpgp.Key>(keys: readonly K[]): Promise<K[]> {
  const safe = await Promise.all(keys.map(isQuantumSafe));
  return keys.filter((_, i) => safe[i]);
}

/** `keys`, all of the wiki `space` and the newest first, for the holder of `readers` (one person's; without: the user's own
 *  `mine`), signed with one of `mine`; an error when none of either can be used. Where some of `readers` are safe against
 *  quantum computers, for those alone: the others would open it too. */
export async function lockWikiKey(space: string, keys: readonly Uint8Array[], mine: readonly openpgp.PrivateKey[], readers: readonly openpgp.Key[] = mine): Promise<string> {
  const usable = await able(readers, (k) => k.getEncryptionKey());
  const safe = await filterSafe(usable);
  const to = safe.length ? safe : usable;
  const [signer] = await able(mine, (k) => k.getSigningKey());
  if (!to.length || !signer) throw new Error(m.sealed_noUsableKey());
  const [key, ...older] = keys.map(b64uEncode);
  const message = await openpgp.createMessage({ text: JSON.stringify({ v: 1, space, key, ...(older.length ? { older } : {}) }) });
  return await openpgp.encrypt({ message, encryptionKeys: to.map((k) => k.toPublic()), signingKeys: signer }) as string;
}

/** The keys of the wiki `space` from their message, the newest first; throws when it is for another wiki, or signed by
 *  none of `signers` (without: of the user's own keys, `mine`). */
export async function openWikiKey(space: string, armoredMessage: string, mine: openpgp.PrivateKey[], signers: readonly openpgp.Key[] = mine): Promise<Uint8Array[]> {
  const message = await openpgp.readMessage({ armoredMessage });
  const { data } = await openpgp.decrypt({ message, decryptionKeys: mine, verificationKeys: signers.map((k) => k.toPublic()), expectSigned: true });
  const held = JSON.parse(String(data)) as { v?: number; space?: string; key?: string; older?: string[] };
  if (held.v !== 1 || held.space !== space || !held.key) throw new Error('the key of another wiki');
  return [held.key, ...(held.older ?? [])].map(b64uDecode);
}

/** Encrypts the keys of all the user's encrypted wikis to `keys` alone, before the vault loses the others: refused when
 *  none is left that could open them. */
export async function rewrapWikiKeys(keys: openpgp.PrivateKey[]): Promise<void> {
  const answer = await apiFetch('/api/wiki/encrypted');
  if (!answer.ok) throw new Error(m.sealed_rewrapError());
  const rewrapped: { space: string; key: string; generation: number }[] = [];
  for (const wiki of (await answer.json()) as EncryptedWiki[]) {
    // (one that cannot be opened now is lost already, and does not hold the key back)
    const raw = wiki.key && await openWikiKey(wiki.space, wiki.key, getKeys()).catch(() => null);
    if (!raw) continue;
    if (!keys.length) throw new Error(m.sealed_lastKey());
    rewrapped.push({ space: wiki.space, key: await lockWikiKey(wiki.space, raw, keys), generation: wiki.key_generation });
  }
  if (!rewrapped.length) return;
  const stored = await apiFetch('/api/wiki/encrypted/keys', {
    method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ keys: rewrapped }),
  });
  if (!stored.ok) throw new Error(m.sealed_rewrapError());
}
