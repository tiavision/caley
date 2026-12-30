// @vitest-environment node
// What this browser keeps of the vault it validated: the checkpoint holds the manifest's key fingerprints, which say
// which stored keys are the user's own (ownKeyFilter, src/lib/pgp/known-keys.ts) while the vault is locked.
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import {
  createDeviceBundle, encryptManifest, generateVaultKey, manifestDevice, rememberLocalDevice, rememberVaultCheckpoint, unwrapVaultKey, validateVault, vouchedOwnFingerprints, wrapVaultKey,
  type DeviceRecord, type VaultData, type VaultManifest,
} from './vault.ts';
import { randomBytes } from './kek.ts';

let storage = new Map<string, string>();
beforeEach(() => {
  storage = new Map();
  vi.stubGlobal('localStorage', {
    getItem: (k: string) => storage.get(k) ?? null, setItem: (k: string, v: string) => void storage.set(k, v), removeItem: (k: string) => void storage.delete(k),
  });
});
afterEach(() => vi.unstubAllGlobals());

const manifest = (vault_id: string, epoch: number, ...fingerprints: string[]): VaultManifest => ({
  format: 2, vault_id, epoch, previous_commitment: null, keys: fingerprints.map((fingerprint) => ({ fingerprint, commitment: '' })), devices: [],
});
const blob = { iv: 'iv', ciphertext: 'ct' };
const serverVault = (...active: string[]) => ({
  revision: 1, manifest: blob, keys: [], devices: active.map((cred_id) => ({ cred_id, status: 'active', wrap: {} })),
}) as unknown as VaultData;

test('the fingerprints of the last manifest this browser validated or wrote; none kept: null', async () => {
  expect(vouchedOwnFingerprints(null)).toBeNull();
  rememberLocalDevice('c1');
  // a checkpoint from before they were kept says nothing of the keys
  storage.set('caley-pgp-vault-checkpoints-v2', JSON.stringify({ 'v1|c1': { epoch: 1, commitment: 'x' } }));
  expect(vouchedOwnFingerprints(null)).toBeNull();
  await rememberVaultCheckpoint(manifest('v1', 2, 'aa11'), blob, 'c1');
  expect(vouchedOwnFingerprints(null)).toEqual(['AA11']);
  await rememberVaultCheckpoint(manifest('v1', 3, 'aa11', 'bb22'), blob, 'c1');
  expect(vouchedOwnFingerprints(serverVault('c1'))).toEqual(['AA11', 'BB22']);
});

test('the device of this browser that the server\'s vault lists comes first, then the one used last', async () => {
  rememberLocalDevice('old');
  await rememberVaultCheckpoint(manifest('v-old', 9, 'OLD'), blob, 'old');
  rememberLocalDevice('new');
  await rememberVaultCheckpoint(manifest('v-new', 1, 'NEW'), blob, 'new');
  expect(vouchedOwnFingerprints(null)).toEqual(['NEW']);
  expect(vouchedOwnFingerprints(serverVault('old'))).toEqual(['OLD']);
  // a device the server lists that this browser does not hold counts for nothing
  expect(vouchedOwnFingerprints(serverVault('elsewhere'))).toEqual(['NEW']);
});

test('a device let in by a page from before 3.0, still open, does not lock the vault: it counts as an old one', async () => {
  const { raw, key } = await generateVaultKey();
  const prf = randomBytes(32).slice().buffer;
  const made = await createDeviceBundle('new', '', prf);
  // what such a page saw: the pair without the half it does not know
  const { mlkem_public, ...seen } = made;
  const wrap = await wrapVaultKey(raw, seen);
  const vault = async (listed: Awaited<ReturnType<typeof manifestDevice>>, over: Partial<DeviceRecord> = {}): Promise<VaultData> => ({
    revision: 2, keys: [], recovery: null, manifest: await encryptManifest(key, { ...manifest('v', 2), devices: [listed] }),
    devices: [{ ...made, device_label: 'Phone', status: 'active', wrap, ...over }],
  });
  const stuck = await vault(await manifestDevice(seen, 'Phone', wrap));
  const opened = await unwrapVaultKey(stuck.devices[0]!, prf);
  expect(opened.raw).toEqual(raw);
  await validateVault(stuck, opened.key, 'new');
  expect(mlkem_public).toBeTruthy();
  expect(stuck.devices[0]!.mlkem_public).toBeNull();
  // a pair the manifest does vouch for with that half cannot lose it, nor anything else be exchanged
  const whole = await wrapVaultKey(raw, made);
  await expect(validateVault(await vault(await manifestDevice(made, 'Phone', whole)), key, null)).rejects.toThrow('commitment');
  await expect(validateVault(await vault(await manifestDevice(seen, 'Phone', wrap), { hkdf_salt: 'x' }), key, null)).rejects.toThrow('commitment');
});
