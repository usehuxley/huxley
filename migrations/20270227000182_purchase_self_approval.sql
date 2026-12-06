-- Whether whoever submits a purchase order may approve it too (decided
-- 2026-12-05: a setting). Allowed by default, as before, so a one-person
-- shop isn't stuck; turn it off to have someone else approve.
ALTER TABLE procurement_settings
    ADD COLUMN submitter_may_approve boolean NOT NULL DEFAULT true;
