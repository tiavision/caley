-- A task's URL (its iCalendar URL property) and, derived from it, the Message-ID of the mail it links to (`mail_mid`:
-- a Caley mail link `…/mail/?mid=<Message-ID>`, `caldav::tasks::mail_mid`), for "Tasks from this mail" and the
-- "From mail" list. A message is found by its Message-ID (GET /api/email/locate).
ALTER TABLE cached_tasks ADD COLUMN url TEXT;
ALTER TABLE cached_tasks ADD COLUMN mail_mid TEXT;
CREATE INDEX cached_tasks_mail_mid ON cached_tasks(mail_mid) WHERE mail_mid IS NOT NULL;
CREATE INDEX IF NOT EXISTS cached_messages_message_id ON cached_messages(message_id);
