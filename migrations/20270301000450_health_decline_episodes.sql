-- The day's score was a decline (10 points or more under the week before).
-- `client.health_declining` is raised when a decline starts, not again each
-- day it lasts.
ALTER TABLE cx_health ADD COLUMN declining boolean NOT NULL DEFAULT false;
