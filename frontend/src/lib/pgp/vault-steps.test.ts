// @vitest-environment node
import { afterEach, expect, test, vi } from 'vitest';
import { lock, status } from './vault-steps.ts';
import { isUnlocked, openVault } from './session.ts';
import { generateVaultKey } from './vault.ts';

afterEach(async () => { await lock(); vi.unstubAllGlobals(); });

test('a vault that cannot be read for a moment is still there, and still open', async () => {
  let answers: 'no' | 'none' | 'vault' = 'no';
  vi.stubGlobal('fetch', vi.fn(async (url: string) => {
    if (answers === 'no') throw new TypeError('offline');
    if (url !== '/api/pgp/vault') return new Response('[]');
    return answers === 'none' ? new Response(null, { status: 204 }) : Response.json({ revision: 1, manifest: { iv: '', ciphertext: '' }, keys: [], devices: [], recovery: null });
  }));
  // nothing is known yet: not "you have no vault"
  await expect(status()).rejects.toThrow('offline');
  answers = 'vault';
  expect((await status()).exists).toBe(true);
  openVault((await generateVaultKey()).key, new Map());
  answers = 'no';
  expect(await status()).toMatchObject({ exists: true, unlocked: true });
  expect(isUnlocked()).toBe(true);
  // the server says that it is gone
  answers = 'none';
  expect(await status()).toMatchObject({ exists: false, unlocked: false });
});
