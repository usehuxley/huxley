-- Themes (sc-186, docs/theming.md): the portal's accent colour setting
-- becomes part of the portal theme. Each organization that set
-- branding.accent_color gets a branding.portal_theme with that accent in
-- light and dark mode (as the old setting applied it to both), keeping its
-- lock. The theme is stored like other settings: a JSON string, here the
-- theme document's text.
INSERT INTO org_settings (org_id, key, value, locked, updated_by, updated_at)
SELECT org_id,
       'branding.portal_theme',
       to_jsonb(jsonb_build_object(
           'light', jsonb_build_object('accent', value #>> '{}'),
           'dark', jsonb_build_object('accent', value #>> '{}')
       )::text),
       locked,
       updated_by,
       updated_at
  FROM org_settings
 WHERE key = 'branding.accent_color'
   AND jsonb_typeof(value) = 'string'
ON CONFLICT (org_id, key) DO NOTHING;

DELETE FROM org_settings WHERE key = 'branding.accent_color';
