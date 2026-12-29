-- A collection whose current-user-privilege-set lacks DAV:write (and write-content, all): the server refuses
-- writes to it. Rediscovered at every sync.
ALTER TABLE cached_calendars ADD COLUMN server_read_only INTEGER NOT NULL DEFAULT 0;

-- The collections the user made read-only in Caley (Caley refuses writes to them; nothing is told the server).
-- Kept across rediscovery, dropped with the collection, as deactivated_calendars.
CREATE TABLE read_only_calendars (
    account_id    TEXT NOT NULL REFERENCES caldav_accounts(account_id) ON DELETE CASCADE,
    calendar_href TEXT NOT NULL,
    PRIMARY KEY (account_id, calendar_href)
);
