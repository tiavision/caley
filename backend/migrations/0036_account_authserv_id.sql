-- The authserv-id(s) of the account's own mail server (RFC 8601): only its Authentication-Results fields are read
-- (email/sender.rs). Space-separated; NULL: no authentication checks for the account.
ALTER TABLE imap_accounts ADD COLUMN authserv_id TEXT;
