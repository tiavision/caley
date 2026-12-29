// The key pairs the vault key is locked to (vault.ts: a device's, the recovery key's): ECDH on P-256 and ML-KEM-768
// together, so that whoever copies the server's data today and has a quantum computer one day cannot open them, and a
// flaw found in the young ML-KEM (or its code) leaves what ECDH gives. Both secrets go into the wrapping key.
// Pairs made before Caley 3.0 have ECDH alone (`mlkem_public` missing) until their device opens the vault again.
import { b64uDecode, b64uEncode, deriveKek, deriveSharedKek, randomBytes } from './kek.ts';

/** (loaded when the vault is first opened: every page has this module) */
const kem = async () => (await import('@noble/post-quantum/ml-kem.js')).ml_kem768;

const ECDH = { name: 'ECDH', namedCurve: 'P-256' };

export interface HybridPublic {
  public_jwk: JsonWebKey;
  /** the ML-KEM-768 public key, base64url; missing or null in a pair without one */
  mlkem_public?: string | null;
}

/** What the private half is read from: both keys, as JSON, encrypted by whoever holds it. */
interface StoredPrivate { ecdh: JsonWebKey; mlkem_seed: string }

export interface HybridPrivate { ecdh: CryptoKey; mlkem: { secretKey: Uint8Array; publicKey: Uint8Array } | null }

export interface HybridSender {
  ephemeral_public_jwk: JsonWebKey;
  /** the ML-KEM-768 ciphertext, base64url; missing or null where the pair has ECDH alone */
  mlkem_ciphertext?: string | null;
}

/** A new pair: its public half, and the private one as bytes to encrypt. `mlkem` false: ECDH alone, for a server that
 *  keeps no more (vault.ts, keepsHybrid). */
export async function newPair(mlkem = true): Promise<{ pair: HybridPublic; privateBytes: Uint8Array }> {
  const ecdh = await crypto.subtle.generateKey(ECDH, true, ['deriveBits']);
  const [public_jwk, privateJwk] = await Promise.all([crypto.subtle.exportKey('jwk', ecdh.publicKey), crypto.subtle.exportKey('jwk', ecdh.privateKey)]);
  if (!mlkem) return { pair: { public_jwk }, privateBytes: new TextEncoder().encode(JSON.stringify(privateJwk)) };
  const seed = randomBytes(64);
  const stored: StoredPrivate = { ecdh: privateJwk, mlkem_seed: b64uEncode(seed) };
  return {
    pair: { public_jwk, mlkem_public: b64uEncode((await kem()).keygen(seed).publicKey) },
    privateBytes: new TextEncoder().encode(JSON.stringify(stored)),
  };
}

/** The private half from its decrypted bytes (a pair with ECDH alone: its JWK). */
export async function readPrivate(bytes: ArrayBuffer): Promise<HybridPrivate> {
  const stored = JSON.parse(new TextDecoder().decode(bytes)) as StoredPrivate | JsonWebKey;
  const hybrid = 'mlkem_seed' in stored ? stored : null;
  return {
    ecdh: await crypto.subtle.importKey('jwk', hybrid ? hybrid.ecdh : stored as JsonWebKey, ECDH, false, ['deriveBits']),
    mlkem: hybrid && (await kem()).keygen(b64uDecode(hybrid.mlkem_seed)),
  };
}

const point = ({ x, y }: JsonWebKey) => `${x}.${y}`;

/** The wrapping key from both secrets, bound to everything they came from: neither half can be exchanged for another. */
async function combined(mlkem: Uint8Array, ecdh: ArrayBuffer, salt: Uint8Array, seen: string[]): Promise<CryptoKey> {
  const secrets = new Uint8Array(mlkem.length + ecdh.byteLength);
  secrets.set(mlkem);
  secrets.set(new Uint8Array(ecdh), mlkem.length);
  const transcript = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(JSON.stringify(seen)));
  return deriveKek(secrets.buffer, salt, `caley-vault-wrap-v2|${b64uEncode(transcript)}`);
}

/** A wrapping key that only the holder of `to`'s private half finds again, with `sender`. */
export async function sendTo(to: HybridPublic, salt: Uint8Array): Promise<{ sender: HybridSender; key: CryptoKey }> {
  const recipient = await crypto.subtle.importKey('jwk', to.public_jwk, ECDH, false, []);
  const ephemeral = await crypto.subtle.generateKey(ECDH, true, ['deriveBits']);
  const shared = await crypto.subtle.deriveBits({ name: 'ECDH', public: recipient }, ephemeral.privateKey, 256);
  const ephemeral_public_jwk = await crypto.subtle.exportKey('jwk', ephemeral.publicKey);
  if (!to.mlkem_public) return { sender: { ephemeral_public_jwk }, key: await deriveSharedKek(shared, salt) };
  const { cipherText, sharedSecret } = (await kem()).encapsulate(b64uDecode(to.mlkem_public));
  const mlkem_ciphertext = b64uEncode(cipherText);
  return {
    sender: { ephemeral_public_jwk, mlkem_ciphertext },
    key: await combined(sharedSecret, shared, salt, [point(to.public_jwk), to.mlkem_public, point(ephemeral_public_jwk), mlkem_ciphertext]),
  };
}

/** The wrapping key that `sendTo` made for `to`, whose private half is `mine`. */
export async function receive(mine: HybridPrivate, to: HybridPublic, sender: HybridSender, salt: Uint8Array): Promise<CryptoKey> {
  const ephemeral = await crypto.subtle.importKey('jwk', sender.ephemeral_public_jwk, ECDH, false, []);
  const shared = await crypto.subtle.deriveBits({ name: 'ECDH', public: ephemeral }, mine.ecdh, 256);
  // Without the post-quantum part although the pair has one: a page from before 3.0, still open, let the device in
  // (vault.ts, validateVault). Nobody gains by it: what comes out counts only when the manifest vouches for the wrap.
  if (!mine.mlkem || !sender.mlkem_ciphertext) return deriveSharedKek(shared, salt);
  return combined((await kem()).decapsulate(b64uDecode(sender.mlkem_ciphertext), mine.mlkem.secretKey), shared, salt,
    [point(to.public_jwk), b64uEncode(mine.mlkem.publicKey), point(sender.ephemeral_public_jwk), sender.mlkem_ciphertext]);
}
