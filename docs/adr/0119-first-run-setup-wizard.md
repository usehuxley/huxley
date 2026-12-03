# ADR-119: A first-run setup wizard for the first owner

- **Status:** Accepted (owner's decision)
- **Date:** 2026-12-02

## Context

`huxley admin bootstrap` creates the root organization and the first user with a generated password, and turns modules on from a preset. The new owner then had to find their profile to change the password, Settings to rename the company or change modules, and Packs to install anything. Nothing made them replace the generated password, which had been printed to a terminal and often pasted into chat or tickets.

## Decision

- **A wizard at `/setup`** for the first owner, with five steps:
  1. their name and a new password (the account step), which must differ from the one they were given;
  2. the company (root organization) name;
  3. modules: exactly the ones ticked, plus what they need;
  4. built-in packs;
  5. packs from configured registries (with none, how to add one).
- **The wizard has to come first.** Until setup is complete, a root owner's every page in the staff app redirects to the wizard (`setupRequired` in `/api/v1/auth/me`). Other users are unaffected. The later steps open only after the account step.
- **State lives in one `instance_setup` row:** when the account step was done, and when setup was completed and by whom. A migration marks existing instances complete.
- **The API for its own steps:** `POST /api/v1/setup/account`, `PUT /api/v1/setup/modules` (exact set, dependencies added, dependents turned off first) and `POST /api/v1/setup/complete`, for root owners while setup is open. The other steps use the ordinary org and pack APIs, so pack installs get the same review checks and the same audit records.
- **`bootstrap --skip-setup`** marks setup complete for automated installs and tests. `--org-name` and `--name` become optional, since the wizard asks for them.

## Consequences

- A new instance's generated password is replaced before the instance is used.
- The wizard keeps the bootstrap preset's modules, so scripted installs choosing a preset still work, and the owner sees what it chose.
- Tests bootstrap with `--skip-setup`, except the wizard's own e2e, which runs first on a fresh instance and sets the password the rest of the suite uses.
