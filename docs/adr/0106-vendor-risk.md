# ADR-106: Vendor risk is kept per organization, apart from purchasing vendors

- **Status:** Accepted (implementer's design; amended by ADR-132: vendors are now assessments of a directory vendor)
- **Date:** 2026-11-29

## Context

Frameworks (SOC 2 CC9.2, ISO 27001 A.5.19–A.5.22, HIPAA business associates, CMMC supply chain) expect an organization to know its third parties, how much it depends on each, and to keep their assurance (SOC 2 reports, certificates) current (design doc §8.18). An MSP tracks this for itself and for each client. Huxley already has purchasing vendors (the inventory module), but those are only the MSP's own suppliers, with accounts and price lists.

## Decision

- **A vendor** (`grc_vendors`) belongs to one organization, the MSP or a client, with a criticality (low, medium, high, critical), what it provides, the data it handles, an owner, a status (active, offboarded) and a review interval with the next review date. It isn't linked to a purchasing vendor: a client's vendors aren't the MSP's suppliers, and the GRC module doesn't need the inventory module.
- **Documents** (`grc_vendor_documents`): a kind (SOC 2 report, ISO certificate, insurance certificate, DPA, pen test, completed security questionnaire, other), a stored file scanned like other uploads, and an optional valid-until date. A quarantined file removes the document.
- **Risks** may name a vendor of the same organization (`grc_risks.vendor_id`), and a vendor counts its open risks.
- `core.grc.vendor_reviews` announces each review due (`vendor.review_due`) and each document expiring (`vendor_document.expiring`) once. The Compliance reminders pack (1.3.0) runs it weekly, 30 days ahead.
- `grc:read` at the organization reads vendors, and `risk:manage` keeps them, as for risks.

## Consequences

- "Which critical vendors have an expired SOC 2 report" is one list, for the MSP and every client.
- Linking a vendor to a purchasing vendor, and sending vendors questionnaires to fill in, are left for later.
