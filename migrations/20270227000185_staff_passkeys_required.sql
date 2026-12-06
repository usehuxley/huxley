-- Local sign-ins require MFA, and staff use passkeys (ADR-124). Authenticator
-- apps are no longer a second factor for staff, so their secrets go. Recovery
-- codes only make sense next to a passkey, so users without one lose them
-- and set up a passkey at their next sign-in.
DROP TABLE user_totp;

DELETE FROM user_recovery_codes c
 WHERE NOT EXISTS (SELECT 1 FROM user_passkeys k WHERE k.user_id = c.user_id);
