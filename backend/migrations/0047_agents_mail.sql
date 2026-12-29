-- What the server says a mailbox is for (`junk`, `trash`; empty: neither), found by each sync. NULL until then: AI
-- agents (src/agents/) read only mailboxes known to be neither.
ALTER TABLE cached_mailboxes ADD COLUMN special TEXT;

-- What a connected AI agent did, for the user to look at: the tool, and where in Caley what it read or added is (`url`,
-- a path). No text of it, nor what was searched for. Kept for 30 days.
CREATE TABLE agent_log (
    id            INTEGER PRIMARY KEY,
    connection_id TEXT NOT NULL REFERENCES agent_connections(id) ON DELETE CASCADE,
    at            INTEGER NOT NULL,
    tool          TEXT NOT NULL,
    url           TEXT
);
CREATE INDEX agent_log_connection ON agent_log(connection_id, at);
