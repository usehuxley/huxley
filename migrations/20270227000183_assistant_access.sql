-- What a conversation drew on (decided 2026-12-05: a saved conversation
-- doesn't stay readable once that access is gone): the permissions and
-- organizations its user held while it ran, accumulated over its life.
-- { "permissions": [...], "orgs": [...] }; none: from before this.
ALTER TABLE assistant_conversations ADD COLUMN access jsonb;
