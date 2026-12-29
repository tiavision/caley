-- What a user is told on the pages (notices.rs): for now the errors of what runs in the background. One row per
-- kind and thing it is about (`subject`: an account's or a storage's id), its latest error; gone once it works again.
CREATE TABLE notices (
    user_id   TEXT NOT NULL REFERENCES user_settings(user_id) ON DELETE CASCADE,
    kind      TEXT NOT NULL,
    subject   TEXT NOT NULL,
    reason    TEXT NOT NULL,
    -- the part of the subject that failed (a mail folder, a calendar, a file); NULL: all of it
    item      TEXT,
    -- the error's own words
    detail    TEXT NOT NULL,
    -- the first failure since it last worked, and the latest (milliseconds)
    since     INTEGER NOT NULL,
    last_at   INTEGER NOT NULL,
    -- closed by the user: not shown again until the reason changes or it has worked in between
    dismissed INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (user_id, kind, subject)
);
