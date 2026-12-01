-- What a calendar collection takes (its supported-calendar-component-set; none given: both): VEVENTs (events)
-- and VTODOs (tasks). Rediscovered at every sync.
ALTER TABLE cached_calendars ADD COLUMN has_events INTEGER NOT NULL DEFAULT 1;
ALTER TABLE cached_calendars ADD COLUMN has_tasks INTEGER NOT NULL DEFAULT 1;
