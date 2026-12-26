-- Storefront follow-ups (ADR-147 addendum, sc-327):
--
-- - An optional approval step: a client user's request goes to the
--   company's approvers before it reaches sales, for requests worth at
--   least a threshold (or all of them).
-- - Clients can change or cancel a request until it's quoted.
-- - Item images are scanned like other uploads (ADR-094).

ALTER TABLE storefront_settings
    -- Client users' requests wait for a client approver first.
    ADD COLUMN approval boolean NOT NULL DEFAULT false,
    -- Only requests whose first-year estimate is at least this; none: all.
    ADD COLUMN approval_threshold numeric(18,4) CHECK (approval_threshold >= 0);

ALTER TABLE storefront_requests
    -- The estimate in the request's currency: one-time, and per month.
    ADD COLUMN amount numeric(18,4) NOT NULL DEFAULT 0,
    ADD COLUMN recurring numeric(18,4) NOT NULL DEFAULT 0,
    -- None: no approval was needed.
    ADD COLUMN approval_status text CHECK (approval_status IN ('pending', 'approved', 'rejected')),
    ADD COLUMN decided_by_contact_id uuid REFERENCES crm_contacts (id) ON DELETE SET NULL,
    ADD COLUMN decided_by_name text CHECK (length(decided_by_name) <= 200),
    ADD COLUMN decided_at timestamptz,
    ADD COLUMN decision_note text NOT NULL DEFAULT '' CHECK (length(decision_note) <= 2000),
    ADD COLUMN cancelled_at timestamptz,
    ADD COLUMN cancelled_by_name text CHECK (length(cancelled_by_name) <= 200),
    ADD COLUMN version integer NOT NULL DEFAULT 1,
    ADD COLUMN updated_at timestamptz NOT NULL DEFAULT now();

-- Requests made before kept their estimate on the opportunity only.
UPDATE storefront_requests r SET amount = o.amount, recurring = o.recurring
  FROM sales_opportunities o WHERE o.id = r.opportunity_id;

CREATE INDEX storefront_requests_pending ON storefront_requests (org_id)
    WHERE approval_status = 'pending' AND cancelled_at IS NULL;

ALTER TABLE file_scans DROP CONSTRAINT file_scans_source_check;
ALTER TABLE file_scans ADD CONSTRAINT file_scans_source_check
    CHECK (source IN ('attachment', 'receipt', 'evidence', 'evidence_request', 'vendor_document',
                      'sign_document', 'storefront_image'));
