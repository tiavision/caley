// The steps of the `pgpVault` actions (src/actions/pgp-vault.ts loads this module, with openpgp, on first use): the synced OpenPGP private-key vault of the settings page (src/components/pgp-settings.html).
// WebAuthn (PRF) and the vault crypto are src/lib/pgp/*; this module runs one user step each and returns a
// VaultView, which the page upserts into its `vault` resource. Private keys and the vault key never leave
// this browser and never enter sinter state: they live in src/lib/pgp/session.ts (unlocked keys) and here
// (the decrypted manifest, a key being imported). The server only ever sees ciphertext and public data.
import type * as openpgp from 'openpgp';
import {
  readVault,
  resetVault,
  generateVaultKey,
  createDeviceBundle,
  keepsHybrid,
  wrapVaultKey,
  unwrapVaultKey,
  pairingSas,
  encryptManifest,
  encryptPrivateKey,
  decryptPrivateKeys,
  initializeVault,
  storePendingDevice,
  updateVault,
  rememberLocalDevice,
  localActiveDevice,
  localActiveDevices,
  localPendingDevices,
  createVaultId,
  keyCommitment,
  manifestDevice,
  updatedManifestDevice,
  manifestCommitment,
  rememberVaultCheckpoint,
  validateVault,
  eraseBytes,
  recoveryCommitment,
  clearLocalVaultState,
  type VaultData,
  type DeviceRecord,
  type VaultManifest,
  type VaultKeyRecord,
  type VaultWrap,
  type EncryptedBlob,
  type RecoveryBundle,
  type DeviceBundle,
} from './vault.ts';
import { createRecovery, newRecoveryText, openWithRecovery, RecoveryError, wrapForRecovery } from './recovery.ts';
import { enroll, unlock as webauthnUnlock, listCredentials } from './webauthn.ts';
import { importPrivateKey, generatePrivateKey, getFingerprint, getKeyIdentities, getPrimaryEmail, addKeyIdentity, revokeKeyIdentity, type KeyIdentity, addQuantumSubkey, extractPublicKey, isQuantumSafe } from './keyring.ts';
import { parsePublicKey, listPublicKeys, type StoredPublicKey } from './public-keys.ts';
import { openVault, addKey as sessionAddKey, removeKey as sessionRemoveKey, getWrappingKey, getKeys, lock as sessionLock, isUnlocked } from './session.ts';
import { rewrapWikiKeys } from './wiki-key.ts';
import { SinterError } from '@tiaforge-ui/sinter';
import { apiFetch } from '../api.ts';
import { downloadFile } from '../share.ts';
import { m } from '@tiaforge-ui/sinter/messages';

/** A device (passkey) of the vault, as the page lists it. */
export interface VaultDeviceView {
  cred_id: string;
  label: string | null;
  status: 'pending' | 'active';
  /** this browser's own device (an approved one that can unlock, or one waiting for approval) */
  local: boolean;
  /** pending devices: the pairing code both browsers show */
  sas: string;
  /** the vault key is locked to it safely against quantum computers (src/lib/pgp/hybrid.ts) */
  quantum: boolean;
}

/** A private key in the vault: its User IDs come from the unlocked key, else from its stored public copy. */
export interface VaultKeyView {
  fingerprint: string;
  identities: KeyIdentity[];
  /** its public key can be downloaded (unlocked, or a public copy is stored) */
  exportable: boolean;
  /** what is encrypted to it is safe against quantum computers; null while neither it nor a public copy can be read */
  quantum: boolean | null;
}

/** What the settings page shows of the vault. */
export interface VaultView {
  exists: boolean;
  unlocked: boolean;
  /** passkeys registered without a vault: an interrupted setup */
  hasCredentials: boolean;
  keys: VaultKeyView[];
  active: VaultDeviceView[];
  pending: VaultDeviceView[];
  /** pairing code of this browser's pending device, while it waits for approval */
  pairingSas: string;
  /** when the recovery key was made (RFC 3339); null without one */
  recovery: string | null;
  /** the recovery key is made as the devices' pairs are (VaultDeviceView.quantum); true without one */
  recoveryQuantum: boolean;
}

let vault: VaultData | null = null;
let manifest: VaultManifest | null = null;          // decrypted while unlocked
let openedBy: string | null = null;                  // the device (credential id) that unlocked it, while unlocked
let imported: openpgp.PrivateKey | null = null;      // a key being imported, until it is added or the dialog closes
let ownPublic = new Map<string, StoredPublicKey>();
let storedIdentities = new Map<string, KeyIdentity[]>();
let storedQuantum = new Map<string, boolean>();
let hasCredentials = false;
let pairing = '';

async function cacheOwnPublicKeys(keys: StoredPublicKey[]) {
  ownPublic = new Map();
  storedIdentities = new Map();
  storedQuantum = new Map();
  for (const record of keys.filter((k) => k.is_own)) {
    try {
      // a copy whose armor is another key than its fingerprint (any request in the session can store one) is not
      // offered for download as the user's own public key, nor are its User IDs shown
      const key = await parsePublicKey(record.armored);
      if (getFingerprint(key) !== record.fingerprint) continue;
      ownPublic.set(record.fingerprint, record);
      storedIdentities.set(record.fingerprint, await getKeyIdentities(key));
      storedQuantum.set(record.fingerprint, await isQuantumSafe(key));
    } catch {
      // A malformed public copy (or openpgp that could not be loaded) must not prevent the private vault from loading.
    }
  }
}

async function reloadPublicKeys() {
  await cacheOwnPublicKeys(await listPublicKeys().catch(() => [...ownPublic.values()]));
}

function unlockedKey(fingerprint: string): openpgp.PrivateKey | undefined {
  return getKeys().find((k) => getFingerprint(k) === fingerprint);
}

async function view(): Promise<VaultView> {
  const unlocked = isUnlocked();
  if (!vault) return { exists: false, unlocked, hasCredentials, keys: [], active: [], pending: [], pairingSas: '', recovery: null, recoveryQuantum: true };
  const localActive = new Set(localActiveDevices(vault).map((d) => d.cred_id));
  const localPending = new Set(localPendingDevices(vault).map((d) => d.cred_id));
  const device = async (d: DeviceRecord): Promise<VaultDeviceView> => ({
    cred_id: d.cred_id,
    label: d.device_label,
    status: d.status,
    local: d.status === 'active' ? localActive.has(d.cred_id) : localPending.has(d.cred_id),
    sas: d.status === 'pending' ? await pairingSas(d) : '',
    quantum: !!d.mlkem_public,
  });
  const devices = await Promise.all(vault.devices.map(device));
  return {
    exists: true,
    unlocked,
    hasCredentials,
    keys: await Promise.all(vault.keys.map(async ({ fingerprint }) => {
      const key = unlockedKey(fingerprint);
      return {
        fingerprint,
        identities: key ? await getKeyIdentities(key) : (storedIdentities.get(fingerprint) ?? []),
        exportable: unlocked || ownPublic.has(fingerprint),
        quantum: key ? await isQuantumSafe(key) : (storedQuantum.get(fingerprint) ?? null),
      };
    })),
    active: devices.filter((d) => d.status === 'active'),
    pending: devices.filter((d) => d.status === 'pending'),
    pairingSas: localPending.size ? pairing : '',
    recovery: vault.recovery ? new Date(vault.recovery.created_at * 1000).toISOString() : null,
    recoveryQuantum: !vault.recovery || !!vault.recovery.mlkem_public,
  };
}

function requireUnlocked(): { vault: VaultData; manifest: VaultManifest; vaultKey: CryptoKey } {
  const vaultKey = getWrappingKey();
  if (!vault || !manifest || !vaultKey) throw new Error(m.pgp_unlockApproveFirst());
  return { vault, manifest, vaultKey };
}

function device(credId: string): DeviceRecord {
  const d = vault?.devices.find((x) => x.cred_id === credId);
  if (!d) throw new Error('unknown device');
  return d;
}

async function nextManifest(changes: Partial<Pick<VaultManifest, 'keys' | 'devices' | 'recovery'>>): Promise<VaultManifest> {
  const { vault: v, manifest: current } = requireUnlocked();
  return { ...current, ...changes, epoch: current.epoch + 1, previous_commitment: await manifestCommitment(v.manifest) };
}

async function checkpoint(next: VaultManifest, encrypted: EncryptedBlob) {
  const local = vault && localActiveDevice(vault);
  if (local) await rememberVaultCheckpoint(next, encrypted, local.cred_id);
}

async function uploadPublicKey(key: openpgp.PrivateKey, fingerprint: string) {
  await apiFetch('/api/pgp/key', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ fingerprint, email: await getPrimaryEmail(key), armored: extractPublicKey(key), is_own: true, source: 'imported' }),
  }).catch(() => {});
}

/**
 * Loads the vault, this browser's devices and the stored public copies of the own keys. A vault that cannot be read
 * (no connection for a moment) is not a vault that is not there: the one known stays, and stays unlocked; without one
 * this fails.
 */
export async function status(): Promise<VaultView> {
  // One round trip: the three requests do not depend on each other.
  const [v, credentials, publicKeys] = await Promise.all([
    readVault().catch((e: unknown) => { if (vault) return vault; throw e; }),
    listCredentials().catch(() => []),
    listPublicKeys().catch(() => []),
  ]);
  // a revision this page did not write: another device changed the vault (vault_changed)
  const changedElsewhere = !!v && !!vault && v.revision !== vault.revision;
  vault = v;
  if (isUnlocked() && (!v || changedElsewhere)) await reopen();
  const localPending = vault ? localPendingDevices(vault)[0] : undefined;
  pairing = localPending ? await pairingSas(localPending) : '';
  hasCredentials = credentials.length > 0;
  await cacheOwnPublicKeys(publicKeys);
  return view();
}

/**
 * The vault, changed by another device while this page has it open, opened again with the key this page holds:
 * validated as at unlock (manifest, commitments, the local checkpoint) and its keys decrypted again, so the next
 * change builds on it. Locked when that key no longer opens it (rotated, this device removed, the vault reset).
 */
async function reopen(): Promise<void> {
  const key = getWrappingKey();
  try {
    if (!vault || !key || !openedBy) throw new Error('vault gone');
    manifest = await validateVault(vault, key, openedBy);
    openVault(key, await decryptPrivateKeys(key, vault.keys));
  } catch (err) {
    sessionLock();
    manifest = null;
    openedBy = null;
    if (err instanceof SinterError) throw err;
  }
}

/** Unlocks the vault with one of its approved passkeys (WebAuthn PRF). */
export async function unlock(credId: string): Promise<VaultView> {
  const d = device(credId);
  if (!vault || d.status !== 'active') throw new Error('no approved vault device');
  const { prfOutput } = await webauthnUnlock(d.prf_salt, d.cred_id);
  const { raw, key } = await unwrapVaultKey(d, prfOutput);
  try {
    manifest = await validateVault(vault, key, d.cred_id);
    const keys = await decryptPrivateKeys(key, vault.keys);
    openVault(key, keys);
    openedBy = d.cred_id;
    if (!d.mlkem_public && keepsHybrid(vault)) await upgradeDevice(d, prfOutput);
    for (const [fp, privateKey] of keys) await uploadPublicKey(privateKey, fp);
    await reloadPublicKeys();
    rememberLocalDevice(d.cred_id);
    return view();
  } finally {
    eraseBytes(raw);
  }
}

/**
 * A device from before its key pair was safe against quantum computers gets a new pair, which only its own passkey can
 * give it, so when it opens the vault. The vault key is a new one too: whoever kept the old wrap could find the old
 * vault key in it one day. What fails here is tried again the next time.
 */
async function upgradeDevice(d: DeviceRecord, prfOutput: ArrayBuffer): Promise<void> {
  try {
    await rekey(getKeys(), { replaceDevice: await createDeviceBundle(d.cred_id, d.prf_salt, prfOutput) });
  } catch (err) {
    console.warn('[pgp] the device keeps its old key pair:', err);
  }
}

/** Forgets the unlocked keys. */
export async function lock(): Promise<VaultView> {
  sessionLock();
  manifest = null;
  openedBy = null;
  return view();
}

/** Deletes the vault and its passkeys on the server and this browser's vault state. */
export async function reset(): Promise<VaultView> {
  await resetVault();
  sessionLock();
  clearLocalVaultState();
  vault = null;
  manifest = null;
  openedBy = null;
  hasCredentials = false;
  pairing = '';
  return view();
}

/** Decrypts an armored private key with its passphrase and holds it for store(). */
export async function readKey(armored: string, passphrase: string): Promise<{ fingerprint: string }> {
  imported = null;
  const key = await importPrivateKey(armored, passphrase);
  imported = key;
  return { fingerprint: getFingerprint(key) };
}

/** Generates a new private key for `name <email>` and holds it for store(), like readKey(). */
export async function generateKey(name: string, email: string): Promise<{ fingerprint: string }> {
  imported = null;
  const key = await generatePrivateKey({ name: name.trim(), email: email.trim() });
  imported = key;
  return { fingerprint: getFingerprint(key) };
}

/** Drops a key read by readKey() that was not stored (the import dialog closed). */
export function forgetKey(): void {
  imported = null;
}

/** First setup: a passkey (with PRF) for this browser, and a new vault holding the imported or generated key. */
async function create(label: string): Promise<VaultView> {
  const key = imported;
  if (!key) throw new Error('no key');
  const name = label || 'My device';
  const result = await enroll(name);
  if (!result.hasPrf) throw new Error('prf_not_supported');
  const fingerprint = getFingerprint(key);
  const bundle = await createDeviceBundle(result.credentialId, result.prfSalt, result.prfOutput);
  const { raw, key: vaultKey } = await generateVaultKey();
  try {
    const record = await encryptPrivateKey(vaultKey, fingerprint, key);
    const wrap = await wrapVaultKey(raw, bundle);
    const next: VaultManifest = {
      format: 2,
      vault_id: createVaultId(),
      epoch: 1,
      previous_commitment: null,
      keys: [{ fingerprint: record.fingerprint, commitment: await keyCommitment(record) }],
      devices: [await manifestDevice(bundle, name, wrap)],
    };
    const encrypted = await encryptManifest(vaultKey, next);
    await initializeVault(encrypted, record, bundle, wrap);
    rememberLocalDevice(bundle.cred_id);
    await rememberVaultCheckpoint(next, encrypted, bundle.cred_id);
    await uploadPublicKey(key, fingerprint);
    openVault(vaultKey, new Map([[fingerprint, key]]));
    openedBy = bundle.cred_id;
    manifest = next;
    vault = { revision: 1, manifest: encrypted, keys: [record], devices: [{ ...bundle, device_label: name, status: 'active', wrap }], recovery: null };
    imported = null;
    await reloadPublicKeys();
    return view();
  } finally {
    eraseBytes(raw);
  }
}

async function storeKey(key: openpgp.PrivateKey): Promise<void> {
  const { vault: v, manifest: current, vaultKey } = requireUnlocked();
  const fingerprint = getFingerprint(key);
  const record = await encryptPrivateKey(vaultKey, fingerprint, key);
  const next = await nextManifest({
    keys: [...current.keys.filter((k) => k.fingerprint !== fingerprint), { fingerprint, commitment: await keyCommitment(record) }],
  });
  const encrypted = await encryptManifest(vaultKey, next);
  const revision = await updateVault({ expected_revision: v.revision, manifest: encrypted, upsert_keys: [record] });
  await checkpoint(next, encrypted);
  manifest = next;
  vault = { ...v, revision, manifest: encrypted, keys: [...v.keys.filter((k) => k.fingerprint !== fingerprint), record] };
  sessionAddKey(fingerprint, key);
  await uploadPublicKey(key, fingerprint);
  await reloadPublicKeys();
}

/** Stores the key read by readKey() or made by generateKey(): in a new vault with a passkey named `label`, or in the unlocked vault. */
export async function store(label: string): Promise<VaultView> {
  if (!vault) return create(label);
  if (!imported) throw new Error('no key');
  await storeKey(imported);
  imported = null;
  return view();
}

/** Certifies another User ID on an unlocked key. */
export async function addIdentity(fingerprint: string, name: string, email: string, comment: string): Promise<VaultView> {
  const key = unlockedKey(fingerprint);
  if (!key) throw new Error('vault is locked');
  await storeKey(await addKeyIdentity(key, { name: name.trim(), email: email.trim(), ...(comment.trim() ? { comment: comment.trim() } : {}) }));
  return view();
}

/** Marks an identity of an unlocked key as no longer valid, for good (revokeKeyIdentity). */
export async function revokeIdentity(fingerprint: string, userID: string): Promise<VaultView> {
  const key = unlockedKey(fingerprint);
  if (!key) throw new Error('vault is locked');
  await storeKey(await revokeKeyIdentity(key, userID));
  return view();
}

/**
 * Gives an unlocked key a post-quantum encryption subkey, then locks the encrypted wikis' keys to it. Only once the
 * vault is locked safely against quantum computers for every device and the recovery key: the server's copy of the
 * vault would else give the new subkey away with the old ones. A wiki that fails here is tried again when it is opened
 * (src/lib/sealed-wiki.ts).
 */
export async function makeQuantumSafe(fingerprint: string): Promise<VaultView> {
  const { vault: v } = requireUnlocked();
  const key = unlockedKey(fingerprint);
  if (!key) throw new Error('vault is locked');
  if (v.devices.some((d) => d.status === 'active' && !d.mlkem_public) || (v.recovery && !v.recovery.mlkem_public)) throw new Error(m.pgp_quantumLocksFirst());
  if (!await isQuantumSafe(key)) await storeKey(await addQuantumSubkey(key));
  await rewrapWikiKeys(getKeys()).catch((e) => console.warn('[pgp] wikis keep their old locks:', e));
  return view();
}

/** Merges an updated public key (new User IDs, subkeys, expiry) into its unlocked private key. */
export async function updatePublic(fingerprint: string, armored: string): Promise<VaultView> {
  const key = unlockedKey(fingerprint);
  if (!key) throw new Error('vault is locked');
  const publicKey = await parsePublicKey(armored);
  if (getFingerprint(publicKey) !== fingerprint) throw new Error(m.pgp_publicKeyMismatch());
  await storeKey(await key.update(publicKey));
  return view();
}

/** Saves the key's public part as <fingerprint>.asc. */
export function exportPublic(fingerprint: string): void {
  const key = unlockedKey(fingerprint);
  const armored = key ? extractPublicKey(key) : ownPublic.get(fingerprint)?.armored;
  if (armored) downloadFile(`${fingerprint}.asc`, armored, 'application/pgp-keys');
}

/** Registers a passkey of this browser as a pending device; an unlocked approved device approves it. */
export async function register(label: string): Promise<VaultView> {
  const name = label || 'My device';
  vault ??= await readVault();
  const result = await enroll(name);
  const bundle = await createDeviceBundle(result.credentialId, result.prfSalt, result.prfOutput, keepsHybrid(vault));
  await storePendingDevice(bundle);
  rememberLocalDevice(bundle.cred_id);
  pairing = await pairingSas(bundle);
  if (vault && manifest && isUnlocked()) {
    vault = {
      ...vault,
      devices: [...vault.devices.filter((d) => d.cred_id !== bundle.cred_id), { ...bundle, device_label: name, status: 'pending', wrap: null }],
    };
    return view();
  }
  return status();
}

/** Approves a pending device: wraps the vault key for it (after re-checking the vault with this browser's passkey). */
export async function approve(credId: string): Promise<VaultView> {
  const { vault: v } = requireUnlocked();
  const d = device(credId);
  const local = localActiveDevice(v);
  if (!local) throw new Error('no local approved device');
  const { prfOutput } = await webauthnUnlock(local.prf_salt, local.cred_id);
  const { raw, key } = await unwrapVaultKey(local, prfOutput);
  try {
    manifest = await validateVault(v, key, local.cred_id);
    const wrap = await wrapVaultKey(raw, d);
    const next = await nextManifest({ devices: [...manifest.devices, await manifestDevice(d, d.device_label ?? 'My device', wrap)] });
    const encrypted = await encryptManifest(key, next);
    const revision = await updateVault({ expected_revision: v.revision, manifest: encrypted, approve_device: { cred_id: d.cred_id, wrap } });
    await rememberVaultCheckpoint(next, encrypted, local.cred_id);
    manifest = next;
    vault = { ...v, revision, manifest: encrypted, devices: v.devices.map((x) => (x.cred_id === d.cred_id ? { ...x, status: 'active', wrap } : x)) };
    return view();
  } finally {
    eraseBytes(raw);
  }
}

/**
 * Re-encrypts the vault under a new vault key for the remaining devices: rotation, removing a key
 * (so its old ciphertext cannot be decrypted with a key a removed device might still hold), removing a device, or
 * another recovery key (`recovery`: a new one, null none; left out, the vault's own stays), or an active device's new
 * key pair (`replaceDevice`).
 */
async function rekey(
  keys: openpgp.PrivateKey[],
  { removeDevice, deleteKey, recovery, replaceDevice }: { removeDevice?: string; deleteKey?: string; recovery?: RecoveryBundle | null; replaceDevice?: DeviceBundle } = {},
): Promise<void> {
  const { vault: v, manifest: current } = requireUnlocked();
  const devices = current.devices.filter((d) => d.cred_id !== removeDevice);
  const { raw, key: vaultKey } = await generateVaultKey();
  try {
    const records: VaultKeyRecord[] = await Promise.all(keys.map((k) => encryptPrivateKey(vaultKey, getFingerprint(k), k)));
    const bundle = recovery === undefined ? v.recovery : recovery;
    const nextRecovery = bundle && await wrapForRecovery(raw, bundle);
    const replaced = (credId: string) => (replaceDevice?.cred_id === credId ? replaceDevice : null);
    const wraps: VaultWrap[] = await Promise.all(devices.map((d) => wrapVaultKey(raw, replaced(d.cred_id) ?? d)));
    const next = await nextManifest({
      keys: await Promise.all(records.map(async (r) => ({ fingerprint: r.fingerprint, commitment: await keyCommitment(r) }))),
      devices: await Promise.all(devices.map((d, i) => {
        const bundle = replaced(d.cred_id);
        return bundle ? manifestDevice(bundle, d.device_label, wraps[i]!) : updatedManifestDevice(d, wraps[i]!);
      })),
      recovery: nextRecovery && await recoveryCommitment(nextRecovery),
    });
    const encrypted = await encryptManifest(vaultKey, next);
    const revision = await updateVault({
      expected_revision: v.revision,
      manifest: encrypted,
      upsert_keys: records,
      replace_wraps: wraps,
      ...(deleteKey ? { delete_keys: [deleteKey] } : {}),
      ...(removeDevice ? { remove_device: removeDevice } : {}),
      ...(replaceDevice ? { replace_device: replaceDevice } : {}),
      ...(nextRecovery ? { recovery: nextRecovery } : { remove_recovery: true }),
    });
    await checkpoint(next, encrypted);
    manifest = next;
    const wrapsById = new Map(wraps.map((w) => [w.cred_id, w]));
    vault = {
      ...v,
      revision,
      manifest: encrypted,
      keys: records,
      recovery: nextRecovery,
      devices: v.devices
        .filter((d) => d.cred_id !== removeDevice)
        .map((d) => (wrapsById.has(d.cred_id) ? { ...d, ...replaced(d.cred_id), wrap: wrapsById.get(d.cred_id)! } : d)),
    };
    openVault(vaultKey, new Map(keys.map((k) => [getFingerprint(k), k])));
  } finally {
    eraseBytes(raw);
  }
}

/** Replaces the vault key (all keys re-encrypted, all devices re-wrapped). */
export async function rotate(): Promise<VaultView> {
  await rekey(getKeys());
  return view();
}

/** Removes a private key from the vault; the keys of encrypted wikis go over to those that stay. */
export async function removeKey(fingerprint: string): Promise<VaultView> {
  requireUnlocked();
  const stay = getKeys().filter((k) => getFingerprint(k) !== fingerprint);
  await rewrapWikiKeys(stay);
  await rekey(stay, { deleteKey: fingerprint });
  sessionRemoveKey(fingerprint);
  return view();
}

/** Removes a device (approved or pending); the last approved one cannot be removed. */
export async function removeDevice(credId: string): Promise<VaultView> {
  const { manifest: current } = requireUnlocked();
  const d = device(credId);
  if (d.status === 'active' && current.devices.every((x) => x.cred_id === credId)) throw new Error('cannot remove the last active device');
  await rekey(getKeys(), { removeDevice: credId });
  return view();
}

/** A new recovery key to print, and the address to use it at. The vault knows nothing of it until storeRecovery(). */
export async function newRecovery(): Promise<{ text: string; address: string }> {
  return { text: await newRecoveryText(), address: location.origin };
}

/** Makes `text` (from newRecovery()) the vault's recovery key, in place of an earlier one, which opens nothing from
 *  then on: the vault key is a new one. */
export async function storeRecovery(text: string): Promise<VaultView> {
  await rekey(getKeys(), { recovery: await createRecovery(text) });
  return view();
}

/** Ends the recovery key: the vault gets a new key that is not wrapped for it. */
export async function removeRecovery(): Promise<VaultView> {
  await rekey(getKeys(), { recovery: null });
  return view();
}

function recoveryErrorText(err: unknown): unknown {
  if (!(err instanceof RecoveryError)) return err;
  return new Error({ incomplete: m.pgp_recoveryIncomplete, typo: m.pgp_recoveryTypo, wrong: m.pgp_recoveryWrong }[err.problem]());
}

/** Opens the vault with the printed recovery key and makes a new passkey of this browser one of its devices. */
export async function restore(text: string, label: string): Promise<VaultView> {
  const v = vault;
  if (!v?.recovery) throw new Error('no recovery key');
  const { raw, key } = await openWithRecovery(v.recovery, text).catch((err: unknown) => { throw recoveryErrorText(err); });
  try {
    const current = await validateVault(v, key, null);
    const keys = await decryptPrivateKeys(key, v.keys);
    const name = label || 'My device';
    const result = await enroll(name).catch((err: unknown) => {
      // the browser knows a passkey of this vault here: there is nothing to recover
      throw (err as { name?: string }).name === 'InvalidStateError' ? new Error(m.pgp_recoveryHasPasskey()) : err;
    });
    const bundle = await createDeviceBundle(result.credentialId, result.prfSalt, result.prfOutput);
    await storePendingDevice(bundle);
    const wrap = await wrapVaultKey(raw, bundle);
    const next: VaultManifest = {
      ...current,
      devices: [...current.devices, await manifestDevice(bundle, name, wrap)],
      epoch: current.epoch + 1,
      previous_commitment: await manifestCommitment(v.manifest),
    };
    const encrypted = await encryptManifest(key, next);
    const revision = await updateVault({ expected_revision: v.revision, manifest: encrypted, approve_device: { cred_id: bundle.cred_id, wrap } });
    rememberLocalDevice(bundle.cred_id);
    await rememberVaultCheckpoint(next, encrypted, bundle.cred_id);
    manifest = next;
    openedBy = bundle.cred_id;
    vault = {
      ...v,
      revision,
      manifest: encrypted,
      devices: [...v.devices, { ...bundle, device_label: name, status: 'active', wrap }],
    };
    openVault(key, keys);
    await reloadPublicKeys();
    return view();
  } finally {
    eraseBytes(raw);
  }
}

/** Saves what the printed page says as a text file. */
export function saveRecoveryFile(text: string): void {
  const lines = [m.pgp_recoveryPrintTitle(), '', text, '', m.pgp_recoveryPrintHint({ address: location.origin }), ''];
  downloadFile('caley-recovery-key.txt', lines.join('\n'), 'text/plain');
}

/** Prints the page: with the recovery key's dialog open, that alone (settings.scss). */
export function printRecovery(): void {
  window.print();
}
