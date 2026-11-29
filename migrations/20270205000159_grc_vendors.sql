-- Vendor risk (design doc §8.18, ADR-106): an organization's third
-- parties (the MSP's own suppliers, or a client's), how critical each is
-- and what data it handles, its documents (SOC 2 reports, insurance
-- certificates, DPAs, completed security questionnaires) with their expiry,
-- and the risks that concern it.

CREATE TABLE grc_vendors (
    id                    uuid PRIMARY KEY,
    org_id                uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    name                  text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    website               text CHECK (length(website) <= 500),
    -- What they provide.
    service               text CHECK (length(service) <= 500),
    criticality           text NOT NULL DEFAULT 'medium' CHECK (criticality IN ('low', 'medium', 'high', 'critical')),
    data_handled          text CHECK (length(data_handled) <= 2000),
    owner_id              uuid REFERENCES users (id) ON DELETE SET NULL,
    status                text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'offboarded')),
    review_interval_days  integer NOT NULL DEFAULT 365 CHECK (review_interval_days BETWEEN 30 AND 1095),
    next_review_on        date NOT NULL DEFAULT (current_date + 365),
    review_notified_for   date,
    notes                 text CHECK (length(notes) <= 10000),
    created_by            uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at            timestamptz NOT NULL DEFAULT now(),
    updated_at            timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX grc_vendors_org ON grc_vendors (org_id, status);

CREATE TABLE grc_vendor_documents (
    id                  uuid PRIMARY KEY,
    vendor_id           uuid NOT NULL REFERENCES grc_vendors (id) ON DELETE CASCADE,
    org_id              uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    kind                text NOT NULL DEFAULT 'other'
                          CHECK (kind IN ('soc2_report', 'iso_certificate', 'insurance_certificate', 'dpa', 'pen_test', 'questionnaire', 'other')),
    title               text NOT NULL CHECK (length(btrim(title)) BETWEEN 1 AND 300),
    storage_key         text NOT NULL,
    file_name           text CHECK (length(file_name) <= 255),
    content_type        text CHECK (length(content_type) <= 100),
    size_bytes          bigint,
    valid_until         date,
    expiry_notified_at  timestamptz,
    uploaded_by         uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at          timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX grc_vendor_documents_vendor ON grc_vendor_documents (vendor_id, created_at DESC);

ALTER TABLE grc_risks ADD COLUMN vendor_id uuid REFERENCES grc_vendors (id) ON DELETE SET NULL;

ALTER TABLE grc_vendors ENABLE ROW LEVEL SECURITY;
ALTER TABLE grc_vendor_documents ENABLE ROW LEVEL SECURITY;
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['grc_vendors', 'grc_vendor_documents'] LOOP
        EXECUTE format(
            'CREATE POLICY %I ON %I FOR ALL TO huxley_app
               USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
               WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))',
            t || '_all', t);
    END LOOP;
END $$;

ALTER TABLE file_scans DROP CONSTRAINT file_scans_source_check;
ALTER TABLE file_scans ADD CONSTRAINT file_scans_source_check
    CHECK (source IN ('attachment', 'receipt', 'evidence', 'evidence_request', 'vendor_document'));
