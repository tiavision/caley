-- Mails on their way out (email/outgoing.rs): held for a few seconds, in which the user can take them back, and the ones
-- that could not be sent. A row goes once its mail is sent.
CREATE TABLE outgoing_mails (
    id               TEXT PRIMARY KEY,
    user_id          TEXT NOT NULL REFERENCES user_settings(user_id) ON DELETE CASCADE,
    account_id       TEXT NOT NULL REFERENCES imap_accounts(account_id) ON DELETE CASCADE,
    -- its subject, for the notice when it could not be sent
    display_name     TEXT NOT NULL,
    -- the envelope: the sender, all recipients and the Bcc ones among them (JSON arrays)
    sender           TEXT NOT NULL,
    recipients       TEXT NOT NULL,
    bcc              TEXT NOT NULL,
    -- the message; empty once a mail that was not sent is in the drafts folder
    raw              BLOB NOT NULL,
    -- the draft it was written as, deleted once it is sent
    draft_message_id TEXT,
    -- epoch milliseconds
    send_at          INTEGER NOT NULL,
    -- 'held', 'sending', 'failed'
    state            TEXT NOT NULL
);
CREATE INDEX outgoing_mails_user ON outgoing_mails (user_id);
CREATE INDEX outgoing_mails_account ON outgoing_mails (account_id);
