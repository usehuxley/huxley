-- Advisory reads a client's vCIO, vCISO and account manager from its
-- account team (sc-146), instead of keeping its own single slots on the
-- profile. Each slot's person joins the team in the role of that name
-- (matched case-insensitively, so a role kept under another capitalisation
-- is used rather than duplicated), and the slots go.

-- The roles advisory reads, added at the end of the list where missing.
INSERT INTO crm_team_roles (id, name, position)
SELECT gen_random_uuid(), n.name,
       (SELECT coalesce(max(position), 0) FROM crm_team_roles) + n.ord
FROM (VALUES ('Account Manager', 1), ('vCIO', 2), ('vCISO', 3)) AS n (name, ord)
WHERE NOT EXISTS (
    SELECT 1 FROM crm_team_roles r
    WHERE lower(btrim(r.name)) = lower(n.name) AND r.archived_at IS NULL
);

-- The slots' people, onto the team in those roles. They take the profile's
-- last-saved time, so they come before anyone added since sc-126 and stay
-- the first (primary) holder of their role.
INSERT INTO crm_account_team (id, org_id, user_id, role_id, created_at)
SELECT gen_random_uuid(), s.org_id, s.user_id, r.id, s.at
FROM (
    SELECT org_id, account_manager_id AS user_id, 'account manager' AS role, updated_at AS at FROM adv_profiles
    UNION ALL SELECT org_id, vcio_id, 'vcio', updated_at FROM adv_profiles
    UNION ALL SELECT org_id, vciso_id, 'vciso', updated_at FROM adv_profiles
) s
JOIN crm_team_roles r ON lower(btrim(r.name)) = s.role AND r.archived_at IS NULL
WHERE s.user_id IS NOT NULL
ON CONFLICT ON CONSTRAINT crm_account_team_one DO NOTHING;

DROP INDEX adv_profiles_advisors;
ALTER TABLE adv_profiles DROP COLUMN vcio_id, DROP COLUMN vciso_id, DROP COLUMN account_manager_id;
