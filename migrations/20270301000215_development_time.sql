-- Development (ADR-131): time logged on stories. An entry is on a ticket,
-- a story, or neither (non-ticket time), and has an organization exactly
-- when it's on one. A story with time logged can't be deleted (archive it).

ALTER TABLE sd_time_entries
    ADD COLUMN story_id uuid REFERENCES dev_stories (id) ON DELETE RESTRICT;
CREATE INDEX sd_time_entries_story ON sd_time_entries (story_id) WHERE story_id IS NOT NULL;

ALTER TABLE sd_time_entries DROP CONSTRAINT sd_time_entries_check;
ALTER TABLE sd_time_entries ADD CONSTRAINT sd_time_entries_target CHECK (
    num_nonnulls(ticket_id, story_id) <= 1
    AND ((ticket_id IS NULL AND story_id IS NULL) = (org_id IS NULL))
);
