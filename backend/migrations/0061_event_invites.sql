-- What the guests of the user's events were told by mail (src/calendar/inviting.rs), so that a change goes to those who
-- know of the event, a removed guest hears of it, and an answer to an earlier date does not count for a new one.
CREATE TABLE event_invites (
    user_id     TEXT NOT NULL REFERENCES user_settings(user_id) ON DELETE CASCADE,
    uid         TEXT NOT NULL,
    -- the identity it went out as
    identity_id TEXT NOT NULL,
    -- when the event and its changed occurrences are, as told (JSON, itip::own::Times)
    times       TEXT NOT NULL,
    -- the SEQUENCE these times were first told with: earlier answers are to other ones
    sequence    INTEGER NOT NULL,
    -- SHA-256 of what was told, but for the guests: unchanged, only new guests are written to
    said        TEXT NOT NULL,
    PRIMARY KEY (user_id, uid)
);

CREATE TABLE event_guests (
    user_id TEXT NOT NULL REFERENCES user_settings(user_id) ON DELETE CASCADE,
    uid     TEXT NOT NULL,
    -- lower case
    email   TEXT NOT NULL,
    name    TEXT NOT NULL,
    PRIMARY KEY (user_id, uid, email)
);

-- The latest answer of each guest that was taken into the event; an earlier mail opened again changes nothing.
CREATE TABLE event_replies (
    user_id    TEXT NOT NULL REFERENCES user_settings(user_id) ON DELETE CASCADE,
    uid        TEXT NOT NULL,
    email      TEXT NOT NULL,
    -- names the occurrence, as itip.rs compares them; empty for the event itself
    occurrence TEXT NOT NULL,
    sequence   INTEGER NOT NULL,
    stamp      TEXT NOT NULL,
    PRIMARY KEY (user_id, uid, email, occurrence)
);
