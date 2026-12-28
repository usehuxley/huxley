-- A public form link may also be a marketing sign-up (sc-337): it names a
-- sign-up form and which of the form's fields are the address and names.
-- The public page shows that form's consent text by a box to tick; ticked,
-- the answers become a sign-up on it (double opt-in and the record of
-- consent as on the sign-up form's own page), and the form's workflows
-- start as usual.

ALTER TABLE form_links
    ADD COLUMN signup_form_id uuid REFERENCES marketing_signup_forms (id) ON DELETE SET NULL,
    -- { email, firstName?, lastName?, company? }: field names of the form.
    ADD COLUMN signup_fields  jsonb,
    ADD CONSTRAINT form_links_signup_fields
        CHECK (signup_form_id IS NULL OR jsonb_typeof(signup_fields -> 'email') = 'string');
