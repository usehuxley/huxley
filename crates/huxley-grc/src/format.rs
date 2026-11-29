//! Huxley's framework format (`huxley.framework/v1`): a framework version
//! as one JSON document, with its requirements as a tree. OSCAL catalogs
//! and CSV files are read into this shape ([`crate::oscal`],
//! [`crate::csv`]), so everything is checked the same way.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::{GrcError, GrcResult};

pub const FORMAT: &str = "huxley.framework/v1";

/// Most requirements one framework version may have (SP 800-53 has ~1,200).
pub const MAX_REQUIREMENTS: usize = 5_000;
/// How deep the requirement tree may go.
pub const MAX_DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = FrameworkDocument)]
pub struct Framework {
    /// Always `huxley.framework/v1`.
    pub format: String,
    /// Stable across versions, e.g. `nist-csf`: lower-case letters, digits
    /// and dashes.
    pub key: String,
    pub name: String,
    /// e.g. `2.0` or `Rev. 5`.
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publisher: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Under what terms the text may be used (shown with the framework).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub licence: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<Profile>,
    pub requirements: Vec<Requirement>,
}

/// A named selection of requirements: a baseline, level or tier (e.g.
/// SP 800-53's Moderate baseline).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = FrameworkProfileDocument)]
pub struct Profile {
    pub key: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The `ref`s of the requirements it selects.
    pub requirements: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = RequirementDocument, no_recursion)]
pub struct Requirement {
    /// The framework's own identifier, e.g. `GV.OC-01` or `AC-2(1)`.
    #[serde(rename = "ref")]
    pub reference: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// What this level is called in the framework: *Function*,
    /// *Control*, *Implementation specification*…
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub statement: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guidance: Option<String>,
    /// Whether it's something to implement and assess, rather than a
    /// heading. Defaults to true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assessable: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Requirement>,
}

/// A requirement as stored: flattened, in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flat {
    pub reference: String,
    pub parent: Option<String>,
    pub title: Option<String>,
    pub kind: Option<String>,
    pub statement: Option<String>,
    pub guidance: Option<String>,
    pub assessable: bool,
    pub depth: usize,
}

fn bad(field: &str, message: impl Into<String>) -> GrcError {
    GrcError::invalid(field, message)
}

/// Trims `value` in place and checks its length; empty becomes `None`.
fn tidy(field: &str, value: &mut Option<String>, max: usize) -> GrcResult<()> {
    if let Some(v) = value.take() {
        let v = v.trim();
        if v.chars().count() > max {
            return Err(bad(field, format!("at most {max} characters")));
        }
        if !v.is_empty() {
            *value = Some(v.to_owned());
        }
    }
    Ok(())
}

/// A framework key: 2–64 lower-case letters, digits and dashes.
pub fn valid_key(key: &str) -> bool {
    (2..=64).contains(&key.len())
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !key.starts_with('-')
        && !key.ends_with('-')
}

impl Framework {
    /// Checks and tidies the document, and returns its requirements flattened.
    pub fn check(&mut self) -> GrcResult<Vec<Flat>> {
        if self.format != FORMAT {
            return Err(bad("format", format!("expected {FORMAT}")));
        }
        self.key = self.key.trim().to_owned();
        if !valid_key(&self.key) {
            return Err(bad(
                "key",
                "2 to 64 lower-case letters, digits and dashes, e.g. nist-csf",
            ));
        }
        self.name = crate::required("name", &self.name, 200)?;
        self.version = crate::required("version", &self.version, 40)?;
        tidy("publisher", &mut self.publisher, 200)?;
        tidy("description", &mut self.description, 4_000)?;
        tidy("url", &mut self.url, 2_000)?;
        tidy("licence", &mut self.licence, 1_000)?;
        if let Some(url) = &self.url
            && !(url.starts_with("https://") || url.starts_with("http://"))
        {
            return Err(bad("url", "an http(s) link"));
        }
        if self.requirements.is_empty() {
            return Err(bad("requirements", "a framework needs requirements"));
        }
        let mut flat = Vec::new();
        let mut seen = BTreeSet::new();
        for r in &mut self.requirements {
            flatten(r, None, 0, &mut flat, &mut seen)?;
        }
        if !flat.iter().any(|r| r.assessable) {
            return Err(bad("requirements", "none of them can be assessed"));
        }
        let mut keys = BTreeSet::new();
        for p in &mut self.profiles {
            p.key = p.key.trim().to_owned();
            if !valid_key(&p.key) {
                return Err(bad(
                    "profiles",
                    format!("{:?} isn't a valid profile key", p.key),
                ));
            }
            if !keys.insert(p.key.clone()) {
                return Err(bad("profiles", format!("{} is there twice", p.key)));
            }
            p.name = crate::required("profiles", &p.name, 200)?;
            tidy("profiles", &mut p.description, 2_000)?;
            if let Some(missing) = p.requirements.iter().find(|r| !seen.contains(r.as_str())) {
                return Err(bad(
                    "profiles",
                    format!("{} selects {missing}, which isn't a requirement", p.key),
                ));
            }
        }
        Ok(flat)
    }
}

fn flatten(
    r: &mut Requirement,
    parent: Option<&str>,
    depth: usize,
    out: &mut Vec<Flat>,
    seen: &mut BTreeSet<String>,
) -> GrcResult<()> {
    if depth >= MAX_DEPTH {
        return Err(bad(
            "requirements",
            format!("nested more than {MAX_DEPTH} deep"),
        ));
    }
    if out.len() >= MAX_REQUIREMENTS {
        return Err(bad(
            "requirements",
            format!("more than {MAX_REQUIREMENTS} requirements"),
        ));
    }
    r.reference = r.reference.trim().to_owned();
    if r.reference.is_empty() || r.reference.chars().count() > 100 {
        return Err(bad(
            "requirements",
            "each needs a ref of 1 to 100 characters",
        ));
    }
    if r.reference.chars().any(char::is_control) {
        return Err(bad(
            "requirements",
            format!("{:?} has control characters", r.reference),
        ));
    }
    if !seen.insert(r.reference.clone()) {
        return Err(bad(
            "requirements",
            format!("{} is there twice", r.reference),
        ));
    }
    tidy("requirements", &mut r.title, 500)?;
    tidy("requirements", &mut r.kind, 100)?;
    tidy("requirements", &mut r.statement, 20_000)?;
    tidy("requirements", &mut r.guidance, 50_000)?;
    if r.title.is_none() && r.statement.is_none() {
        return Err(bad(
            "requirements",
            format!("{} needs a title or a statement", r.reference),
        ));
    }
    out.push(Flat {
        reference: r.reference.clone(),
        parent: parent.map(str::to_owned),
        title: r.title.clone(),
        kind: r.kind.clone(),
        statement: r.statement.clone(),
        guidance: r.guidance.clone(),
        assessable: r.assessable.unwrap_or(true),
        depth,
    });
    let me = r.reference.clone();
    for c in &mut r.children {
        flatten(c, Some(&me), depth + 1, out, seen)?;
    }
    Ok(())
}

/// What an import may set on a file that doesn't say (CSV), or override.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Overrides {
    pub key: Option<String>,
    pub name: Option<String>,
    pub version: Option<String>,
    pub publisher: Option<String>,
    pub licence: Option<String>,
}

impl Overrides {
    fn apply(&self, f: &mut Framework) {
        fn set(v: Option<&String>) -> Option<&str> {
            v.map(|v| v.trim()).filter(|v| !v.is_empty())
        }
        if let Some(v) = set(self.key.as_ref()) {
            v.clone_into(&mut f.key);
        }
        if let Some(v) = set(self.name.as_ref()) {
            v.clone_into(&mut f.name);
        }
        if let Some(v) = set(self.version.as_ref()) {
            v.clone_into(&mut f.version);
        }
        if let Some(v) = set(self.publisher.as_ref()) {
            f.publisher = Some(v.to_owned());
        }
        if let Some(v) = set(self.licence.as_ref()) {
            f.licence = Some(v.to_owned());
        }
    }
}

/// Reads a file in any supported format: Huxley JSON, an OSCAL catalog
/// (JSON), or CSV. `overrides` fill in or replace the framework's
/// identity.
pub fn read(bytes: &[u8], overrides: &Overrides) -> GrcResult<(Framework, Vec<Flat>)> {
    let text = std::str::from_utf8(bytes).map_err(|_| bad("file", "not UTF-8 text"))?;
    let text = text.trim_start_matches('\u{feff}');
    let mut framework = if text.trim_start().starts_with('{') {
        let json: serde_json::Value =
            serde_json::from_str(text).map_err(|e| bad("file", format!("not valid JSON: {e}")))?;
        if json.get("catalog").is_some() {
            crate::oscal::read(&json)?
        } else {
            serde_json::from_value(json)
                .map_err(|e| bad("file", format!("not a Huxley framework: {e}")))?
        }
    } else {
        crate::csv::read(text)?
    };
    overrides.apply(&mut framework);
    let flat = framework.check()?;
    Ok((framework, flat))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> Framework {
        serde_json::from_value(serde_json::json!({
            "format": FORMAT, "key": "demo", "name": " Demo ", "version": "1",
            "profiles": [{ "key": "core", "name": "Core", "requirements": ["A.1"] }],
            "requirements": [{
                "ref": "A", "title": "Access", "assessable": false,
                "children": [{ "ref": "A.1", "statement": "Use MFA." }, { "ref": "A.2", "title": "Reviews" }]
            }]
        }))
        .unwrap()
    }

    #[test]
    fn flattens_in_document_order() {
        let mut f = doc();
        let flat = f.check().unwrap();
        assert_eq!(f.name, "Demo");
        let refs: Vec<_> = flat
            .iter()
            .map(|r| (r.reference.as_str(), r.parent.as_deref(), r.depth))
            .collect();
        assert_eq!(
            refs,
            [("A", None, 0), ("A.1", Some("A"), 1), ("A.2", Some("A"), 1)]
        );
        assert!(!flat[0].assessable && flat[1].assessable);
    }

    #[test]
    fn rejects_duplicates_bad_keys_and_unknown_profile_refs() {
        let mut f = doc();
        f.requirements[0].children[1].reference = "A.1".into();
        assert!(f.check().is_err());
        let mut f = doc();
        f.key = "Not Valid".into();
        assert!(f.check().is_err());
        let mut f = doc();
        f.profiles[0].requirements.push("Z".into());
        assert!(f.check().is_err());
        let mut f = doc();
        f.requirements[0].children[0].statement = None;
        assert!(f.check().is_err());
    }

    #[test]
    fn overrides_fill_identity() {
        let bytes = serde_json::to_vec(&doc()).unwrap();
        let (f, _) = read(
            &bytes,
            &Overrides {
                version: Some("2".into()),
                ..Overrides::default()
            },
        )
        .unwrap();
        assert_eq!(f.version, "2");
    }
}
