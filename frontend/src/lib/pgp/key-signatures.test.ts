// @vitest-environment node
// Other people's signatures on a key: whose they are, and what they prove.
import { expect, test } from 'vitest';
import * as openpgp from 'openpgp';
import { signaturesOn } from './key-signatures.ts';
import { addKeyIdentity, generatePrivateKey, revokeKeyIdentity } from './keyring.ts';

const make = (name: string) => generatePrivateKey({ name, email: `${name}@example.org` });
const trusted = (key: openpgp.PrivateKey, name: string) => ({ key: key.toPublic(), addresses: [`${name}@example.org`] });
const reread = (key: openpgp.Key) => openpgp.readKey({ armoredKey: key.toPublic().armor() });
const short = async (key: openpgp.Key, signers: Parameters<typeof signaturesOn>[1], mine = new Set<string>()) =>
  (await signaturesOn(key, signers, mine)).list.map((s) => `${s.state} ${s.signer.join() || '-'} ${s.identity}`);

test('a trusted key\'s signature is verified, another one only says its key ID', async () => {
  const [ada, bob, eve] = await Promise.all(['ada', 'bob', 'eve'].map(make)) as [openpgp.PrivateKey, openpgp.PrivateKey, openpgp.PrivateKey];
  const key = await reread(await ada.toPublic().signAllUsers([eve, bob]));
  expect(await signaturesOn(await reread(ada), [trusted(bob, 'bob')], new Set())).toEqual({ list: [], more: 0 });
  const { list } = await signaturesOn(key, [trusted(bob, 'bob')], new Set());
  expect(list).toEqual([
    { keyId: bob.getKeyID().toHex().toUpperCase(), identity: 'ada <ada@example.org>', state: 'verified', signer: ['bob@example.org'], own: false },
    { keyId: eve.getKeyID().toHex().toUpperCase(), identity: 'ada <ada@example.org>', state: 'unknown', signer: [], own: false },
  ]);
  const mine = await signaturesOn(key, [trusted(bob, 'bob')], new Set([bob.getFingerprint().toUpperCase()]));
  expect(mine.list[0]!.own).toBe(true);
});

test('a signature moved from another key or identity proves nothing and names nobody', async () => {
  const [ada, bob, eve] = await Promise.all(['ada', 'bob', 'eve'].map(make)) as [openpgp.PrivateKey, openpgp.PrivateKey, openpgp.PrivateKey];
  const forged = await reread(eve);
  forged.users[0]!.otherCertifications.push(...(await ada.toPublic().signAllUsers([bob])).users[0]!.otherCertifications);
  expect(await short(await reread(forged), [trusted(bob, 'bob')])).toEqual(['failed - eve <eve@example.org>']);
  // beside the real one it does not hide it
  const both = await reread(await forged.signAllUsers([bob]));
  expect(await short(both, [trusted(bob, 'bob')])).toEqual(['verified bob@example.org eve <eve@example.org>']);
});

/** `by`'s revocation of what it signed on `key`'s first identity (openpgp makes only a key's own revocations). */
async function takenBack(key: openpgp.Key, by: openpgp.PrivateKey, date: Date): Promise<openpgp.SignaturePacket> {
  const { SignaturePacket, enums, config } = await import('openpgp');
  const revocation = Object.assign(new SignaturePacket(), {
    signatureType: enums.signature.certRevocation, publicKeyAlgorithm: by.keyPacket.algorithm, hashAlgorithm: enums.hash.sha512,
  });
  const { userID } = key.users[0]!;
  await (revocation as unknown as { sign: (...args: unknown[]) => Promise<void> }).sign(by.keyPacket, { userID, userAttribute: null, key: key.keyPacket }, date, false, config);
  return revocation;
}

test('a signature its signer took back, and one made anew after that', async () => {
  const at = (seconds: number) => new Date(Date.now() + (seconds - 1000) * 1000);
  const dated = async (name: string) => (await openpgp.generateKey({ type: 'ecc', userIDs: [{ name, email: `${name}@example.org` }], format: 'object', date: at(0) })).privateKey;
  const [ada, bob, eve] = [await dated('ada'), await dated('bob'), await dated('eve')];
  const signed = async () => await ada.toPublic().signAllUsers([bob], at(100));
  const key = await signed();
  key.users[0]!.revocationSignatures.push(await takenBack(key, bob, at(200)));
  expect(await short(await reread(key), [trusted(bob, 'bob')])).toEqual(['withdrawn bob@example.org ada <ada@example.org>']);
  const again = await (await reread(key)).signAllUsers([bob], at(300));
  expect(await short(await reread(again), [trusted(bob, 'bob')])).toEqual(['verified bob@example.org ada <ada@example.org>']);
  // somebody else's revocation takes nothing back
  const other = await signed();
  other.users[0]!.revocationSignatures.push(await takenBack(other, eve, at(200)));
  expect(await short(await reread(other), [trusted(bob, 'bob')])).toEqual(['verified bob@example.org ada <ada@example.org>']);
});

test('signatures on a revoked identity are left out, and a flood of unknown ones is cut', async () => {
  const [ada, bob, eve] = await Promise.all(['ada', 'bob', 'eve'].map(make)) as [openpgp.PrivateKey, openpgp.PrivateKey, openpgp.PrivateKey];
  const two = await addKeyIdentity(ada, { name: 'ada', email: 'ada@old.example' });
  const signed = await two.update(await two.toPublic().signAllUsers([bob]));
  expect(await short(signed, [trusted(bob, 'bob')])).toHaveLength(2);
  const key = await reread(await revokeKeyIdentity(signed, 'ada <ada@old.example>'));
  expect(await short(key, [trusted(bob, 'bob')])).toEqual(['verified bob@example.org ada <ada@example.org>']);

  const flooded = await reread(await ada.toPublic().signAllUsers([eve]));
  const [one] = flooded.users[0]!.otherCertifications;
  flooded.users[0]!.otherCertifications = Array.from({ length: 50 }, (_, i) =>
    Object.assign(Object.create(Object.getPrototypeOf(one!) as object) as openpgp.SignaturePacket, one, { issuerKeyID: { toHex: () => `eeee${i}` } }));
  const many = await signaturesOn(flooded, [], new Set());
  expect([many.list.length, many.more]).toEqual([20, 30]);
});
