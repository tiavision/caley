-- Grouped vCard properties (Apple's item1.TEL), types after the first (type=INTERNET;type=HOME) and an escaped ";" in
-- an address were not read before: forget the address books' sync state, so the next sync reads every card again
-- (`replace_addressbook_contacts`).
UPDATE cached_addressbooks SET ctag = NULL, sync_token = NULL;
