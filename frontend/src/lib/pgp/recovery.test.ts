// @vitest-environment node
// The recovery key opens the vault key it was wrapped for, typed as people type; a wrong one says what is wrong; and the
// manifest vouches for the one the server gives.
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { createRecovery, newRecoveryText, openWithRecovery, wrapForRecovery } from './recovery.ts';
import { encryptManifest, generateVaultKey, recoveryCommitment, validateVault, type VaultData, type VaultRecovery } from './vault.ts';

beforeEach(() => vi.stubGlobal('localStorage', { getItem: () => null, setItem: () => {}, removeItem: () => {} }));
afterEach(() => vi.unstubAllGlobals());

test('a printed key opens the vault key, however it is typed, also after the vault key changed', async () => {
  const text = await newRecoveryText();
  expect(text).toMatch(/^([0-9A-HJKMNP-TV-Z]{4}-){8}[0-9A-HJKMNP-TV-Z]{4}$/);
  expect(await newRecoveryText()).not.toBe(text);
  const bundle = await createRecovery(text);
  const first = await generateVaultKey();
  const recovery = await wrapForRecovery(first.raw, bundle);
  expect((await openWithRecovery(recovery, text)).raw).toEqual(first.raw);
  const typed = ` ${text.toLowerCase().replaceAll('-', ' ').replaceAll('0', 'o').replaceAll('1', 'l')}\n`;
  expect((await openWithRecovery(recovery, typed)).raw).toEqual(first.raw);
  // wrapped anew without the printed key
  const second = await generateVaultKey();
  expect((await openWithRecovery(await wrapForRecovery(second.raw, recovery), text)).raw).toEqual(second.raw);
  // nothing the server keeps holds the key
  expect(JSON.stringify(recovery)).not.toContain(text.slice(0, 9));
  expect(JSON.stringify(recovery)).not.toContain(text.replaceAll('-', ''));
});

test('a key that does not open the vault says why', async () => {
  const text = await newRecoveryText();
  const recovery = await wrapForRecovery((await generateVaultKey()).raw, await createRecovery(text));
  await expect(openWithRecovery(recovery, text.slice(0, -5))).rejects.toMatchObject({ problem: 'incomplete' });
  await expect(openWithRecovery(recovery, (text[0] === 'A' ? 'B' : 'A') + text.slice(1))).rejects.toMatchObject({ problem: 'typo' });
  await expect(openWithRecovery(recovery, await newRecoveryText())).rejects.toMatchObject({ problem: 'wrong' });
});

test('a recovery key the manifest does not name, or one left out, is refused', async () => {
  const { raw, key } = await generateVaultKey();
  const make = async () => wrapForRecovery(raw, await createRecovery(await newRecoveryText()));
  const own = await make();
  const vault = async (named: VaultRecovery | null, given: VaultRecovery | null): Promise<VaultData> => ({
    revision: 1, keys: [], devices: [], recovery: given,
    manifest: await encryptManifest(key, {
      format: 2, vault_id: 'v', epoch: 1, previous_commitment: null, keys: [], devices: [],
      ...(named ? { recovery: await recoveryCommitment(named) } : {}),
    }),
  });
  await expect(validateVault(await vault(own, own), key, null)).resolves.toMatchObject({ epoch: 1 });
  await expect(validateVault(await vault(null, null), key, null)).resolves.toMatchObject({ epoch: 1 });
  for (const [named, given] of [[own, await make()], [own, null], [null, own]] as const) {
    await expect(validateVault(await vault(named, given), key, null)).rejects.toThrow('recovery key mismatch');
  }
});
