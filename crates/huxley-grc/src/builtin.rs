//! Frameworks that ship with Huxley: only those whose text may be
//! redistributed (design doc §8.18). NIST's are the OSCAL catalogs NIST
//! publishes (github.com/usnistgov/oscal-content), embedded gzipped and
//! read by the same importer as uploads; see `frameworks/README.md` for
//! where each file came from.

use std::io::Read as _;

use serde::Serialize;
use utoipa::ToSchema;

use crate::format::{Flat, Framework};
use crate::{GrcError, GrcResult};

enum Source {
    Oscal(&'static [u8]),
    Huxley(&'static str),
}

struct Entry {
    info: BuiltIn,
    source: Source,
    /// Profiles as `(key, name, OSCAL control ids)`, from a JSON object of
    /// key → ids.
    profiles: Option<(&'static str, &'static [(&'static str, &'static str)])>,
}

/// A framework Huxley can install without an upload.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = BuiltInFrameworkInfo)]
pub struct BuiltIn {
    pub key: &'static str,
    pub name: &'static str,
    pub version: &'static str,
    pub publisher: &'static str,
    pub description: &'static str,
    pub url: &'static str,
    pub licence: &'static str,
}

const NIST_LICENCE: &str = "A U.S. government work, not subject to copyright in the United States.";

const ENTRIES: &[Entry] = &[
    Entry {
        info: BuiltIn {
            key: "nist-csf",
            name: "NIST Cybersecurity Framework",
            version: "2.0",
            publisher: "NIST",
            description: "Outcomes for managing cybersecurity risk, in six functions: Govern, Identify, Protect, Detect, Respond and Recover. A common choice for small and mid-sized organizations, and for a security program's target profile.",
            url: "https://www.nist.gov/cyberframework",
            licence: NIST_LICENCE,
        },
        source: Source::Oscal(include_bytes!("../frameworks/nist-csf-2.0.oscal.json.gz")),
        profiles: None,
    },
    Entry {
        info: BuiltIn {
            key: "nist-sp800-53",
            name: "NIST SP 800-53",
            version: "Rev. 5.2.0",
            publisher: "NIST",
            description: "Security and privacy controls for information systems and organizations, with the Low, Moderate and High baselines (SP 800-53B) as profiles.",
            url: "https://csrc.nist.gov/pubs/sp/800/53/r5/upd1/final",
            licence: NIST_LICENCE,
        },
        source: Source::Oscal(include_bytes!(
            "../frameworks/nist-sp800-53-r5.oscal.json.gz"
        )),
        profiles: Some((
            include_str!("../frameworks/nist-sp800-53-r5.baselines.json"),
            &[
                ("low", "Low baseline"),
                ("moderate", "Moderate baseline"),
                ("high", "High baseline"),
            ],
        )),
    },
    Entry {
        info: BuiltIn {
            key: "nist-sp800-171",
            name: "NIST SP 800-171",
            version: "Rev. 3",
            publisher: "NIST",
            description: "Protecting Controlled Unclassified Information (CUI) in nonfederal systems and organizations.",
            url: "https://csrc.nist.gov/pubs/sp/800/171/r3/final",
            licence: NIST_LICENCE,
        },
        source: Source::Oscal(include_bytes!(
            "../frameworks/nist-sp800-171-r3.oscal.json.gz"
        )),
        profiles: None,
    },
    Entry {
        info: BuiltIn {
            key: "hipaa-security",
            name: "HIPAA Security Rule",
            version: "2013",
            publisher: "U.S. Department of Health and Human Services",
            description: "Administrative, physical and technical safeguards for electronic protected health information (45 CFR Part 164, Subpart C), with required and addressable implementation specifications.",
            url: "https://www.ecfr.gov/current/title-45/subtitle-A/subchapter-C/part-164/subpart-C",
            licence: "U.S. federal regulation (public domain). The statements are Huxley's short summaries of the rule.",
        },
        source: Source::Huxley(include_str!("../frameworks/hipaa-security-2013.json")),
        profiles: None,
    },
];

/// Every built-in framework.
pub fn list() -> Vec<BuiltIn> {
    ENTRIES.iter().map(|e| e.info).collect()
}

/// Reads built-in framework `key`, checked and flattened.
pub fn load(key: &str) -> GrcResult<(Framework, Vec<Flat>)> {
    let entry = ENTRIES
        .iter()
        .find(|e| e.info.key == key)
        .ok_or(GrcError::NotFound)?;
    let mut framework = match entry.source {
        Source::Huxley(text) => serde_json::from_str::<Framework>(text)
            .map_err(|e| GrcError::Conflict(format!("built-in {key} doesn't read: {e}")))?,
        Source::Oscal(gz) => {
            let mut text = String::new();
            flate2::read::GzDecoder::new(gz)
                .read_to_string(&mut text)
                .map_err(|e| GrcError::Conflict(format!("built-in {key} doesn't unpack: {e}")))?;
            let doc: serde_json::Value = serde_json::from_str(&text)
                .map_err(|e| GrcError::Conflict(format!("built-in {key} doesn't read: {e}")))?;
            let lists: serde_json::Map<String, serde_json::Value> = match entry.profiles {
                Some((json, _)) => serde_json::from_str(json)
                    .map_err(|e| GrcError::Conflict(format!("built-in {key} profiles: {e}")))?,
                None => serde_json::Map::new(),
            };
            let ids: Vec<(&str, &str, Vec<String>)> = entry
                .profiles
                .map_or(&[][..], |(_, names)| names)
                .iter()
                .map(|(k, name)| {
                    let ids = lists
                        .get(*k)
                        .and_then(|v| v.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|v| v.as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default();
                    (*k, *name, ids)
                })
                .collect();
            let refs: Vec<(&str, &str, &[String])> =
                ids.iter().map(|(k, n, v)| (*k, *n, v.as_slice())).collect();
            crate::oscal::read_with_profiles(&doc, &refs)?
        }
    };
    let info = entry.info;
    info.key.clone_into(&mut framework.key);
    info.name.clone_into(&mut framework.name);
    info.version.clone_into(&mut framework.version);
    framework.publisher = Some(info.publisher.to_owned());
    framework.description = Some(info.description.to_owned());
    framework.url = Some(info.url.to_owned());
    framework.licence = Some(info.licence.to_owned());
    let flat = framework.check()?;
    Ok((framework, flat))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(flat: &[Flat]) -> usize {
        flat.iter().filter(|r| r.assessable).count()
    }

    #[test]
    fn every_built_in_reads() {
        for b in list() {
            let (f, flat) = load(b.key).unwrap_or_else(|e| panic!("{}: {e}", b.key));
            assert_eq!(f.key, b.key);
            assert!(count(&flat) > 0, "{}", b.key);
        }
    }

    #[test]
    fn nist_content_is_what_nist_publishes() {
        // CSF 2.0: 6 functions, 22 categories, 106 subcategories.
        let (_, csf) = load("nist-csf").unwrap();
        assert_eq!(csf.iter().filter(|r| r.depth == 0).count(), 6);
        assert_eq!(csf.iter().filter(|r| r.depth == 1).count(), 22);
        assert_eq!(count(&csf), 106);
        let sub = csf.iter().find(|r| r.reference == "PR.AA-01").unwrap();
        assert!(
            sub.statement
                .as_deref()
                .unwrap()
                .contains("Identities and credentials")
        );

        // SP 800-53B baselines: 149 / 287 / 370 controls and enhancements.
        let (f, flat) = load("nist-sp800-53").unwrap();
        let sizes: Vec<_> = f.profiles.iter().map(|p| p.requirements.len()).collect();
        assert_eq!(sizes, [149, 287, 370]);
        let ac2 = flat.iter().find(|r| r.reference == "AC-2").unwrap();
        assert_eq!(ac2.title.as_deref(), Some("Account Management"));
        assert!(
            ac2.statement
                .as_deref()
                .unwrap()
                .contains("[Assignment: organization-defined")
        );
        assert!(flat.iter().any(|r| r.reference == "AC-2(1)"));

        // SP 800-171 Rev. 3: 97 requirements (the rest are withdrawn).
        let (_, r3) = load("nist-sp800-171").unwrap();
        assert_eq!(count(&r3), 97);
        assert!(r3.iter().any(|r| r.reference == "03.01.01"));

        let (_, hipaa) = load("hipaa-security").unwrap();
        assert!(
            hipaa
                .iter()
                .any(|r| r.reference == "164.312(d)" && r.assessable)
        );
    }
}
