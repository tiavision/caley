-- Encrypted wikis with several members (wiki/sealed/members.rs). Taking someone out makes a new key: `generation` counts
-- them. `renew`: somebody left by themselves, so an owner is to make a new one.
ALTER TABLE encrypted_wikis ADD COLUMN generation INTEGER NOT NULL DEFAULT 1;
ALTER TABLE encrypted_wikis ADD COLUMN renew INTEGER NOT NULL DEFAULT 0;
ALTER TABLE encrypted_wiki_keys ADD COLUMN generation INTEGER NOT NULL DEFAULT 1;
-- The key as an owner gave it to a member: an OpenPGP message to the member's key, signed by the owner. The member's
-- browser checks whose signature it is and then keeps a copy of its own (encrypted_wiki_keys).
CREATE TABLE IF NOT EXISTS encrypted_wiki_offers (
    space       TEXT NOT NULL REFERENCES encrypted_wikis(space) ON DELETE CASCADE,
    user_id     TEXT NOT NULL REFERENCES user_settings(user_id) ON DELETE CASCADE,
    from_user   TEXT NOT NULL REFERENCES user_settings(user_id) ON DELETE CASCADE,
    generation  INTEGER NOT NULL,
    message     TEXT NOT NULL,
    PRIMARY KEY (space, user_id)
);
CREATE INDEX IF NOT EXISTS idx_encrypted_wiki_offers_user ON encrypted_wiki_offers(user_id);
CREATE INDEX IF NOT EXISTS idx_encrypted_wiki_offers_from ON encrypted_wiki_offers(from_user);
