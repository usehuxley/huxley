# ADR-102: Assessments start from the controls' suggestions and freeze when completed; findings are the POA&M

- **Status:** Accepted (implementer's design)
- **Date:** 2026-11-29

## Context

A program's requirement status is derived live from its controls (ADR-097). Audits and self-assessments need a point-in-time judgment instead: an assessor may disagree with what the controls say, and the result must not change afterwards. What wasn't met has to be tracked to closure, as a plan of action and milestones (POA&M).

## Decision

- **An assessment** belongs to a program and one of its framework versions (which then can't be deleted). Starting it creates a result row for each assessable requirement, with the program's derived status as a *suggestion* (met, partial → partially met, not met or gap → not met, not applicable). Assessors set results and notes. Completing needs every requirement answered (optionally taking the suggestions), then freezes the counts and score (met plus half of partially met, over what applies). No changes after that.
- **Findings** belong to a program, optionally to an assessment, a requirement and a control. Each has a severity, status, owner, due date, milestones, an optional ticket, and a resolution (needed to resolve it). Completing an assessment can raise one per requirement not met (high) or partially met (moderate). Events: `assessment.completed`, `finding.created`, `finding.resolved`.
- **A finding can raise a risk** (source `finding`), linked both ways, on the default matrix at its middle levels until it's assessed.
- **The POA&M** is the program's findings, exported as CSV (open only by default).

## Consequences

- Assessments are comparable over time, since each keeps its frozen score.
- Questionnaires and auditor access (next) read the same program, controls and evidence.
