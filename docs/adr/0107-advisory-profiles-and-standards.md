# ADR-107: Client profiles and tiers per client, and an instance-wide standards library kept by key

- **Status:** Accepted (implementer's design)
- **Date:** 2026-11-29

## Context

vCIO and vCISO work starts with knowing each client (goals, stakeholders, who advises them, what service tier they're on) and a library of the MSP's best practices to review them against (design doc §8.17). Most MSPs start from a common library and change it over time, so a shipped library has to survive being edited.

## Decision

- **Tiers** (`adv_tiers`) are instance-wide, kept with `advisory:manage`. Later slices hang review cadence and templates on them.
- **Profiles** (`adv_profiles`): one per client company (`organizations.kind = 'client'`), created on first save: tier, goals, priorities and notes. The vCIO, vCISO and account manager were single slots here at first; since sc-146 they are the people holding those roles on the client's CRM account team (sc-126), first added first, so there is one source of truth. **Stakeholders** (`adv_stakeholders`) are CRM contacts of that company, each in a role (decision maker, finance, technical, champion, other).
- **Standards** (`adv_standards`) are instance-wide, with a stable **key**. Each has a category, question, why, how to check, remedy, priority, review interval, and optional tiers (empty means every client). Retiring one sets `active = false`. Tier scoping covers "scoped to client types or tiers". Scoping by organization subtree is left until an MSP asks for it.
- **Packs carry standards** as `standards/<key>.json` (`{"standards": [...]}`, without tiers). Installing adds new keys and updates the pack's own standards, except those edited on the instance (`edited`). A key made by hand or by another pack is left alone. The built-in **MSP standards library** pack (`huxley/advisory-standards`) ships 34 standards.
- Permissions: `advisory:read` and `advisory:advise` at organizations, `advisory:manage` on the instance. Technicians and sales get read and advise, and read-only users get read.

## Consequences

- An upgraded library improves the standards nobody has touched and leaves the MSP's own wording alone.
- A standard's key is what checks and packs refer to, so it can't be changed once made.
