-- A contact that is a company (vCard's `X-ABShowAs:COMPANY` or `KIND:org`), read from the card by every sync.
ALTER TABLE cached_contacts ADD COLUMN company INTEGER NOT NULL DEFAULT 0;
-- Those cached already are found by reading every card again with the next sync (`replace_addressbook_contacts`).
UPDATE cached_addressbooks SET ctag = NULL, sync_token = NULL;
