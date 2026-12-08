// @vitest-environment node
// What this browser keeps of the vault it validated: the checkpoint holds the manifest's key fingerprints, which say
// which stored keys are the user's own (mail.ownKeyFilter) while the vault is locked.
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { rememberLocalDevice, rememberVaultCheckpoint, vouchedOwnFingerprints, type VaultData, type VaultManifest } from './vault.ts';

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
