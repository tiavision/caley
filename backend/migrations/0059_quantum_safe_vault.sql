-- The post-quantum half of the vault's locks (frontend/src/lib/pgp/hybrid.ts): a device's ML-KEM-768 public key beside
-- its ECDH one, and the ciphertext that a wrap has for it. NULL: a pair from before, until its device opens the vault.
ALTER TABLE pgp_devices ADD COLUMN mlkem_public TEXT;
ALTER TABLE pgp_vault_wraps ADD COLUMN mlkem_ciphertext TEXT;
