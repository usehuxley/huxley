-- One "bill only approved time" setting (sc-202): Settings → Billing's,
-- per provider, which invoicing has always used. The timesheet settings'
-- copy only fed agreement usage previews, which now follow the billing
-- setting too, so the two can't disagree. Billing's value is kept as is:
-- it's the one clients were actually billed by.
ALTER TABLE wf_timesheet_settings DROP COLUMN bill_approved_only;
