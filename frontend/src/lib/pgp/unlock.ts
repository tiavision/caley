// Unlocking the synced OpenPGP vault from a page other than the settings (reading mail, an encrypted wiki), with the
// passkey of this browser.
import { SinterError } from '@tiaforge-ui/sinter';
import { m } from '@tiaforge-ui/sinter/messages';
import { openVault } from './session.ts';
import { decryptPrivateKeys, eraseBytes, localActiveDevice, readVault, rememberLocalDevice, unwrapVaultKey, validateVault } from './vault.ts';
import { unlock as webauthnUnlock } from './webauthn.ts';

/** Unlocks the vault, asking for this browser's passkey. */
export async function unlockVault(): Promise<true> {
  try {
    const vault = await readVault();
    if (!vault) throw new Error('no vault');
    const device = localActiveDevice(vault);
    if (!device) throw new Error('no local approved device');
    const { prfOutput } = await webauthnUnlock(device.prf_salt, device.cred_id);
    const { raw, key } = await unwrapVaultKey(device, prfOutput);
    try {
      await validateVault(vault, key, device.cred_id);
      openVault(key, await decryptPrivateKeys(key, vault.keys));
      rememberLocalDevice(device.cred_id);
      return true;
    } finally {
      eraseBytes(raw);
    }
  } catch (e) {
    if (e instanceof SinterError) throw e;   // openpgp could not be loaded: the markup says to reload
    console.error('[pgp] unlock vault failed', e);
    throw new Error(`${m.pgp_unlockError()} ${e instanceof Error ? e.message : String(e)}`);
  }
}
