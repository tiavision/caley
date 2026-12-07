-- The version of a contact's photo (contacts.rs `photo_rev`: a hash of it) beside the photo, so the
-- contact list reads neither photos nor vCards. NULL: not computed yet (the list computes it once);
-- '': no photo the server serves. A changed photo clears it.
ALTER TABLE cached_contacts ADD COLUMN photo_rev TEXT;

CREATE TRIGGER cached_contacts_photo_rev AFTER UPDATE OF photo ON cached_contacts
BEGIN
    UPDATE cached_contacts SET photo_rev = NULL WHERE rowid = NEW.rowid;
END;
