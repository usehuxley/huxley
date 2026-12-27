-- sc-364: approvals withdrawn before 'cancelled' existed were marked
-- expired. Those whose time hadn't run out yet were withdrawn.
UPDATE approvals SET status = 'cancelled'
 WHERE status = 'expired' AND expires_at > now();
