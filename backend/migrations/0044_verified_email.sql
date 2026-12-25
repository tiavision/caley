-- The email address the identity provider says it has verified (OIDC `email` with `email_verified`), lower case, as of the
-- user's last sign-in; NULL when it said none. People are added to a wiki space by it, and by nothing else: not by the
-- mail accounts and identities they set up (wiki.rs, `find_person`).
ALTER TABLE user_settings ADD COLUMN verified_email TEXT;
CREATE INDEX idx_user_settings_verified_email ON user_settings (verified_email) WHERE verified_email IS NOT NULL;
