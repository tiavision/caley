-- What is put below the mails written as an identity: Markdown in which a line's end is one, '' for none.
ALTER TABLE email_identities ADD COLUMN signature TEXT NOT NULL DEFAULT '';
