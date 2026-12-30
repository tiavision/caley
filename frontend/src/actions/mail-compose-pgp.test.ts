// @vitest-environment node
// Real openpgp needs node (see src/lib/pgp/sign-verify.test.ts).
// Which keys compose encrypts to (mail.composeKeys, mail.send): for each recipient only the trusted keys stored for
// exactly that address, never a key that merely carries the address in a user ID, never a key found in mail that the
// user has not accepted; the sender's own key by its user IDs, only as the vault vouches for it (unlocked, or kept by
// this browser from its last unlock: else nothing is encrypted until the vault is unlocked here).
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import * as openpgp from 'openpgp';
import type { CallContext } from '@tiaforge-ui/sinter';
import { m } from '@tiaforge-ui/sinter/messages';
import { composeKeys, send } from './mail.ts';
import { ownKeyFilter } from '../lib/pgp/known-keys.ts';
import { lock, openVault } from '../lib/pgp/session.ts';
import { canEncrypt, composeDraft, waitingKeys, type ComposeDraft, type Identity } from '../lib/mail.ts';
import type { StoredPublicKey } from '../lib/pgp/public-keys.ts';

// The passkey ceremony of mail.unlock(): `passkey.keys` are what the vault decrypts to, `passkey.fails` a refused prompt.
const passkey = vi.hoisted(() => ({ keys: new Map<string, unknown>(), fails: false, prompts: 0 }));
vi.mock('../lib/pgp/webauthn.ts', async (original) => ({
  ...await original<typeof import('../lib/pgp/webauthn.ts')>(),
  unlock: async () => { passkey.prompts++; if (passkey.fails) throw new Error('NotAllowedError'); return { prfOutput: new Uint8Array(32) }; },
}));
vi.mock('../lib/pgp/vault.ts', async (original) => ({
  ...await original<typeof import('../lib/pgp/vault.ts')>(),
  unwrapVaultKey: async () => ({ raw: new Uint8Array(32), key: {} as CryptoKey }),
  validateVault: async () => ({}),
  decryptPrivateKeys: async () => passkey.keys,
}));

const keys = (...emails: string[]) => openpgp.generateKey({ userIDs: emails.map((email) => ({ name: email.split('@')[0], email })), format: 'object' });
const record = (key: openpgp.PublicKey, email: string, extra: Partial<StoredPublicKey> = {}): StoredPublicKey => ({
  fingerprint: key.getFingerprint().toUpperCase(), email, armored: key.armor(), is_own: false, source: 'imported', trust: 'trusted', ...extra,
});
const identities: Identity[] = [{ identity_id: 'i1', account_id: 'work', name: 'Me', email: 'me@example.com', is_default: true, sort_order: 0 } as Identity];

let stored: StoredPublicKey[] = [];
let vault: object | null = null;   // GET /api/pgp/vault (null: none, 204)
let storage = new Map<string, string>();
beforeEach(() => {
  stored = [];
  vault = null;
  storage = new Map();
  passkey.keys = new Map();
  passkey.fails = false;
  passkey.prompts = 0;
  vi.stubGlobal('fetch', async (url: string) => (
    url === '/api/pgp/keys' ? Response.json(stored)
      : url === '/api/pgp/vault' ? (vault ? Response.json(vault) : new Response(null, { status: 204 }))
        : new Response('', { status: 404 })));
  vi.stubGlobal('localStorage', {
    getItem: (k: string) => storage.get(k) ?? null, setItem: (k: string, v: string) => void storage.set(k, v), removeItem: (k: string) => void storage.delete(k),
  });
});
afterEach(() => { lock(); vi.unstubAllGlobals(); });

function draft(to: string): ComposeDraft {
  return { ...composeDraft('new', null, identities), to, subject: 'Hi', body: 'Secret', encrypt: true };
}

/** Sends the draft; answers the key IDs its ciphertext is encrypted to. */
async function sentTo(d: ComposeDraft): Promise<string[]> {
  let raw = '';
  const ctx = {
    signal: new AbortController().signal,
    request: async (_url: string, init: { body: FormData }) => { raw = await (init.body.get('raw_mime') as Blob).text(); return null; },
  } as unknown as CallContext;
  await send(d, identities, false, ctx);
  const armored = /-----BEGIN PGP MESSAGE-----[\s\S]*?-----END PGP MESSAGE-----/.exec(raw)![0];
  const message = await openpgp.readMessage({ armoredMessage: armored });
  return message.getEncryptionKeyIDs().map((id) => id.toHex()).sort();
}
const encryptionKeyId = async (key: openpgp.PublicKey) => (await key.getEncryptionKey()).getKeyID().toHex();

test('a recipient\'s keys are the trusted keys stored for that address, not a key that only names it in a user ID', async () => {
  const me = await keys('me@example.com');
  const bob = await keys('bob@example.com');
  const mallory = await keys('mallory@evil.example', 'bob@example.com');   // claims Bob's address too
  stored = [
    record(me.publicKey, 'me@example.com', { is_own: true }),
    record(bob.publicKey, 'bob@example.com'),
    record(mallory.publicKey, 'mallory@evil.example'),
  ];
  checkpoint(fp(me.publicKey));
  const ck = await composeKeys();
  expect(ck.keys.find((k) => !k.is_own && k.fingerprint === record(mallory.publicKey, '').fingerprint)!.emails).toEqual(['mallory@evil.example']);
  expect(await sentTo(draft('Bob <bob@example.com>'))).toEqual([await encryptionKeyId(bob.publicKey), await encryptionKeyId(me.publicKey)].sort());
});

test('a key found in mail that is not accepted is never encrypted to: compose lists it to accept, and sending encrypted is refused', async () => {
  const me = await keys('me@example.com');
  const carol = await keys('carol@example.com');
  stored = [
    record(me.publicKey, 'me@example.com', { is_own: true }),
    record(carol.publicKey, 'carol@example.com', { source: 'harvested_autocrypt', trust: 'unverified' }),
  ];
  checkpoint(fp(me.publicKey));
  const ck = await composeKeys();
  const d = draft('carol@example.com');
  expect(canEncrypt(d, identities, ck)).toBe(false);
  expect(waitingKeys(d, ck)).toEqual([{ fingerprint: record(carol.publicKey, '').fingerprint, email: 'carol@example.com', userIds: ['carol <carol@example.com>'], change: false }]);
  await expect(sentTo(d)).rejects.toThrow(m.pgp_composeMissingKeys({ emails: 'carol@example.com' }));
});

test('a key found in mail that differs from the trusted one is a key change: the trusted key is still the one encrypted to', async () => {
  const me = await keys('me@example.com');
  const bob = await keys('bob@example.com');
  const other = await keys('bob@example.com');
  stored = [
    record(me.publicKey, 'me@example.com', { is_own: true }),
    record(bob.publicKey, 'bob@example.com'),
    record(other.publicKey, 'bob@example.com', { source: 'harvested_autocrypt', trust: 'unverified' }),
  ];
  checkpoint(fp(me.publicKey));
  const ck = await composeKeys();
  const d = draft('bob@example.com');
  expect(waitingKeys(d, ck).map((k) => k.change)).toEqual([true]);
  expect(await sentTo(d)).toEqual([await encryptionKeyId(bob.publicKey), await encryptionKeyId(me.publicKey)].sort());
});

// ── The user's own keys: only what the vault vouches for ─────────────────────────────────────────────────────────

/** The server's vault: its key records (only their fingerprints matter here) and this browser's approved device c1. */
function serverVault(...fingerprints: string[]) {
  return {
    revision: 3, manifest: { iv: '', ciphertext: '' }, keys: fingerprints.map((fingerprint) => ({ fingerprint, iv: '', ciphertext: '' })),
    devices: [{ cred_id: 'c1', status: 'active', wrap: { cred_id: 'c1' } }],
  };
}
/** What this browser kept of the last manifest it validated: device c1, the manifest's key fingerprints. */
function checkpoint(...fingerprints: string[]) {
  storage.set('caley-pgp-local-device-credential-ids', JSON.stringify(['c1']));
  storage.set('caley-pgp-vault-checkpoints-v2', JSON.stringify({ 'vault|c1': { epoch: 3, commitment: 'x', keys: fingerprints } }));
}
const fp = (key: openpgp.PublicKey) => key.getFingerprint().toUpperCase();

/** Me (in the vault), Bob, and a key any request in the session could store: own, with a user ID of my address. */
async function withPlantedOwnKey() {
  const me = await keys('me@example.com');
  const bob = await keys('bob@example.com');
  const planted = await keys('me@example.com');
  stored = [
    record(me.publicKey, 'me@example.com', { is_own: true }),
    record(bob.publicKey, 'bob@example.com'),
    record(planted.publicKey, 'me@example.com', { is_own: true }),
  ];
  return { me, bob, planted };
}

test('unlocked: a stored own key that the vault does not hold is not encrypted to; the vault\'s key and the recipient\'s are', async () => {
  const { me, bob, planted } = await withPlantedOwnKey();
  vault = serverVault(fp(me.publicKey));
  openVault({} as CryptoKey, new Map([[fp(me.publicKey), me.privateKey]]));
  expect((await composeKeys()).keys.map((k) => k.fingerprint)).not.toContain(fp(planted.publicKey));
  expect(await sentTo(draft('bob@example.com'))).toEqual([await encryptionKeyId(bob.publicKey), await encryptionKeyId(me.publicKey)].sort());
});

test('locked: the own keys are the ones of the manifest this browser last validated, even when the server\'s vault lists another', async () => {
  const { me, bob, planted } = await withPlantedOwnKey();
  checkpoint(fp(me.publicKey));
  vault = serverVault(fp(me.publicKey), fp(planted.publicKey));   // a key record any session request can add
  const ck = await composeKeys();
  expect(ck.keys.filter((k) => k.is_own).map((k) => k.fingerprint)).toEqual([fp(me.publicKey)]);
  expect(canEncrypt(draft('bob@example.com'), identities, ck)).toBe(true);
  expect(await sentTo(draft('bob@example.com'))).toEqual([await encryptionKeyId(bob.publicKey), await encryptionKeyId(me.publicKey)].sort());
});

test('an own record whose armor is another key than its fingerprint says is not encrypted to', async () => {
  const me = await keys('me@example.com');
  const bob = await keys('bob@example.com');
  const planted = await keys('me@example.com');
  stored = [{ ...record(me.publicKey, 'me@example.com', { is_own: true }), armored: planted.publicKey.armor() }, record(bob.publicKey, 'bob@example.com')];
  checkpoint(fp(me.publicKey));
  vault = serverVault(fp(me.publicKey));
  expect((await composeKeys()).keys.map((k) => k.fingerprint)).toEqual([fp(bob.publicKey)]);
  await expect(sentTo(draft('bob@example.com'))).rejects.toThrow(m.pgp_composeMissingKeys({ emails: 'me@example.com' }));
});

test('ownKeyFilter: only the unlocked keys and those kept in this browser count; with neither, no record is the user\'s own', () => {
  const own = (fingerprint: string) => ({ fingerprint, email: '', armored: '', is_own: true, source: 'imported', trust: 'trusted' });
  const records = [own('AA'), own('BB'), { ...own('CC'), is_own: false }];
  const vaultOf = (...fps: string[]) => ({ keys: fps.map((fingerprint) => ({ fingerprint, iv: '', ciphertext: '' })) });
  const pick = (f: (r: StoredPublicKey) => boolean) => records.filter(f).map((r) => r.fingerprint);
  // nothing unlocked, nothing kept: neither the server's vault nor its own records
  expect(pick(ownKeyFilter(vaultOf('AA'), [], null))).toEqual([]);
  expect(pick(ownKeyFilter(null, [], null))).toEqual([]);
  // kept in this browser: those of them the server's vault still holds, and the unlocked keys
  expect(pick(ownKeyFilter(vaultOf('AA', 'BB'), [], ['BB']))).toEqual(['BB']);
  expect(pick(ownKeyFilter(vaultOf('BB'), [], ['AA']))).toEqual([]);
  expect(pick(ownKeyFilter(vaultOf('AA', 'BB'), ['AA'], null))).toEqual(['AA']);
  expect(pick(ownKeyFilter(vaultOf('AA', 'BB'), [], []))).toEqual([]);
  expect(pick(ownKeyFilter(null, [], ['AA', 'CC']))).toEqual(['AA']);
});

// ── A browser that never unlocked the vault ─────────────────────────────────────────────────────────────────────

test('nothing unlocked or kept: no own key counts, the keys say so (unvouched), and a kept checkpoint vouches again', async () => {
  const { me, planted } = await withPlantedOwnKey();
  vault = serverVault(fp(me.publicKey), fp(planted.publicKey));
  const ck = await composeKeys();
  expect(ck.unvouched).toBe(true);
  expect(ck.keys.filter((k) => k.is_own)).toEqual([]);
  expect(canEncrypt(draft('bob@example.com'), identities, ck)).toBe(false);
  checkpoint(fp(me.publicKey));
  const kept = await composeKeys();
  expect(kept.unvouched).toBe(false);
  expect(kept.keys.filter((k) => k.is_own).map((k) => k.fingerprint)).toEqual([fp(me.publicKey)]);
});

test('no own key stored at all: nothing is unvouched (compose behaves as without a key)', async () => {
  const bob = await keys('bob@example.com');
  stored = [record(bob.publicKey, 'bob@example.com')];
  expect((await composeKeys()).unvouched).toBe(false);
});

test('sending encrypted from a browser that never unlocked the vault unlocks it first, then encrypts to the vault\'s own key', async () => {
  const { me, bob } = await withPlantedOwnKey();
  vault = serverVault(fp(me.publicKey));
  storage.set('caley-pgp-local-device-credential-ids', JSON.stringify(['c1']));
  passkey.keys = new Map([[fp(me.publicKey), me.privateKey]]);
  expect(await sentTo(draft('bob@example.com'))).toEqual([await encryptionKeyId(bob.publicKey), await encryptionKeyId(me.publicKey)].sort());
  expect(passkey.prompts).toBe(1);
});

test('sending encrypted is refused, with the note\'s sentence, when the unlock fails: never to the recipients alone', async () => {
  const { me, planted } = await withPlantedOwnKey();
  vault = serverVault(fp(me.publicKey), fp(planted.publicKey));
  storage.set('caley-pgp-local-device-credential-ids', JSON.stringify(['c1']));
  passkey.fails = true;
  await expect(sentTo(draft('bob@example.com'))).rejects.toThrow(m.pgp_composeUnlockToEncrypt());
  expect(passkey.prompts).toBe(1);
  // a browser that is no device of the vault: added to it in Settings first
  vault = { ...serverVault(fp(me.publicKey)), devices: [] };
  await expect(sentTo(draft('bob@example.com'))).rejects.toThrow(m.pgp_composePairToEncrypt());
});
