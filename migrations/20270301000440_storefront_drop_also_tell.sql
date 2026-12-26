-- sc-333: the storefront's "Also tell" team setting is gone. Who hears
-- about storefront requests is the Storefront pack's workflow
-- (notify-storefront-request), which can also tell the recipients in the
-- `storefront_also_tell` variable.
ALTER TABLE storefront_settings DROP COLUMN notify_team_id;
