-- A phone number's own name (Apple's X-ABLabel) is read from the card: forget the address books' sync state, so the next
-- sync reads every card again (`replace_addressbook_contacts`).
UPDATE cached_addressbooks SET ctag = NULL, sync_token = NULL;
