# ADR-099: Compliance evidence is append-only; control tests are workflows that record results

- **Status:** Accepted (implementer's design)
- **Date:** 2026-11-29

## Context

Compliance programs (ADR-097) need evidence that each control is in place: documents, links, notes, and the results of automated checks (continuous control monitoring). Auditors rely on evidence not having been changed after it was collected. Automated checks need data from Microsoft 365, RMMs and other systems that Huxley reaches through integrations.

## Decision

- **Evidence belongs to a control in a program**, and is a note, a link, a file, or a test result. It's never edited. Newer evidence supersedes older, which stays as history. Every addition is audited and raises `evidence.added`.
- **Validity:** each piece can be valid until a date. Evidence counts as current when it's neither superseded nor past its date.
- **Files** go to object storage, are queued for the malware scan (`file_scans` source `evidence`, ADR-094), and are always served as downloads (`application/octet-stream`, attachment), so any file type can be kept. A quarantined file is removed, and its record becomes a note saying so.
- **Control tests are workflows** (engine first). A test record names the control, a validity period and optionally its workflow. The workflow runs on its own trigger and ends with `core.grc.record_test`. The result becomes test evidence, superseding the test's previous result. A pass is valid for the validity period; a failure raises `control.failed`. Paused tests refuse results.
- **Expiry reminders are a pack.** `core.grc.expiring_evidence` announces evidence expiring within N days, once per piece (`evidence.expiring`, with the program owner as a recipient). The built-in **Compliance reminders** pack runs it daily and notifies owners.

## Consequences

- Built-in checks for Microsoft 365, Entra ID and Intune can ship as workflow templates over the integrations, without module code.
- The evidence history is complete: nothing collected is lost, only superseded.
- Requirement status (ADR-097) stays based on implementation status. Failing tests and expired evidence are shown beside it, not folded into it.

## Amendment (2026-12-26): failed control tests

`control.failed` carries the program's name and owner and the control's reference. The **Compliance reminders** pack has a workflow, off until its trigger is turned on, that opens a ticket at the client and tells the program owner.
