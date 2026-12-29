// @vitest-environment node
// The vault key's locks: safe against quantum computers with both halves, and those from before still open.
import { expect, test } from 'vitest';
import { newPair, readPrivate, receive, sendTo, type HybridPrivate, type HybridPublic, type HybridSender } from './hybrid.ts';
import { aesDecrypt, aesEncrypt, b64uEncode, deriveSharedKek, randomBytes } from './kek.ts';

const iv = new Uint8Array(12), text = new Uint8Array([1, 2, 3]), salt = randomBytes(32);
const make = async () => {
  const { pair, privateBytes } = await newPair();
  return { pair, mine: await readPrivate(privateBytes.slice().buffer) };
};
const opens = async (mine: HybridPrivate, pair: HybridPublic, sender: HybridSender, sealed: ArrayBuffer) =>
  new Uint8Array(await aesDecrypt(await receive(mine, pair, sender, salt), iv, new Uint8Array(sealed)));

test('opens with both halves, and with nothing exchanged', async () => {
  const [a, b] = [await make(), await make()];
  const { sender, key } = await sendTo(a.pair, salt);
  const sealed = await aesEncrypt(key, iv, text);
  expect(await opens(a.mine, a.pair, sender, sealed)).toEqual(text);
  // one half alone, whichever it is, opens nothing
  for (const mine of [b.mine, { ...a.mine, mlkem: b.mine.mlkem }, { ...a.mine, ecdh: b.mine.ecdh }, { ...a.mine, mlkem: null }]) {
    await expect(opens(mine, a.pair, sender, sealed)).rejects.toThrow();
  }
  const other = (await sendTo(a.pair, salt)).sender;
  await expect(opens(a.mine, a.pair, { ...sender, mlkem_ciphertext: other.mlkem_ciphertext }, sealed)).rejects.toThrow();
  await expect(opens(a.mine, a.pair, { ...sender, mlkem_ciphertext: null }, sealed)).rejects.toThrow('post-quantum');
});

test('a pair from before, ECDH alone, opens as it did', async () => {
  const P256 = { name: 'ECDH', namedCurve: 'P-256' };
  const [old, ephemeral] = [await crypto.subtle.generateKey(P256, true, ['deriveBits']), await crypto.subtle.generateKey(P256, true, ['deriveBits'])];
  const jwk = (key: CryptoKey) => crypto.subtle.exportKey('jwk', key);
  const mine = await readPrivate(new TextEncoder().encode(JSON.stringify(await jwk(old.privateKey))).slice().buffer);
  const pair = { public_jwk: await jwk(old.publicKey), mlkem_public: null };
  // as Caley 2 locked it
  const shared = await crypto.subtle.deriveBits({ name: 'ECDH', public: old.publicKey }, ephemeral.privateKey, 256);
  const before = await aesEncrypt(await deriveSharedKek(shared, salt), iv, text);
  expect(await opens(mine, pair, { ephemeral_public_jwk: await jwk(ephemeral.publicKey) }, before)).toEqual(text);
  // and as it is locked now for such a pair
  const { sender, key } = await sendTo(pair, salt);
  expect(sender.mlkem_ciphertext).toBeUndefined();
  expect(b64uEncode(await opens(mine, pair, sender, await aesEncrypt(key, iv, text)))).toBe(b64uEncode(text));
});

test('a pair for a server that keeps no post-quantum half has none', async () => {
  const { pair, privateBytes } = await newPair(false);
  expect(pair).not.toHaveProperty('mlkem_public');
  const { sender, key } = await sendTo(pair, salt);
  expect(await opens(await readPrivate(privateBytes.slice().buffer), pair, sender, await aesEncrypt(key, iv, text))).toEqual(text);
});
