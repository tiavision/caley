-- An email address's own name (X-ABLabel) is read from the card too, as a phone number's (0050): forget the address books'
-- sync state, so the next sync reads every card again (`replace_addressbook_contacts`).
UPDATE cached_addressbooks SET ctag = NULL, sync_token = NULL;
