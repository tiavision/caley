-- Shared spaces of the wiki whose pages the browser encrypts (wiki/sealed.rs), by hazel-cms's id of the space.
CREATE TABLE IF NOT EXISTS encrypted_wikis (
    space       TEXT PRIMARY KEY,
    created_at  INTEGER NOT NULL DEFAULT (unixepoch())
);
-- Each member's copy of the wiki's key: an OpenPGP message to their own keys, opaque to the server.
CREATE TABLE IF NOT EXISTS encrypted_wiki_keys (
    space    TEXT NOT NULL REFERENCES encrypted_wikis(space) ON DELETE CASCADE,
    user_id  TEXT NOT NULL REFERENCES user_settings(user_id) ON DELETE CASCADE,
    message  TEXT NOT NULL,
    PRIMARY KEY (space, user_id)
);
CREATE INDEX IF NOT EXISTS idx_encrypted_wiki_keys_user ON encrypted_wiki_keys(user_id);
