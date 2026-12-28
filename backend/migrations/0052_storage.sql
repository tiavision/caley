-- The file storages a user connected by WebDAV (storage.rs), to attach files from and to put large files on.
CREATE TABLE storages (
    storage_id   TEXT PRIMARY KEY,
    user_id      TEXT NOT NULL REFERENCES user_settings(user_id) ON DELETE CASCADE,
    display_name TEXT NOT NULL,
    -- encrypted, as the CalDAV accounts' are
    base_url     TEXT NOT NULL,
    username     TEXT NOT NULL,
    password     TEXT NOT NULL,
    -- the folder for files sent as links, below the URL; NULL: none go there. At most one storage of a user has one.
    link_folder  TEXT,
    created_at   INTEGER NOT NULL
);
CREATE INDEX idx_storages_user ON storages (user_id);

-- Files sent as links (`/f/<id>`): on the storage, not here.
CREATE TABLE shared_files (
    id         TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL REFERENCES user_settings(user_id) ON DELETE CASCADE,
    storage_id TEXT NOT NULL REFERENCES storages(storage_id) ON DELETE CASCADE,
    -- the folder made for this file alone, below the storage's URL
    folder     TEXT NOT NULL,
    name       TEXT NOT NULL,
    size       INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    -- encrypted; NULL: whoever has the link has the file
    password   TEXT
);
CREATE INDEX idx_shared_files_user ON shared_files (user_id);
CREATE INDEX idx_shared_files_expires ON shared_files (expires_at);
