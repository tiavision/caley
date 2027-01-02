-- The mail list as conversations: the user's choice, on until they say otherwise.
ALTER TABLE user_settings ADD COLUMN group_mails INTEGER NOT NULL DEFAULT 1;
