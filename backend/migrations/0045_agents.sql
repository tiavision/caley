-- AI agents a user has connected (src/agents/): each with what it may read and add, chosen by the user (`access`, JSON,
-- agents::Access). Secrets are kept only as SHA-256 hashes.
CREATE TABLE agent_connections (
    id            TEXT PRIMARY KEY,
    user_id       TEXT NOT NULL REFERENCES user_settings(user_id) ON DELETE CASCADE,
    -- the address of the client's own description (OAuth client ID metadata document) and what it called itself
    client_id     TEXT NOT NULL,
    client_name   TEXT NOT NULL,
    -- the host its sign-in went back to: where the data goes, or this computer (`localhost`)
    redirect_host TEXT NOT NULL,
    access        TEXT NOT NULL,
    created_at    INTEGER NOT NULL,
    last_used_at  INTEGER
);
CREATE INDEX agent_connections_user ON agent_connections(user_id);

CREATE TABLE agent_tokens (
    hash          BLOB PRIMARY KEY,
    connection_id TEXT NOT NULL REFERENCES agent_connections(id) ON DELETE CASCADE,
    kind          TEXT NOT NULL CHECK (kind IN ('access', 'refresh')),
    expires_at    INTEGER NOT NULL,
    -- a refresh token that was used: when
    used_at       INTEGER
);
CREATE INDEX agent_tokens_connection ON agent_tokens(connection_id);

-- What the user has approved and the agent has not collected yet (OAuth authorization codes): used once, for a minute.
CREATE TABLE agent_codes (
    hash          BLOB PRIMARY KEY,
    user_id       TEXT NOT NULL REFERENCES user_settings(user_id) ON DELETE CASCADE,
    client_id     TEXT NOT NULL,
    client_name   TEXT NOT NULL,
    redirect_uri  TEXT NOT NULL,
    challenge     TEXT NOT NULL,
    access        TEXT NOT NULL,
    expires_at    INTEGER NOT NULL
);
CREATE INDEX agent_codes_user ON agent_codes(user_id);
