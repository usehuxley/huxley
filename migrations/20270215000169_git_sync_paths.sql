-- Git sync (ADR-116) writes more kinds of item, and some are more than one
-- file: a script's details and its source, an integration's spec and its
-- overlay. Each item's files are kept together, the main one first.

ALTER TABLE git_sync_files RENAME COLUMN path TO paths;
ALTER TABLE git_sync_files ALTER COLUMN paths TYPE text[] USING ARRAY[paths];
