-- Feed polls (sc-277): the feed's etag and last-modified from the last
-- check, sent back as If-None-Match / If-Modified-Since on the next, so an
-- unchanged feed isn't downloaded again. Cleared when the trigger changes.
ALTER TABLE workflow_triggers ADD COLUMN poll_state jsonb;
