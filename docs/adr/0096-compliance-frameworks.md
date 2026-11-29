# ADR-096: Compliance frameworks are imported, immutable catalogs; one control set maps across them

- **Status:** Accepted (implementer's design)
- **Date:** 2026-11-29

## Context

Phase 14 adds the `grc` module (design doc §8.18). It has to track compliance against frameworks like NIST CSF, SP 800-53 and HIPAA, for clients and for the MSP itself. Frameworks are published by others, are revised (CSF 1.1 to 2.0, 800-171 Rev. 2 to Rev. 3), and are often copyrighted. Programs, evidence and assessments (later slices) all point at a framework's requirements, so those requirements have to stay put.

## Decision

- **A framework is versioned content, imported.** Huxley reads three formats into one shape (`huxley.framework/v1`, a requirement tree with profiles):
  - OSCAL catalogs (JSON), NIST's machine-readable format: groups and controls become requirements, statements are rendered with their item labels, parameters are shown the way NIST prints them (`[Assignment: …]`, `[Selection: …]`), and withdrawn controls are left out.
  - Huxley's own JSON.
  - CSV, with `ref`, `title`, `statement`, `guidance`, `kind`, `parent` and `assessable` columns, and the identity given with the import.
- **Versions don't change once imported.** Importing the exact same version again is a no-op (compared by a digest of its requirements and profiles); the same version with other text is refused. A new version sits beside the old one and becomes current, and control mappings carry over to requirements with the same ref.
- **Headings aren't requirements.** Each requirement is assessable or a heading (OSCAL groups, and controls classed `function`, `category` or `family`). Only assessable ones can be mapped and, later, assessed.
- **Profiles** are named selections of a version's requirements (the SP 800-53B baselines).
- **Built in only where the text may be redistributed.** NIST CSF 2.0, SP 800-53 Rev. 5 (with the Low, Moderate and High baselines), SP 800-171 Rev. 3, and the HIPAA Security Rule ship inside the binary. NIST's are NIST's own OSCAL files, gzipped and read by the same importer as uploads; HIPAA is Huxley's summary of the regulation's standards and implementation specifications. ISO/IEC 27001, SOC 2, PCI DSS and CIS Controls aren't shipped: MSPs import their licensed copies (design doc §18.2).
- **Packs can carry frameworks** (`frameworks/<key>.json`). Installing imports the version for the whole instance.
- **The control set is instance-wide.** A control (`IAM-01 MFA for all users`) maps to any number of requirements in any frameworks, so implementing it once counts wherever it maps. Controls have an optimistic-concurrency version.
- **Permissions:** `grc:read` (at an organization) to see frameworks and controls; `grc:manage` (instance) to import frameworks and keep the control set. `grc:assess` is registered now for the program slices.

## Consequences

- Programs can point at requirement ids safely, since a version never changes underneath them.
- CMMC 2.0 Level 2 assesses against SP 800-171 Rev. 2, which NIST doesn't publish in OSCAL; it waits for a redistributable machine-readable source, or can be imported from the MSP's own copy as CSV.
- Crosswalks between frameworks (NIST OLIR) aren't imported yet: mappings go through controls.
- The binary grows by about 0.9 MB of gzipped catalogs.
