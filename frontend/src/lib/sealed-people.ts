// Who an encrypted wiki is shared with (backend/src/wiki/sealed/members.rs). An owner's browser encrypts the wiki's keys to
// the key of the person it adds and signs that; the person's browser takes them for the owner's by the signature. In both
// directions a key counts as someone's only when the user trusts it for their address, as for encrypted mail (the same
// list, Settings → Encryption); otherwise the user is asked (`KeyAsk`), since the server could name a key of its own.
import type { CallContext } from '@tiaforge-ui/sinter';
import * as openpgp from 'openpgp';
import { m } from '@tiaforge-ui/sinter/messages';
import { keyChanges } from './pgp-keys.ts';
import { getFingerprint } from './pgp/keyring.ts';
import { keyFacts, listPublicKeys, parsePublicKey, publicKeyBody, trustedKeys, type StoredPublicKey } from './pgp/public-keys.ts';
import { getKeys } from './pgp/session.ts';
import { lockWikiKey, openWikiKey, type EncryptedWiki, type WikiPerson } from './pgp/wiki-key.ts';
import { newWikiKey } from './sealed.ts';
import type { KeyAsk, WikiChange } from './wiki.ts';

const WIKIS = '/api/wiki/encrypted';
type Request = Pick<CallContext, 'request'>;

/** The keys that can be read, of those the server names. */
async function read(armored: readonly string[]): Promise<openpgp.PublicKey[]> {
  const keys = await Promise.all(armored.map((a) => parsePublicKey(a).catch(() => null)));
  return keys.filter((k) => k !== null);
}

const address = (person: WikiPerson) => person.email?.trim().toLowerCase() ?? '';
const trusts = (key: openpgp.PublicKey, stored: StoredPublicKey[], email?: string) => trustedKeys(stored).some((r) =>
  !r.is_own && r.fingerprint.toUpperCase() === getFingerprint(key) && (email === undefined || r.email.trim().toLowerCase() === email));

/** What the user is asked before `key` counts as this person's; null when they trust it for the address already. */
async function ask(person: WikiPerson, key: openpgp.PublicKey, stored: StoredPublicKey[]): Promise<KeyAsk | null> {
  const email = address(person);
  if (email && trusts(key, stored, email)) return null;
  const { fingerprint, userIds } = await keyFacts(key);
  return { id: person.id, name: person.name || email || m.wiki_somebody(), email, fingerprint, userIds, change: keyChanges({ fingerprint, email }, stored) };
}

/** Keeps a key the user has just accepted, so that mail and the next time go by it too. */
async function trust(asked: KeyAsk, key: openpgp.PublicKey, stored: StoredPublicKey[], ctx: Request): Promise<void> {
  // (a key is kept for one address: one that is trusted for another keeps that)
  if (!asked.email || trusts(key, stored)) return;
  await ctx.request('/api/pgp/key', { method: 'POST', body: { ...await publicKeyBody(key, 'imported', asked.email), replace: asked.change } });
}

/** The person's key to encrypt to: the one the user trusts, else the first that can be used. */
async function readerOf(person: WikiPerson, stored: StoredPublicKey[]): Promise<openpgp.PublicKey | null> {
  const usable: openpgp.PublicKey[] = [];
  for (const key of await read(person.keys)) if (await key.getEncryptionKey().then(() => true, () => false)) usable.push(key);
  return usable.find((k) => trusts(k, stored, address(person))) ?? usable[0] ?? null;
}

/** The wiki's keys as an owner left them, and what to ask before they count (null: nothing). Throws when no key that the
 *  server names as the owner's has signed them. */
export async function openOffer(wiki: EncryptedWiki, ctx: Request, confirmed = ''): Promise<{ raws: Uint8Array[]; asked: KeyAsk | null }> {
  const { message, from } = wiki.offer!;
  for (const key of await read(from.keys)) {
    const raws = await openWikiKey(wiki.space, message, getKeys(), [key]).catch(() => null);
    if (!raws) continue;
    const stored = await listPublicKeys(), asked = await ask(from, key, stored);
    if (!asked || asked.fingerprint !== confirmed) return { raws, asked };
    await trust(asked, key, stored, ctx);
    return { raws, asked: null };
  }
  throw new Error('a key nobody known has signed');
}

/** Adds someone to the wiki, takes someone out or makes a new key; `raws` its keys now. Answers whose keys the user has
 *  to confirm first (their fingerprints in `confirmed` the next time); with none, it is done. */
export async function change(wiki: EncryptedWiki, raws: Uint8Array[], what: WikiChange, confirmed: readonly string[], ctx: Request): Promise<KeyAsk[]> {
  const at = new URLSearchParams({ space: wiki.space });
  const stored = await listPublicKeys();
  let people: WikiPerson[], generation = wiki.generation, me = '';
  if (what.do === 'add') {
    at.set('email', what.email.trim());
    const person = (await ctx.request(`${WIKIS}/person?${at.toString()}`)) as WikiPerson;
    // (another person, whose key the user trusts already, would be let in without a question)
    if (address(person) !== what.email.trim().toLowerCase()) throw new Error('the server named another person');
    people = [person];
  } else {
    const members = (await ctx.request(`${WIKIS}/members?${at.toString()}`)) as { generation: number; people: WikiPerson[] };
    ({ generation } = members);
    me = ((await ctx.request('/wiki-api/admin/api/me')) as { id: string }).id;
    people = members.people.filter((p) => p.id !== me && p.id !== (what.do === 'remove' ? what.person : ''));
  }
  const readers: { person: WikiPerson; key: openpgp.PublicKey; asked: KeyAsk | null }[] = [];
  for (const person of people) {
    const key = await readerOf(person, stored);
    if (key) readers.push({ person, key, asked: await ask(person, key, stored) });
    // (one who has no key any more cannot read on; an owner adds them again once they have one)
    else if (what.do === 'add' || person.keys.length) throw new Error(m.sealed_personNoKey({ name: person.name || address(person) || m.wiki_somebody() }));
  }
  const open = readers.flatMap(({ asked }) => (asked && !confirmed.includes(asked.fingerprint) ? [asked] : []));
  if (open.length) return open;
  for (const { key, asked } of readers) if (asked) await trust(asked, key, stored, ctx);

  if (what.do === 'add') {
    const [{ person, key }] = readers as [typeof readers[number]];
    const message = await lockWikiKey(wiki.space, raws, getKeys(), [key]);
    await ctx.request(`${WIKIS}/member`, { method: 'POST', body: { space: wiki.space, user: person.id, email: what.email.trim(), role: what.role, key: message, generation } });
    return [];
  }
  const all = [newWikiKey(), ...raws];
  const keys = [{ user: me, key: await lockWikiKey(wiki.space, all, getKeys()) }];
  for (const { person, key } of readers) keys.push({ user: person.id, key: await lockWikiKey(wiki.space, all, getKeys(), [key]) });
  await ctx.request(`${WIKIS}/renew`, { method: 'POST', body: { space: wiki.space, generation, remove: what.do === 'remove' ? what.person : null, keys } });
  return [];
}
