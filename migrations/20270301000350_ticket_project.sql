-- A service ticket can be related to one project (sc-245): a support
-- ticket that comes in about a project that's under way. Not one of the
-- project's tasks (those are in prj_tasks): just a ticket that's about it.
-- The project must be the ticket's client's own: the foreign key takes the
-- ticket's organization along, so the database refuses another client's
-- project. Deleting the project clears the link (only the project column).

ALTER TABLE prj_projects
    ADD CONSTRAINT prj_projects_id_org UNIQUE (id, org_id);

ALTER TABLE sd_tickets
    ADD COLUMN project_id uuid,
    ADD CONSTRAINT sd_tickets_project_fk FOREIGN KEY (project_id, org_id)
        REFERENCES prj_projects (id, org_id) ON DELETE SET NULL (project_id);

CREATE INDEX sd_tickets_project ON sd_tickets (project_id, created_at DESC)
    WHERE project_id IS NOT NULL;
