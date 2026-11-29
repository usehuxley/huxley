# ADR-100: Evidence asked of clients becomes evidence only once staff accept it

- **Status:** Accepted (implementer's design)
- **Date:** 2026-11-29

## Context

Some compliance evidence only the client has (design doc §8.18). MSPs need to ask for it with a due date, receive it through the portal, and check it before relying on it: clients send the wrong month's report, or a screenshot that doesn't show what's needed. Evidence is append-only (ADR-099), so anything kept as evidence stays in the history.

## Decision

- **A request** names a control in a program, what's needed, instructions, optionally a contact (otherwise any of the company's approvers and admins) and a due date. It raises `evidence.requested`.
- **The client answers in the portal** with a file and/or a note. The file is stored and scanned (`file_scans` source `evidence_request`), but it's kept on the request, not as evidence. Answering again before review replaces the answer. `evidence.submitted` fires.
- **Staff review:** *accept* turns the answer into evidence (source `portal`, the same stored file, no copy), optionally valid until a date. *Return* needs a note and reopens the request (raising `evidence.requested` again). *Cancel* withdraws it.
- Contacts see only requests addressed to them or to nobody in particular, at their own company. Closed requests can't be answered.
- A quarantined request file is removed. If it was already accepted, that evidence becomes a note saying so (ADR-094, ADR-099).

## Consequences

- Rejected uploads never enter the evidence history.
- The same file object is shared between the request and the evidence, so accepting is cheap and the malware scan result carries over.
