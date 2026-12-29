-- What the user answered to the invitations in their mail (src/calendar/invitations.rs), written once the organizer
-- was told: the calendar does not say it, since a declined event is not kept there. One row per event, and per
-- occurrence of a series that was invited to by itself.
CREATE TABLE invitation_answers (
    user_id     TEXT NOT NULL REFERENCES user_settings(user_id) ON DELETE CASCADE,
    uid         TEXT NOT NULL,
    -- names the occurrence, as itip.rs compares them; empty for the event itself
    occurrence  TEXT NOT NULL,
    -- the invitation's version that was answered (SEQUENCE, DTSTAMP)
    sequence    INTEGER NOT NULL,
    stamp       TEXT NOT NULL,
    -- ACCEPTED, TENTATIVE or DECLINED
    answer      TEXT NOT NULL,
    answered_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, uid, occurrence)
);
