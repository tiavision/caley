-- The recovery key of a user's OpenPGP vault: opens the vault when every passkey is lost. The user keeps the secret (on
-- paper); here is only what it opens, opaque to the server (pgp.rs, `VaultRecovery`, as JSON). Gone with the vault.
CREATE TABLE IF NOT EXISTS pgp_vault_recovery (
    user_id  TEXT PRIMARY KEY REFERENCES pgp_vaults(user_id) ON DELETE CASCADE,
    record   TEXT NOT NULL
);
