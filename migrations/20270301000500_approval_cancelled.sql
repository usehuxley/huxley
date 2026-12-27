-- sc-364: an approval withdrawn before anyone decided (what it asked about
-- was recalled or cancelled) is cancelled, not expired.
ALTER TYPE approval_status ADD VALUE IF NOT EXISTS 'cancelled';
