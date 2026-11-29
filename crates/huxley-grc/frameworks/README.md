# Built-in frameworks

Only frameworks whose text may be redistributed ship here (design doc §8.18, ADR-096).

| File | What | Source | SHA-256 of the source file |
|---|---|---|---|
| `nist-csf-2.0.oscal.json.gz` | NIST Cybersecurity Framework 2.0 | [usnistgov/oscal-content](https://github.com/usnistgov/oscal-content) `nist.gov/CSF/v2.0/json/NIST_CSF_v2.0_catalog.json` | `0ac12904a4bcd877ec91be8e7ddc27278c88b0088c7db77d60ee24918e2563e2` |
| `nist-sp800-53-r5.oscal.json.gz` | NIST SP 800-53 Rev. 5.2.0 | `nist.gov/SP800-53/rev5/json/NIST_SP-800-53_rev5_catalog.json` | `64ca6b4161de51ab6af098a7d101d326f14c95e1abf721396cd8a049e8115eeb` |
| `nist-sp800-53-r5.baselines.json` | The SP 800-53B Low, Moderate and High baselines, as control ids | The `…_LOW/MODERATE/HIGH-baseline-resolved-profile_catalog.json` files beside it | `1399db7a…`, `4d254976…`, `a408708d…` |
| `nist-sp800-171-r3.oscal.json.gz` | NIST SP 800-171 Rev. 3 | `nist.gov/SP800-171/rev3/json/NIST_SP800-171_rev3_catalog.json` | `fd68bad4c1fee98dd1b2511884b585fb1f14265d4c5693d0492a25dd66e73dde` |
| `hipaa-security-2013.json` | HIPAA Security Rule (45 CFR Part 164, Subpart C) | Written for Huxley: the standards and implementation specifications, with short summaries of each | — |

NIST publications are U.S. government works, not subject to copyright in the United States.

To update a NIST file: download the new catalog, `gzip -9n` it into place, update the table, and run `cargo test -p huxley-grc` (the counts in `builtin.rs` tests check the content is what NIST publishes). A new version of a framework installs beside the old one.
