// The vault's recovery key: a secret on paper that opens the vault when every passkey is lost. To the vault it is one
// more device (vault.ts), a key pair the vault key is wrapped for, so it goes on working when the vault key changes;
// only its private half is encrypted with the printed secret, not with a passkey's PRF output. The secret is shown once
// and never sent anywhere.
import { b64uDecode, b64uEncode, aesDecrypt, aesEncrypt, deriveKek, randomBytes } from './kek.ts';
import { unwrapWith, wrapVaultKey, type RecoveryBundle, type VaultRecovery } from './vault.ts';

// Crockford's base 32: no I, L, O or U, which a reader takes for something else.
const DIGITS = '0123456789ABCDEFGHJKMNPQRSTVWXYZ';
const SECRET_BYTES = 20;     // 160 bits: 32 digits
const SECRET_DIGITS = 32;
const CHECK_DIGITS = 4;
const KEK = 'caley-recovery-kek-v1';

export type RecoveryProblem = 'incomplete' | 'typo' | 'wrong';

/** Why a typed recovery key does not open the vault. */
export class RecoveryError extends Error {
  constructor(readonly problem: RecoveryProblem) {
    super(problem);
  }
}

function digits(bytes: Uint8Array, count: number): string {
  let text = '';
  let held = 0;
  let bits = 0;
  for (const byte of bytes) {
    held = (held << 8) | byte;
    bits += 8;
    while (bits >= 5 && text.length < count) {
      bits -= 5;
      text += DIGITS[(held >>> bits) & 31];
    }
    held &= (1 << bits) - 1;
  }
  return text;
}

async function check(secret: string): Promise<string> {
  const hash = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(`caley-recovery-check-v1|${secret}`));
  return digits(new Uint8Array(hash), CHECK_DIGITS);
}

/** A new recovery key as it is printed: nine groups of four, the last one a check for typing errors. */
export async function newRecoveryText(): Promise<string> {
  const secret = digits(randomBytes(SECRET_BYTES), SECRET_DIGITS);
  return (secret + await check(secret)).match(/.{4}/g)!.join('-');
}

/** The secret in what the user typed, however it is grouped and in either case. */
async function secretOf(text: string): Promise<Uint8Array> {
  const typed = text.toUpperCase().replace(/O/g, '0').replace(/[IL]/g, '1').replace(/[\s\p{Pd}.,]/gu, '');
  if (typed.length !== SECRET_DIGITS + CHECK_DIGITS) throw new RecoveryError('incomplete');
  const secret = typed.slice(0, SECRET_DIGITS);
  if (await check(secret) !== typed.slice(SECRET_DIGITS)) throw new RecoveryError('typo');
  return new TextEncoder().encode(secret);
}

/** The key pair for a recovery key, for the vault to keep (still without the vault key). */
export async function createRecovery(text: string): Promise<RecoveryBundle> {
  const pair = await crypto.subtle.generateKey({ name: 'ECDH', namedCurve: 'P-256' }, true, ['deriveBits']);
  const salt = randomBytes(32);
  const iv = randomBytes(12);
  const kek = await deriveKek((await secretOf(text)).slice().buffer, salt, KEK);
  const privateJwk = new TextEncoder().encode(JSON.stringify(await crypto.subtle.exportKey('jwk', pair.privateKey)));
  return {
    public_jwk: await crypto.subtle.exportKey('jwk', pair.publicKey),
    encrypted_private_jwk: b64uEncode(await aesEncrypt(kek, iv, privateJwk)),
    private_iv: b64uEncode(iv),
    hkdf_salt: b64uEncode(salt),
    created_at: Math.floor(Date.now() / 1000),
  };
}

export async function wrapForRecovery(rawVaultKey: Uint8Array, { wrap: _, ...bundle }: RecoveryBundle & Partial<VaultRecovery>): Promise<VaultRecovery> {
  return { ...bundle, wrap: await wrapVaultKey(rawVaultKey, { cred_id: 'recovery', public_jwk: bundle.public_jwk }) };
}

/** The vault key, opened with a typed recovery key; a RecoveryError when it is not the vault's. */
export async function openWithRecovery(recovery: VaultRecovery, text: string): Promise<{ raw: Uint8Array; key: CryptoKey }> {
  const kek = await deriveKek((await secretOf(text)).slice().buffer, b64uDecode(recovery.hkdf_salt), KEK);
  let privateJwk: JsonWebKey;
  try {
    const plain = await aesDecrypt(kek, b64uDecode(recovery.private_iv), b64uDecode(recovery.encrypted_private_jwk));
    privateJwk = JSON.parse(new TextDecoder().decode(plain)) as JsonWebKey;
  } catch {
    throw new RecoveryError('wrong');
  }
  const privateKey = await crypto.subtle.importKey('jwk', privateJwk, { name: 'ECDH', namedCurve: 'P-256' }, false, ['deriveBits']);
  return unwrapWith(privateKey, recovery.wrap);
}
