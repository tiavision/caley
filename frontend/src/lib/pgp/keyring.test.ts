// @vitest-environment node
// Post-quantum encryption subkeys: a new key has one, an older key gets one and stays the same key, and a contact's newer
// copy brings theirs.
import { expect, test } from 'vitest';
import * as openpgp from 'openpgp';
import { addKeyIdentity, addQuantumSubkey, generatePrivateKey, isQuantumSafe, withNewerCopy } from './keyring.ts';

const me = { name: 'Me', email: 'me@work.example' };
const old = async (type: 'ecc' | 'rsa' = 'ecc') => (await openpgp.generateKey({ type, userIDs: [me], format: 'object', date: new Date('2026-01-01T12:00:00Z') })).privateKey;
const encrypted = async (key: openpgp.Key) => await openpgp.readMessage({ armoredMessage: await openpgp.encrypt({ message: await openpgp.createMessage({ text: 'hello' }), encryptionKeys: key.toPublic() }) as string });
const read = async (message: openpgp.Message<string>, key: openpgp.PrivateKey) => (await openpgp.decrypt({ message, decryptionKeys: key })).data;

test('a new key is safe and keeps a subkey for programs that know no other', async () => {
  const key = await generatePrivateKey(me);
  expect(await isQuantumSafe(key)).toBe(true);
  expect(key.subkeys.map((s) => s.getAlgorithmInfo().algorithm)).toEqual(['ecdh', 'mlkem768X25519']);
  expect(await isQuantumSafe(await addKeyIdentity(key, { name: 'Me', email: 'me@home.example' }))).toBe(true);
  expect(await read(await encrypted(key), key)).toBe('hello');
});

test.each(['ecc', 'rsa'] as const)('an older key (%s) gets one: the same key, which still opens what it opened', async (type) => {
  const before = await old(type);
  expect(await isQuantumSafe(before)).toBe(false);
  const mail = await encrypted(before);
  const key = await addQuantumSubkey(before);
  expect(key.getFingerprint()).toBe(before.getFingerprint());
  expect(await isQuantumSafe(key.toPublic())).toBe(true);
  expect(await read(mail, key)).toBe('hello');
  const now = await encrypted(key);
  expect(await read(now, key)).toBe('hello');
  await expect(read(await encrypted(key), before)).rejects.toThrow();
});

test('a contact\'s newer copy adds only what that key has signed', async () => {
  const before = await old();
  const known = before.toPublic();
  const after = await addQuantumSubkey(before);
  expect(await withNewerCopy(known, known)).toBeNull();
  const newer = await withNewerCopy(known, after.toPublic());
  expect(newer && await isQuantumSafe(newer)).toBe(true);
  // nothing goes missing when an older copy comes again
  expect(await withNewerCopy(newer!, known)).toBeNull();
  // a subkey that somebody else put there, and another key
  const stranger = await addQuantumSubkey(await old());
  const forged = await openpgp.readKey({ armoredKey: known.armor() });
  forged.subkeys.push(...stranger.toPublic().subkeys.filter((s) => s.getAlgorithmInfo().algorithm === 'mlkem768X25519'));
  expect(forged.subkeys).toHaveLength(2);
  expect(await withNewerCopy(known, forged)).toBeNull();
  expect(await withNewerCopy(known, stranger.toPublic())).toBeNull();
});
