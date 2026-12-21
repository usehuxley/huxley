-- Renames a dataset table's column, keeping its values (sc-200). The
-- definition (datasets.columns) is changed by the caller in the same
-- transaction, then huxley_dataset_apply brings the rest of the table in
-- line. Definer rights, like huxley_dataset_apply: the tables belong to the
-- migration role.
CREATE FUNCTION huxley_dataset_rename_column(dataset_id uuid, old_name text, new_name text) RETURNS void
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
DECLARE
    tbl text := 'ds_' || replace(dataset_id::text, '-', '');
BEGIN
    -- Definer rights skip row security: check the caller's scope here.
    PERFORM 1 FROM datasets WHERE id = dataset_id AND huxley_org_in_scope(org_id);
    IF NOT FOUND THEN
        RAISE EXCEPTION 'no dataset %', dataset_id;
    END IF;
    IF old_name IS NULL OR old_name !~ '^[a-z][a-z0-9_]{0,62}$' THEN
        RAISE EXCEPTION 'invalid column name %', old_name;
    END IF;
    IF new_name IS NULL OR new_name !~ '^[a-z][a-z0-9_]{0,62}$' THEN
        RAISE EXCEPTION 'invalid column name %', new_name;
    END IF;
    PERFORM 1 FROM pg_attribute a
     WHERE a.attrelid = ('datasets.' || tbl)::regclass AND a.attname = old_name
       AND a.attnum > 0 AND NOT a.attisdropped;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'no column % to rename', old_name;
    END IF;
    EXECUTE format('ALTER TABLE datasets.%I RENAME COLUMN %I TO %I', tbl, old_name, new_name);
END
$$;

REVOKE EXECUTE ON FUNCTION huxley_dataset_rename_column(uuid, text, text) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION huxley_dataset_rename_column(uuid, text, text) TO huxley_app;
