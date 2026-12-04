-- When a workflow last called through a connection (recorded at most once a
-- minute per connection), for the integrations list's "Last used".
ALTER TABLE connections ADD COLUMN last_used_at timestamptz;
