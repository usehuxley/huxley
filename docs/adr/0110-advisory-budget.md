# ADR-110: Budgets are computed from agreements, the plan, the lifecycle forecast and hand-kept lines, never stored

- **Status:** Accepted (implementer's design)
- **Date:** 2026-11-29

## Context

A vCIO builds each client a multi-year technology budget from what they already pay (agreements), what's planned (the roadmap), and what will wear out (the asset lifecycle). It's shown with scenarios and compared with what has actually been spent (design doc §8.17).

## Decision

- **Lifecycle rules** (`adv_lifecycle_rules`), one per asset type and instance-wide (`advisory:manage`): replace after N years, and/or at warranty end, priced from a catalog product or a set cost. An asset is due at the earlier of its age date and its warranty end. Common hardware types are seeded.
- **The forecast** lists a client's active, maintenance and in-stock assets due within the window. **Drafting replacements** makes one recommendation per asset type and due quarter (source `asset`, category *Hardware replacement*, high priority when overdue). A draft isn't made again while an open one with the same title exists.
- **The budget is computed, not stored**, by quarter for one to five years:
  - Agreements give the monthly equivalent of their lines times three, in each quarter they're active.
  - Non-draft recommendations give their one-time cost in their quarter (or their initiative's start), plus three months of recurring cost each quarter from then on.
  - Replacements due are summed per asset type, until replacement recommendations are on the plan, so they aren't counted twice.
  - Hand-kept lines (`adv_budget_items`) are added the same way.
- **Scenarios:** *minimum* is agreements, approved and done recommendations, replacements, and lines not marked recommended-only. *Recommended* adds proposed and deferred recommendations.
- **Actuals:** invoiced (approved and sent invoices' lines, by issue quarter), and committed by accepted quotes (one-time in the acceptance quarter, recurring from then on).
- **Export:** CSV with formula-like cells escaped.

## Consequences

- The budget can't drift from the plan, agreements or asset list. Changing any of them changes it at once.
- Currency follows the client's agreements and isn't converted. Mixed currencies aren't supported.
