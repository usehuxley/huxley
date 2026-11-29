-- Risk management (design doc §8.18, ADR-101): a risk register per
-- organization, scored on a configurable likelihood × impact matrix
-- before and after treatment, and client risk acceptance.

-- Matrices are instance-wide: their levels, the bands scores fall in, and
-- the appetite above which a risk needs treatment.
CREATE TABLE grc_risk_matrices (
    id          uuid PRIMARY KEY,
    name        text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 100),
    -- [{ "value": 1, "label": "Rare", "description": "…" }, …], ascending.
    likelihood  jsonb NOT NULL,
    impact      jsonb NOT NULL,
    -- [{ "min": 1, "max": 4, "label": "Low", "tone": "success" }, …]
    bands       jsonb NOT NULL,
    -- Risks scoring above this need treatment.
    appetite    integer NOT NULL CHECK (appetite >= 0),
    is_default  boolean NOT NULL DEFAULT false,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX grc_risk_matrices_default ON grc_risk_matrices ((true)) WHERE is_default;

INSERT INTO grc_risk_matrices (id, name, likelihood, impact, bands, appetite, is_default) VALUES (
    '01970000-0000-7000-8000-00000000a001', '5 × 5',
    '[{"value":1,"label":"Rare"},{"value":2,"label":"Unlikely"},{"value":3,"label":"Possible"},{"value":4,"label":"Likely"},{"value":5,"label":"Almost certain"}]',
    '[{"value":1,"label":"Insignificant"},{"value":2,"label":"Minor"},{"value":3,"label":"Moderate"},{"value":4,"label":"Major"},{"value":5,"label":"Severe"}]',
    '[{"min":1,"max":4,"label":"Low","tone":"success"},{"min":5,"max":9,"label":"Medium","tone":"warning"},{"min":10,"max":16,"label":"High","tone":"danger"},{"min":17,"max":25,"label":"Critical","tone":"danger"}]',
    9, true
), (
    '01970000-0000-7000-8000-00000000a002', '3 × 3',
    '[{"value":1,"label":"Unlikely"},{"value":2,"label":"Possible"},{"value":3,"label":"Likely"}]',
    '[{"value":1,"label":"Low"},{"value":2,"label":"Medium"},{"value":3,"label":"High"}]',
    '[{"min":1,"max":2,"label":"Low","tone":"success"},{"min":3,"max":4,"label":"Medium","tone":"warning"},{"min":6,"max":9,"label":"High","tone":"danger"}]',
    4, false
);

CREATE TABLE grc_risks (
    id                    uuid PRIMARY KEY,
    org_id                uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    program_id            uuid REFERENCES grc_programs (id) ON DELETE SET NULL,
    matrix_id             uuid NOT NULL REFERENCES grc_risk_matrices (id),
    title                 text NOT NULL CHECK (length(btrim(title)) BETWEEN 1 AND 300),
    description           text CHECK (length(description) <= 10000),
    category              text CHECK (length(category) <= 100),
    owner_id              uuid REFERENCES users (id) ON DELETE SET NULL,
    inherent_likelihood   smallint NOT NULL CHECK (inherent_likelihood >= 1),
    inherent_impact       smallint NOT NULL CHECK (inherent_impact >= 1),
    residual_likelihood   smallint CHECK (residual_likelihood >= 1),
    residual_impact       smallint CHECK (residual_impact >= 1),
    treatment             text CHECK (treatment IN ('mitigate', 'transfer', 'avoid', 'accept')),
    treatment_plan        text CHECK (length(treatment_plan) <= 10000),
    -- Who it's transferred to (an insurer and policy, a vendor).
    transferred_to        text CHECK (length(transferred_to) <= 300),
    status                text NOT NULL DEFAULT 'identified'
                            CHECK (status IN ('identified', 'treating', 'accepted', 'closed')),
    -- An optional estimate of the yearly loss, low to high.
    annual_loss_low       numeric(18,2) CHECK (annual_loss_low >= 0),
    annual_loss_high      numeric(18,2) CHECK (annual_loss_high >= 0),
    currency              text NOT NULL DEFAULT 'USD' CHECK (currency ~ '^[A-Z]{3}$'),
    review_interval_days  integer NOT NULL DEFAULT 90 CHECK (review_interval_days BETWEEN 7 AND 1095),
    next_review_on        date NOT NULL DEFAULT (current_date + 90),
    review_notified_for   date,
    -- Where it came from.
    source                text NOT NULL DEFAULT 'manual'
                            CHECK (source IN ('manual', 'finding', 'control_test', 'recommendation', 'incident')),
    source_ref            uuid,
    version               integer NOT NULL DEFAULT 1,
    created_by            uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at            timestamptz NOT NULL DEFAULT now(),
    updated_at            timestamptz NOT NULL DEFAULT now(),
    CHECK ((residual_likelihood IS NULL) = (residual_impact IS NULL))
);
CREATE INDEX grc_risks_org ON grc_risks (org_id, status);
CREATE INDEX grc_risks_review ON grc_risks (next_review_on) WHERE status <> 'closed';

CREATE TABLE grc_risk_controls (
    risk_id     uuid NOT NULL REFERENCES grc_risks (id) ON DELETE CASCADE,
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    control_id  uuid NOT NULL REFERENCES grc_controls (id) ON DELETE CASCADE,
    PRIMARY KEY (risk_id, control_id)
);
CREATE TABLE grc_risk_assets (
    risk_id   uuid NOT NULL REFERENCES grc_risks (id) ON DELETE CASCADE,
    org_id    uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    asset_id  uuid NOT NULL REFERENCES assets (id) ON DELETE CASCADE,
    PRIMARY KEY (risk_id, asset_id)
);

-- A client accepting a risk: asked of a named contact, answered in the
-- portal, and lapsing on a date for review.
CREATE TABLE grc_risk_acceptances (
    id                  uuid PRIMARY KEY,
    risk_id             uuid NOT NULL REFERENCES grc_risks (id) ON DELETE CASCADE,
    org_id              uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    contact_id          uuid NOT NULL REFERENCES crm_contacts (id) ON DELETE CASCADE,
    -- The risk in business terms, as the contact reads and accepts it.
    statement           text NOT NULL CHECK (length(btrim(statement)) BETWEEN 1 AND 4000),
    expires_on          date NOT NULL,
    status              text NOT NULL DEFAULT 'requested'
                          CHECK (status IN ('requested', 'accepted', 'declined', 'withdrawn', 'expired')),
    requested_by        uuid REFERENCES users (id) ON DELETE SET NULL,
    requested_at        timestamptz NOT NULL DEFAULT now(),
    signer_name         text CHECK (length(signer_name) <= 200),
    reason              text CHECK (length(reason) <= 2000),
    account_id          uuid,
    ip                  text,
    decided_at          timestamptz,
    expiry_notified_at  timestamptz
);
CREATE INDEX grc_risk_acceptances_risk ON grc_risk_acceptances (risk_id, requested_at DESC);
CREATE UNIQUE INDEX grc_risk_acceptances_open ON grc_risk_acceptances (risk_id) WHERE status = 'requested';

ALTER TABLE grc_risks ENABLE ROW LEVEL SECURITY;
ALTER TABLE grc_risk_controls ENABLE ROW LEVEL SECURITY;
ALTER TABLE grc_risk_assets ENABLE ROW LEVEL SECURITY;
ALTER TABLE grc_risk_acceptances ENABLE ROW LEVEL SECURITY;
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['grc_risks', 'grc_risk_controls', 'grc_risk_assets', 'grc_risk_acceptances'] LOOP
        EXECUTE format(
            'CREATE POLICY %I ON %I FOR ALL TO huxley_app
               USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
               WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))',
            t || '_all', t);
    END LOOP;
END $$;

-- Technicians keep the register; read-only users see it (grc:read).
UPDATE roles SET permissions = permissions || '{risk:manage}'
 WHERE key = 'technician' AND is_system;
