-- PIM activation requirements and stale eligibility in the access map
-- (sc-429, ADR-161). `activation`: what activating an eligible edge needs
-- (approval, MFA or an authentication context, justification, ticketing,
-- the longest activation), from Entra ID's role management policies; null
-- when not read or not eligible. `stale`: an eligible edge kept from an
-- earlier sync because the eligibility read failed for now (a timeout or a
-- server error), until a sync reads it again.
ALTER TABLE grc_access_edges
    ADD COLUMN activation jsonb,
    ADD COLUMN stale boolean NOT NULL DEFAULT false;
