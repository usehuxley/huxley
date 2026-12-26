-- sc-333: a merged pull request moving its story to done is the built-in
-- Development Git pack's workflow now (story.git_link_changed →
-- core.story.move); the workflow being on is the switch.
ALTER TABLE dev_git_sources DROP COLUMN move_on_merge;
