-- Before tasks were cached, a sync kept no VTODO, and an incremental sync (or an unchanged ctag) only brings what
-- changes from now on: forget the sync state of the collections that take tasks, so the next sync is one full fetch
-- (`replace_calendar_events`), which stores their tasks.
UPDATE cached_calendars SET ctag = NULL, sync_token = NULL WHERE has_tasks = 1;
