-- A cancelled run walking its `on_cancel` and `finally` steps (ADR-125).
-- `cancel_requested` goes back to false meanwhile, so those steps run; a
-- second cancel sets it again and ends the run at once.
ALTER TABLE runs ADD COLUMN cancelling boolean NOT NULL DEFAULT false;
