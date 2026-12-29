-- Whether a mailbox's unread messages are counted (the sidebar's badges, the tab title, virtual folders' counts):
-- 1 shown, 0 hidden, NULL the default by the mailbox's name (Junk and Trash hidden, email_db::shows_unread_by_default).
ALTER TABLE cached_mailboxes ADD COLUMN show_unread INTEGER;
