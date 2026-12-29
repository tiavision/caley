-- The phone apps a user has signed in with through Caley itself (src/app_auth/own.rs): the sign-in where the identity
-- provider has no client for the app. Secrets are kept only as SHA-256 hashes.
CREATE TABLE app_sign_ins (
    id            TEXT PRIMARY KEY,
    user_id       TEXT NOT NULL REFERENCES user_settings(user_id) ON DELETE CASCADE,
    -- what the phone calls itself
    device        TEXT NOT NULL,
    created_at    INTEGER NOT NULL,
    last_used_at  INTEGER NOT NULL
);
CREATE INDEX app_sign_ins_user ON app_sign_ins(user_id);

CREATE TABLE app_tokens (
    hash          BLOB PRIMARY KEY,
    sign_in_id    TEXT NOT NULL REFERENCES app_sign_ins(id) ON DELETE CASCADE,
    kind          TEXT NOT NULL CHECK (kind IN ('access', 'refresh')),
    -- counts the renewals: the tokens of one renewal have one number
    generation    INTEGER NOT NULL,
    created_at    INTEGER NOT NULL,
    used_at       INTEGER,
    -- given out, but the app never got them (it renewed again with the token before)
    void          INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX app_tokens_sign_in ON app_tokens(sign_in_id);

-- What the user has allowed and the app has not collected yet: used once, for a minute.
CREATE TABLE app_codes (
    hash          BLOB PRIMARY KEY,
    user_id       TEXT NOT NULL REFERENCES user_settings(user_id) ON DELETE CASCADE,
    challenge     TEXT NOT NULL,
    device        TEXT NOT NULL,
    expires_at    INTEGER NOT NULL
);
CREATE INDEX app_codes_user ON app_codes(user_id);

-- A phone's notifications end with its sign-in.
ALTER TABLE notification_subscriptions ADD COLUMN app_sign_in TEXT REFERENCES app_sign_ins(id) ON DELETE CASCADE;
CREATE INDEX notification_subscriptions_app ON notification_subscriptions(app_sign_in);
