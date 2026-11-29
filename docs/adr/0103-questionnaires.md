# ADR-103: Questionnaire answers are suggested from controls by shared words, and always confirmed by a person

- **Status:** Accepted (implementer's design)
- **Date:** 2026-11-29

## Context

MSPs answer cyber-insurance applications and customer security questionnaires for their clients, again and again, from what they already know about the client's controls (design doc §8.18). The answers go to third parties who rely on them, so a wrong "yes" is costly.

## Decision

- **A questionnaire** belongs to an organization and optionally a program, with ordered questions (typed, or a CSV with `question` and `section` columns), a requester and a due date. It's a draft until marked submitted; then it's frozen.
- **Suggestions come from controls, without AI for now.** Each unanswered question is matched to up to three active controls by the meaningful words it shares with their name, description and category (a control's ref in the question always matches), unless controls are linked to it already. The suggestion says how those controls stand in the program (yes / partly / not yet, each control's status) and cites their current evidence.
- **A person always answers.** A suggestion is shown beside the question; it becomes the answer only when someone takes it or writes their own.
- CSV export of questions, answers and controls. Every change is audited.

## Consequences

- No third-party calls or model costs, and suggestions are explainable: they name the controls and evidence they rest on.
- AI-drafted answers with citations (design doc §8.8) can be added as a workflow step that writes suggestions, using the same fields.
