-- Sales meetings in calendars (sc-255): events Huxley writes are for an
-- appointment on a ticket or a meeting on a deal or lead. The row keeps
-- which, by the item's id (no foreign key, as before: a removed item's
-- event still has to come out of the calendar).
ALTER TABLE wf_calendar_writes RENAME COLUMN appointment_id TO source_id;
ALTER TABLE wf_calendar_writes
    ADD COLUMN source text NOT NULL DEFAULT 'appointment'
        CHECK (source IN ('appointment', 'sales_meeting'));
ALTER TABLE wf_calendar_writes ALTER COLUMN source DROP DEFAULT;
