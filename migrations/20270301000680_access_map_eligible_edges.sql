-- Entra ID's PIM-eligible role assignments in the access map (sc-422,
-- ADR-161): an identity that can activate a role, but doesn't hold it now,
-- reaches the role through an edge marked eligible. Imported edges only;
-- an edge a person adds is never eligible.
ALTER TABLE grc_access_edges ADD COLUMN eligible boolean NOT NULL DEFAULT false;
