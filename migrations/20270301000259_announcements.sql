-- Announcements (ADR-135): notifications staff send by hand to other staff
-- (everyone, teams, role holders, people) and to client contacts in the
-- portal (every client in the sender's scope, or chosen clients).
--
-- Staff receive them as ordinary notifications (the bell, and email by
-- their preferences); portal accounts receive them as portal notifications
-- with a banner until read, dismissed or expired. Recipients are resolved
-- when it's sent.

CREATE TABLE announcements (
    id                 uuid PRIMARY KEY,
    title              text NOT NULL CHECK (length(btrim(title)) BETWEEN 1 AND 200),
    -- Markdown.
    body               text NOT NULL DEFAULT '' CHECK (length(body) <= 20000),
    -- A path in the app, or an https address.
    link               text CHECK (link IS NULL OR (length(link) <= 2000 AND link ~ '^(/|https://)')),
    severity           text NOT NULL DEFAULT 'info' CHECK (severity IN ('info', 'warning', 'critical')),
    -- Also emailed.
    email              boolean NOT NULL DEFAULT false,
    -- Who the sender chose, as they chose it (for the sent history).
    audience           jsonb NOT NULL DEFAULT '{}'::jsonb,
    -- The client organizations whose contacts it reached: row-level
    -- security follows them (staff-only announcements have none).
    client_org_ids     uuid[] NOT NULL DEFAULT '{}',
    staff_recipients   integer NOT NULL DEFAULT 0,
    client_recipients  integer NOT NULL DEFAULT 0,
    -- Counted when read, so they survive the retention sweep.
    staff_reads        integer NOT NULL DEFAULT 0,
    client_reads       integer NOT NULL DEFAULT 0,
    -- When the portal banner stops showing.
    expires_at         timestamptz,
    sent_by            uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at         timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE announcements ENABLE ROW LEVEL SECURITY;
CREATE POLICY announcements_all ON announcements FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR client_org_ids <@ (SELECT huxley_scope_ids())::uuid[])
    WITH CHECK ((SELECT huxley_scope_all()) OR client_org_ids <@ (SELECT huxley_scope_ids())::uuid[]);

-- Staff copies are notifications.
ALTER TABLE notifications
    ADD COLUMN announcement_id uuid REFERENCES announcements (id) ON DELETE CASCADE;
CREATE INDEX notifications_announcement ON notifications (announcement_id)
    WHERE announcement_id IS NOT NULL;

-- Portal copies: one per portal account reached.
CREATE TABLE portal_announcements (
    announcement_id  uuid NOT NULL REFERENCES announcements (id) ON DELETE CASCADE,
    account_id       uuid NOT NULL REFERENCES portal_accounts (id) ON DELETE CASCADE,
    -- The account's company when it was sent (row-level security).
    org_id           uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    read_at          timestamptz,
    email_status     notification_email_status NOT NULL DEFAULT 'skipped',
    email_attempts   integer NOT NULL DEFAULT 0,
    email_next_at    timestamptz,
    email_error      text,
    PRIMARY KEY (announcement_id, account_id)
);
CREATE INDEX portal_announcements_account ON portal_announcements (account_id, announcement_id DESC);
CREATE INDEX portal_announcements_org ON portal_announcements (org_id);
CREATE INDEX portal_announcements_email_queue ON portal_announcements (email_next_at)
    WHERE email_status = 'pending';

ALTER TABLE portal_announcements ENABLE ROW LEVEL SECURITY;
CREATE POLICY portal_announcements_all ON portal_announcements FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- Read counts. A definer: the reader's scope may not cover the
-- announcement's other recipients.
CREATE FUNCTION huxley_announcement_read() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    IF TG_TABLE_NAME = 'notifications' THEN
        UPDATE announcements SET staff_reads = staff_reads + 1 WHERE id = NEW.announcement_id;
    ELSE
        UPDATE announcements SET client_reads = client_reads + 1 WHERE id = NEW.announcement_id;
    END IF;
    RETURN NULL;
END
$$;

CREATE TRIGGER notifications_announcement_read
    AFTER UPDATE OF read_at ON notifications
    FOR EACH ROW WHEN (NEW.announcement_id IS NOT NULL AND OLD.read_at IS NULL AND NEW.read_at IS NOT NULL)
    EXECUTE FUNCTION huxley_announcement_read();

CREATE TRIGGER portal_announcements_read
    AFTER UPDATE OF read_at ON portal_announcements
    FOR EACH ROW WHEN (OLD.read_at IS NULL AND NEW.read_at IS NOT NULL)
    EXECUTE FUNCTION huxley_announcement_read();
