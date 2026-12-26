-- Whether others see a collection too, as far as its server says (found anew by each sync): AI agents add nothing to
-- such a one (src/agents/).
ALTER TABLE cached_calendars ADD COLUMN shared INTEGER NOT NULL DEFAULT 0;

-- The user's timezone (IANA) where they connected the agent: what "today at 5" means to it.
ALTER TABLE agent_connections ADD COLUMN timezone TEXT;
ALTER TABLE agent_codes ADD COLUMN timezone TEXT;
