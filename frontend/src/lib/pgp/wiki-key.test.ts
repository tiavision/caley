// @vitest-environment node
import { afterEach, expect, test, vi } from 'vitest';
import * as openpgp from 'openpgp';
import { generateVaultKey } from './vault.ts';
import { lock, openVault } from './session.ts';
import { addQuantumSubkey } from './keyring.ts';
import { isLockedTheOldWay, lockWikiKey, openWikiKey, rewrapWikiKeys, type EncryptedWiki } from './wiki-key.ts';

const make = async (date?: Date) => (await openpgp.generateKey({
  userIDs: [{ email: 'me@work.example' }], format: 'object', ...(date ? { date, keyExpirationTime: 86400 } : {}),
})).privateKey;
const plain = { role: 'owner', key_generation: 1, generation: 1, offer: null, renew: false };
const raw = new Uint8Array(32).fill(7);

afterEach(() => {
  lock();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

test('a wiki\'s key opens with any of the keys it was made for, and only for that wiki', async () => {
  const [a, b, stranger] = [await make(), await make(), await make()];
  const message = await lockWikiKey('S', [raw], [a, b]);
  expect(await openWikiKey('S', message, [b, a])).toEqual([raw]);
  await expect(openWikiKey('T', message, [a, b])).rejects.toThrow('another wiki');
  await expect(openWikiKey('S', message, [stranger])).rejects.toThrow();
  await expect(lockWikiKey('S', [raw], [])).rejects.toThrow();
});

test('a key the user did not sign is refused: anyone can encrypt to the user', async () => {
  const [mine, stranger] = [await make(), await make()];
  const text = JSON.stringify({ v: 1, space: 'S', key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc' });
  const message = await openpgp.createMessage({ text });
  for (const signingKeys of [undefined, stranger]) {
    const forged = await openpgp.encrypt({ message, encryptionKeys: mine.toPublic(), signingKeys }) as string;
    await expect(openWikiKey('S', forged, [mine])).rejects.toThrow();
  }
});

test('a wiki still opens once the key it was made with has expired', async () => {
  const then = new Date('2026-01-01T12:00:00Z');
  vi.useFakeTimers({ now: then, toFake: ['Date'] });
  const old = await make(new Date(then.getTime() - 3600_000));
  const message = await lockWikiKey('S', [raw], [old]);
  vi.setSystemTime(new Date('2026-06-01T12:00:00Z'));
  expect(await openWikiKey('S', message, [old])).toEqual([raw]);
  await expect(lockWikiKey('S', [raw], [old])).rejects.toThrow();
});

test('before a key leaves the vault, the wikis are encrypted to those that stay', async () => {
  const [goes, stays] = [await make(), await make()];
  openVault((await generateVaultKey()).key, new Map([['goes', goes], ['stays', stays]]));
  const wikis: EncryptedWiki[] = [
    { space: 'S', name: 'Private', ...plain, key: await lockWikiKey('S', [raw], [goes]) },
    { space: 'T', name: 'Broken off', ...plain, key: null },
    { space: 'U', name: 'Lost', ...plain, key: await lockWikiKey('U', [raw], [await make()]) },
  ];
  const put = vi.fn();
  vi.stubGlobal('fetch', async (_url: string, init?: RequestInit) => {
    if (init?.method !== 'PUT') return Response.json(wikis);
    put(JSON.parse(String(init.body)));
    return new Response(null, { status: 204 });
  });
  // the only key they open with is not let go
  await expect(rewrapWikiKeys([])).rejects.toThrow();
  expect(put).not.toHaveBeenCalled();
  await rewrapWikiKeys([stays]);
  const [{ keys }] = put.mock.calls[0] as [{ keys: { space: string; key: string }[] }];
  expect(keys.map((k) => k.space)).toEqual(['S']);
  expect(await openWikiKey('S', keys[0].key, [stays])).toEqual([raw]);
  await expect(openWikiKey('S', keys[0].key, [goes])).rejects.toThrow();
  // a server that does not keep them stops the removal
  vi.stubGlobal('fetch', async (_url: string, init?: RequestInit) => (init?.method === 'PUT' ? new Response(null, { status: 500 }) : Response.json(wikis)));
  await expect(rewrapWikiKeys([stays])).rejects.toThrow();
});

test('a wiki\'s key is locked to the post-quantum keys alone once there is one, and says when it is not yet', async () => {
  const [a, b] = [await make(new Date(Date.now() - 1000)), await make()];
  const before = await lockWikiKey('S', [raw], [a, b]);
  expect(await isLockedTheOldWay(before, [a, b])).toBe(false);
  const safe = await addQuantumSubkey(a);
  expect(await isLockedTheOldWay(before, [safe, b])).toBe(true);
  const now = await lockWikiKey('S', [raw], [safe, b]);
  expect(await isLockedTheOldWay(now, [safe, b])).toBe(false);
  expect(await openWikiKey('S', now, [safe, b])).toEqual([raw]);
  await expect(openWikiKey('S', now, [b])).rejects.toThrow();
});
