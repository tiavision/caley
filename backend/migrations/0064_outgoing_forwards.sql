-- The Message-ID of the mail a held one passes on, marked `$Forwarded` once it is sent (email/send.rs).
ALTER TABLE outgoing_mails ADD COLUMN forwards TEXT;
