//! Packs (design doc §6.6, ADR-028): a `.hxpack` is a zip whose
//! `manifest.json` lists every other file with its SHA-256 and names what
//! the pack adds; `signature.json` (optional) is a hybrid Ed25519 + ML-DSA-65
//! signature over the manifest's exact bytes ([`keys`], ADR-120). Reading is strict: sizes are bounded, paths
//! stay in known folders, and every file must match its hash.

use std::collections::BTreeMap;
use std::io::{Cursor, Read as _, Write as _};

use aws_lc_rs::digest::{SHA256, digest};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

pub mod builtin;
pub mod keys;
pub mod knowledge;
pub mod registry;

use keys::Signed;
pub use keys::{ALGORITHM, FINGERPRINT_PREFIX, KEY_PREFIX, SigningKey, fingerprint};

/// The largest pack, unpacked.
pub const MAX_BYTES: usize = 20 * 1024 * 1024;
/// The most files in a pack.
pub const MAX_FILES: usize = 500;
const MANIFEST: &str = "manifest.json";
const SIGNATURE: &str = "signature.json";
/// Where content files may be (each ends in `/`).
pub const FOLDERS: &[&str] = &[
    "integrations/",
    "workflows/",
    "forms/",
    "scripts/",
    "snippets/",
    "reports/",
    "report-blocks/",
    "widgets/",
    "dashboards/",
    "kb-templates/",
    "templates/",
    "datasets/",
    "frameworks/",
    "standards/",
    "docs/",
    "knowledge/",
];

#[derive(Debug, thiserror::Error)]
pub enum PackError {
    #[error("this isn't a pack: {0}")]
    Format(String),
    #[error("the pack is larger than 20 MB or has more than 500 files")]
    TooLarge,
    #[error("{0:?} isn't allowed in a pack")]
    BadPath(String),
    #[error("{0} doesn't match the manifest (changed after it was built?)")]
    Tampered(String),
    #[error("the manifest lists {0}, which the pack doesn't have")]
    Missing(String),
    #[error("{0} is in the pack but not in its manifest")]
    Unlisted(String),
    #[error("the pack's signature is invalid")]
    BadSignature,
    #[error("bad key: {0}")]
    BadKey(String),
    /// A registry index that doesn't fit, or a download that doesn't match it.
    #[error("{0}")]
    Index(String),
}

/// `apiVersion` of packs and registry indexes.
pub const API_VERSION: &str = "usehuxley.io/v1";

pub type PackResult<T> = Result<T, PackError>;

/// What a pack adds, by key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Contents {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub integrations: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workflows: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forms: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scripts: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub templates: Vec<String>,
    /// Snippets (`snippets/<key>.yaml`: `name`, `description`, `tags`,
    /// `format` and `content`). Installing adds them, or saves a new version
    /// of the pack's own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub snippets: Vec<String>,
    /// Reports (`reports/<key>.yaml`, ADR-133: a `kind: Report` document).
    /// Installing adds them, or publishes a new version of the pack's own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reports: Vec<String>,
    /// Report blocks (`report-blocks/<key>.yaml`: a `kind: ReportBlock`
    /// document), which the pack's reports include.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub report_blocks: Vec<String>,
    /// Dashboard widgets (`widgets/<key>.yaml`, ADR-134: a `kind: Widget`
    /// document).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub widgets: Vec<String>,
    /// Shared dashboards (`dashboards/<key>.yaml`, ADR-134: a `kind:
    /// Dashboard` document), placing the pack's widgets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dashboards: Vec<String>,
    /// Knowledge templates (`kb-templates/<key>.yaml`: `name`,
    /// `description`, `title`, `body`, `visibility` and `tags`). Installing
    /// adds them, or updates the pack's own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kb_templates: Vec<String>,
    /// Datasets the pack's workflows write to (`datasets/<key>.json`: a
    /// dataset definition without its key). Installing makes or changes
    /// the definition; rows are never touched.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub datasets: Vec<String>,
    /// Compliance frameworks (`frameworks/<key>.json`: a Huxley framework
    /// document or an OSCAL catalog). Installing imports the version for
    /// the whole instance; one already there is left as it is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frameworks: Vec<String>,
    /// Advisory standards (`standards/<key>.json`: a list of standards).
    /// Installing adds new ones and updates the pack's own, except those
    /// edited on the instance.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub standards: Vec<String>,
}

/// A pack's manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub api_version: String,
    pub kind: String,
    /// e.g. `huxley/msgraph` or `contoso/onboarding`.
    pub key: String,
    pub name: String,
    /// Semver, e.g. `1.2.0`.
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub publisher: String,
    pub contents: Contents,
    /// The engine project the pack's items go in (ADR-127), with its
    /// knowledge pages as `knowledge/<NN>-<slug>.md`. Installing makes the
    /// project if the organization has none with its key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ManifestProject>,
    /// The connections its workflows need (sc-196). A workflow names one by
    /// its alias (`connection: <alias>` on an action step); installing
    /// binds each alias to one of the organization's connections to the
    /// integration, per install, so connection keys don't have to match.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connections: Vec<ConnectionRequirement>,
    /// Every other file, with its SHA-256 (hex).
    #[serde(default)]
    pub files: BTreeMap<String, String>,
}

/// A connection a pack's workflows need: they name it by `alias`, and
/// each install binds the alias to a connection to `integration`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectionRequirement {
    /// What the pack's workflows call it, e.g. `quickbooks`.
    pub alias: String,
    /// The integration's key, e.g. `quickbooks`.
    pub integration: String,
    /// What it's for, shown when installing.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

/// The most connections a pack can need.
pub const MAX_CONNECTIONS: usize = 20;

/// The engine project a pack's items go in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ManifestProject {
    /// `^[a-z][a-z0-9-]{0,63}$`: the project's key in the installing
    /// organization.
    pub key: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// `signature.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Signature {
    pub algorithm: String,
    /// The signing key, as `hxpk_…`.
    pub key: String,
    pub publisher: String,
    /// Base64: the Ed25519 signature, then the ML-DSA-65 one.
    pub signature: String,
}

impl Signature {
    /// The key's `hxfp_…` fingerprint, what instances trust.
    pub fn fingerprint(&self) -> String {
        keys::fingerprint(&self.key).unwrap_or_default()
    }
}

/// Who vouches for a pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Trust {
    /// Ships with Huxley.
    BuiltIn {
        publisher: String,
    },
    /// Signed by a key this instance trusts.
    Trusted {
        publisher: String,
        key: String,
    },
    /// A valid signature, by a key this instance doesn't trust (yet).
    UnknownSigner {
        publisher: String,
        key: String,
    },
    Unsigned,
}

/// A pack, read and checked.
#[derive(Debug, Clone)]
pub struct Pack {
    pub manifest: Manifest,
    pub signature: Option<Signature>,
    manifest_bytes: Vec<u8>,
    files: BTreeMap<String, Vec<u8>>,
    builtin: bool,
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(64);
    for b in digest(&SHA256, bytes).as_ref() {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn check_path(path: &str) -> PackResult<()> {
    let ok = FOLDERS.iter().any(|f| path.starts_with(f))
        && !path.contains("..")
        && !path.contains('\\')
        && !path.contains("//")
        && !path.ends_with('/')
        && path.len() <= 200
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '-' | '_'));
    if ok {
        Ok(())
    } else {
        Err(PackError::BadPath(path.to_owned()))
    }
}

fn valid_key(key: &str) -> bool {
    let mut parts = key.split('/');
    let (Some(owner), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    [owner, name].iter().all(|p| {
        (1..=64).contains(&p.len())
            && p.starts_with(|c: char| c.is_ascii_lowercase())
            && p.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    })
}

fn valid_version(v: &str) -> bool {
    let core = v.split(['-', '+']).next().unwrap_or_default();
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

impl Manifest {
    fn check(&self) -> PackResult<()> {
        if self.api_version != "usehuxley.io/v1" || self.kind != "Pack" {
            return Err(PackError::Format(
                "apiVersion usehuxley.io/v1, kind Pack".into(),
            ));
        }
        if !valid_key(&self.key) {
            return Err(PackError::Format("key is <owner>/<name>, lowercase".into()));
        }
        if !valid_version(&self.version) {
            return Err(PackError::Format("version is semver, e.g. 1.0.0".into()));
        }
        if self.name.trim().is_empty() || self.name.chars().count() > 200 {
            return Err(PackError::Format("name is 1 to 200 characters".into()));
        }
        if let Some(project) = &self.project {
            if !knowledge::valid_slug(&project.key) {
                return Err(PackError::Format(
                    "project.key is a lowercase letter, then lowercase letters, digits or dashes"
                        .into(),
                ));
            }
            if project.name.trim().is_empty() || project.name.chars().count() > 200 {
                return Err(PackError::Format(
                    "project.name is 1 to 200 characters".into(),
                ));
            }
            if project
                .description
                .as_ref()
                .is_some_and(|d| d.chars().count() > 2000)
            {
                return Err(PackError::Format(
                    "project.description is up to 2000 characters".into(),
                ));
            }
        }
        if self.connections.len() > MAX_CONNECTIONS {
            return Err(PackError::Format(format!(
                "a pack needs at most {MAX_CONNECTIONS} connections"
            )));
        }
        let mut aliases = std::collections::BTreeSet::new();
        for need in &self.connections {
            if !knowledge::valid_slug(&need.alias) || !knowledge::valid_slug(&need.integration) {
                return Err(PackError::Format(
                    "connections: alias and integration are a lowercase letter, then lowercase letters, digits or dashes"
                        .into(),
                ));
            }
            if !aliases.insert(need.alias.as_str()) {
                return Err(PackError::Format(format!(
                    "connections: {:?} is listed twice",
                    need.alias
                )));
            }
            if need.description.chars().count() > 500 {
                return Err(PackError::Format(
                    "connections: a description is up to 500 characters".into(),
                ));
            }
        }
        Ok(())
    }

    /// Knowledge pages go with a project, one level down, named
    /// `<NN>-<slug>.md`.
    fn check_knowledge<'a>(&self, paths: impl Iterator<Item = &'a String>) -> PackResult<()> {
        for path in paths {
            let Some(name) = path.strip_prefix("knowledge/") else {
                continue;
            };
            if self.project.is_none() {
                return Err(PackError::Format(format!(
                    "{path}: knowledge pages need the manifest's project"
                )));
            }
            if name.contains('/') {
                return Err(PackError::BadPath(path.clone()));
            }
            knowledge::parse_name(name).map_err(PackError::Format)?;
        }
        Ok(())
    }

    /// The files each content item needs.
    fn required_files(&self) -> Vec<String> {
        let mut out = Vec::new();
        out.extend(
            self.contents
                .integrations
                .iter()
                .map(|k| format!("integrations/{k}.yaml")),
        );
        out.extend(
            self.contents
                .workflows
                .iter()
                .map(|k| format!("workflows/{k}.yaml")),
        );
        out.extend(
            self.contents
                .forms
                .iter()
                .map(|k| format!("forms/{k}.yaml")),
        );
        out.extend(
            self.contents
                .scripts
                .iter()
                .map(|k| format!("scripts/{k}.yaml")),
        );
        out.extend(
            self.contents
                .snippets
                .iter()
                .map(|k| format!("snippets/{k}.yaml")),
        );
        out.extend(
            self.contents
                .reports
                .iter()
                .map(|k| format!("reports/{k}.yaml")),
        );
        out.extend(
            self.contents
                .report_blocks
                .iter()
                .map(|k| format!("report-blocks/{k}.yaml")),
        );
        out.extend(
            self.contents
                .widgets
                .iter()
                .map(|k| format!("widgets/{k}.yaml")),
        );
        out.extend(
            self.contents
                .dashboards
                .iter()
                .map(|k| format!("dashboards/{k}.yaml")),
        );
        out.extend(
            self.contents
                .templates
                .iter()
                .map(|k| format!("templates/{k}.yaml")),
        );
        out.extend(
            self.contents
                .datasets
                .iter()
                .map(|k| format!("datasets/{k}.json")),
        );
        out.extend(
            self.contents
                .frameworks
                .iter()
                .map(|k| format!("frameworks/{k}.json")),
        );
        out.extend(
            self.contents
                .standards
                .iter()
                .map(|k| format!("standards/{k}.json")),
        );
        out
    }
}

impl Pack {
    /// Reads and checks a `.hxpack`. The signature is checked if present
    /// (see [`Pack::trust`] for whether its key is trusted).
    pub fn read(bytes: &[u8]) -> PackResult<Self> {
        let mut pack = Self::read_unrecognised(bytes)?;
        pack.builtin = builtin::is_builtin(&pack);
        Ok(pack)
    }

    fn read_unrecognised(bytes: &[u8]) -> PackResult<Self> {
        if bytes.len() > MAX_BYTES {
            return Err(PackError::TooLarge);
        }
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
            .map_err(|e| PackError::Format(e.to_string()))?;
        if archive.len() > MAX_FILES + 2 {
            return Err(PackError::TooLarge);
        }
        let mut entries: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut total = 0usize;
        for i in 0..archive.len() {
            let mut file = archive
                .by_index(i)
                .map_err(|e| PackError::Format(e.to_string()))?;
            if file.is_dir() {
                continue;
            }
            let name = file
                .name()
                .map_err(|e| PackError::Format(e.to_string()))?
                .into_owned();
            if name != MANIFEST && name != SIGNATURE {
                check_path(&name)?;
            }
            let mut content = Vec::new();
            // Bounded even if the zip lies about sizes.
            let limit = u64::try_from(MAX_BYTES - total).unwrap_or(0) + 1;
            (&mut file)
                .take(limit)
                .read_to_end(&mut content)
                .map_err(|e| PackError::Format(e.to_string()))?;
            total += content.len();
            if total > MAX_BYTES {
                return Err(PackError::TooLarge);
            }
            if entries.insert(name.clone(), content).is_some() {
                return Err(PackError::Format(format!("{name} appears twice")));
            }
        }
        let manifest_bytes = entries
            .remove(MANIFEST)
            .ok_or_else(|| PackError::Format("no manifest.json".into()))?;
        let manifest: Manifest = serde_json::from_slice(&manifest_bytes)
            .map_err(|e| PackError::Format(format!("manifest.json: {e}")))?;
        manifest.check()?;
        let signature = match entries.remove(SIGNATURE) {
            Some(raw) => Some(
                serde_json::from_slice::<Signature>(&raw)
                    .map_err(|e| PackError::Format(format!("signature.json: {e}")))?,
            ),
            None => None,
        };
        for (path, hash) in &manifest.files {
            check_path(path)?;
            let content = entries
                .get(path)
                .ok_or_else(|| PackError::Missing(path.clone()))?;
            if sha256_hex(content) != hash.to_ascii_lowercase() {
                return Err(PackError::Tampered(path.clone()));
            }
        }
        if let Some(extra) = entries.keys().find(|p| !manifest.files.contains_key(*p)) {
            return Err(PackError::Unlisted(extra.clone()));
        }
        for path in manifest.required_files() {
            if !entries.contains_key(&path) {
                return Err(PackError::Missing(path));
            }
        }
        manifest.check_knowledge(entries.keys())?;
        let pack = Self {
            manifest,
            signature,
            manifest_bytes,
            files: entries,
            builtin: false,
        };
        if let Some(signature) = &pack.signature {
            keys::verify(
                Signed::PackManifest,
                &pack.manifest_bytes,
                &signature.algorithm,
                &signature.key,
                &signature.signature,
            )?;
        }
        Ok(pack)
    }

    /// A file's contents.
    pub fn file(&self, path: &str) -> Option<&[u8]> {
        self.files.get(path).map(Vec::as_slice)
    }

    /// A file as text.
    pub fn text(&self, path: &str) -> Option<&str> {
        self.file(path).and_then(|b| std::str::from_utf8(b).ok())
    }

    /// Every content file, by path.
    pub fn files(&self) -> &BTreeMap<String, Vec<u8>> {
        &self.files
    }

    /// The same pack, signed with `key` for `publisher` (replacing any
    /// signature it had).
    pub fn sign(&self, key: &SigningKey, publisher: &str) -> PackResult<Vec<u8>> {
        build(self.manifest.clone(), &self.files, Some((key, publisher)))
    }

    /// Whether `trusted` keys (fingerprints, `hxfp_…`) vouch for it.
    pub fn trust(&self, trusted: &[String]) -> Trust {
        if self.builtin {
            return Trust::BuiltIn {
                publisher: self.manifest.publisher.clone(),
            };
        }
        match &self.signature {
            None => Trust::Unsigned,
            Some(s) => {
                let key = s.fingerprint();
                if trusted.iter().any(|k| k.trim() == key) {
                    Trust::Trusted {
                        publisher: s.publisher.clone(),
                        key,
                    }
                } else {
                    Trust::UnknownSigner {
                        publisher: s.publisher.clone(),
                        key,
                    }
                }
            }
        }
    }
}

/// A pack's source folder: `pack.yaml` (the manifest, without `files`)
/// and the content folders. Anything else in it (a README) is left out.
pub fn read_folder(dir: &std::path::Path) -> PackResult<(Manifest, BTreeMap<String, Vec<u8>>)> {
    let io = |path: &std::path::Path, e: std::io::Error| {
        PackError::Format(format!("{}: {e}", path.display()))
    };
    let manifest_path = dir.join("pack.yaml");
    let text = std::fs::read_to_string(&manifest_path).map_err(|e| io(&manifest_path, e))?;
    let manifest: Manifest = serde_saphyr::from_str(&text)
        .map_err(|e| PackError::Format(format!("pack.yaml isn't a valid manifest: {e}")))?;
    let mut files = BTreeMap::new();
    for folder in FOLDERS {
        collect(
            dir,
            &dir.join(folder.trim_end_matches('/')),
            &mut files,
            &io,
        )?;
    }
    Ok((manifest, files))
}

/// Builds a `.hxpack` from a source folder ([`read_folder`]), signed with
/// `key` under the manifest's publisher if given.
pub fn build_folder(dir: &std::path::Path, key: Option<&SigningKey>) -> PackResult<Vec<u8>> {
    let (manifest, files) = read_folder(dir)?;
    let publisher = manifest.publisher.clone();
    build(manifest, &files, key.map(|k| (k, publisher.as_str())))
}

fn collect(
    root: &std::path::Path,
    folder: &std::path::Path,
    files: &mut BTreeMap<String, Vec<u8>>,
    io: &dyn Fn(&std::path::Path, std::io::Error) -> PackError,
) -> PackResult<()> {
    if !folder.is_dir() {
        return Ok(());
    }
    let mut entries: Vec<_> = std::fs::read_dir(folder)
        .map_err(|e| io(folder, e))?
        .collect::<Result<_, _>>()
        .map_err(|e| io(folder, e))?;
    entries.sort_by_key(std::fs::DirEntry::path);
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            collect(root, &path, files, io)?;
        } else {
            let relative = path
                .strip_prefix(root)
                .map_err(|e| PackError::Format(e.to_string()))?
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            files.insert(relative, std::fs::read(&path).map_err(|e| io(&path, e))?);
        }
    }
    Ok(())
}

/// Builds a `.hxpack` from `manifest` (its `files` are filled in) and the
/// content `files` by path, signed with `key` if given.
pub fn build(
    mut manifest: Manifest,
    files: &BTreeMap<String, Vec<u8>>,
    key: Option<(&SigningKey, &str)>,
) -> PackResult<Vec<u8>> {
    manifest.check()?;
    if files.len() > MAX_FILES {
        return Err(PackError::TooLarge);
    }
    manifest.files.clear();
    for (path, content) in files {
        check_path(path)?;
        manifest.files.insert(path.clone(), sha256_hex(content));
    }
    for path in manifest.required_files() {
        if !files.contains_key(&path) {
            return Err(PackError::Missing(path));
        }
    }
    manifest.check_knowledge(files.keys())?;
    let manifest_bytes = serde_json::to_vec_pretty(&manifest).expect("manifests serialize");
    let mut out = Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut out);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let mut add = |name: &str, bytes: &[u8]| -> PackResult<()> {
            zip.start_file(name, options)
                .map_err(|e| PackError::Format(e.to_string()))?;
            zip.write_all(bytes)
                .map_err(|e| PackError::Format(e.to_string()))
        };
        add(MANIFEST, &manifest_bytes)?;
        if let Some((key, publisher)) = key {
            let signature = Signature {
                algorithm: ALGORITHM.into(),
                key: key.public(),
                publisher: publisher.to_owned(),
                signature: key.sign(Signed::PackManifest, &manifest_bytes)?,
            };
            add(
                SIGNATURE,
                &serde_json::to_vec_pretty(&signature).expect("signatures serialize"),
            )?;
        }
        for (path, content) in files {
            add(path, content)?;
        }
        zip.finish().map_err(|e| PackError::Format(e.to_string()))?;
    }
    let bytes = out.into_inner();
    if bytes.len() > MAX_BYTES {
        return Err(PackError::TooLarge);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> Manifest {
        Manifest {
            api_version: "usehuxley.io/v1".into(),
            kind: "Pack".into(),
            key: "contoso/onboarding".into(),
            name: "Onboarding".into(),
            version: "1.0.0".into(),
            description: String::new(),
            publisher: "Contoso".into(),
            contents: Contents {
                workflows: vec!["onboard".into()],
                ..Contents::default()
            },
            project: None,
            connections: Vec::new(),
            files: BTreeMap::new(),
        }
    }

    fn files() -> BTreeMap<String, Vec<u8>> {
        [(
            "workflows/onboard.yaml".to_owned(),
            b"apiVersion: usehuxley.io/v1\n".to_vec(),
        )]
        .into()
    }

    /// Rewrites one entry of a built pack (as an attacker would).
    fn rewrite(pack: &[u8], name: &str, content: &[u8]) -> Vec<u8> {
        let mut archive = zip::ZipArchive::new(Cursor::new(pack)).unwrap();
        let mut out = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut out);
            for i in 0..archive.len() {
                let mut file = archive.by_index(i).unwrap();
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes).unwrap();
                let entry = file.name().unwrap().into_owned();
                zip.start_file(&entry, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(if entry == name { content } else { &bytes })
                    .unwrap();
            }
            if archive.by_name(name).is_err() {
                zip.start_file(name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(content).unwrap();
            }
            zip.finish().unwrap();
        }
        out.into_inner()
    }

    #[test]
    fn only_the_current_api_version_is_accepted() {
        assert!(manifest().check().is_ok());
        for old in ["usehuxley.com/v1", "usehuxley.io/v2", ""] {
            let mut m = manifest();
            m.api_version = old.into();
            assert!(
                matches!(m.check(), Err(PackError::Format(_))),
                "{old:?} was accepted"
            );
        }
    }

    #[test]
    fn signed_packs_round_trip_and_trust_is_reported() {
        let key = SigningKey::generate().unwrap();
        let bytes = build(manifest(), &files(), Some((&key, "Contoso"))).unwrap();
        let pack = Pack::read(&bytes).unwrap();
        assert_eq!(pack.manifest.key, "contoso/onboarding");
        assert_eq!(
            pack.text("workflows/onboard.yaml"),
            Some("apiVersion: usehuxley.io/v1\n")
        );
        assert_eq!(
            pack.trust(&[key.fingerprint()]),
            Trust::Trusted {
                publisher: "Contoso".into(),
                key: key.fingerprint()
            }
        );
        assert!(matches!(pack.trust(&[]), Trust::UnknownSigner { .. }));
        let unsigned = Pack::read(&build(manifest(), &files(), None).unwrap()).unwrap();
        assert_eq!(unsigned.trust(&[key.fingerprint()]), Trust::Unsigned);
        // The key file round-trips.
        let again = SigningKey::from_text(&key.to_text()).unwrap();
        assert_eq!(again.public(), key.public());
    }

    #[test]
    fn packs_can_be_signed_later() {
        let unsigned = Pack::read(&build(manifest(), &files(), None).unwrap()).unwrap();
        let key = SigningKey::generate().unwrap();
        let signed = Pack::read(&unsigned.sign(&key, "Contoso").unwrap()).unwrap();
        assert_eq!(
            signed.trust(&[key.fingerprint()]),
            Trust::Trusted {
                publisher: "Contoso".into(),
                key: key.fingerprint()
            }
        );
        assert_eq!(signed.files(), unsigned.files());
        assert_eq!(signed.manifest, unsigned.manifest);
    }

    #[test]
    fn tampering_is_caught() {
        let key = SigningKey::generate().unwrap();
        let bytes = build(manifest(), &files(), Some((&key, "Contoso"))).unwrap();
        // A changed file no longer matches its hash.
        let changed = rewrite(&bytes, "workflows/onboard.yaml", b"evil: true\n");
        assert!(matches!(Pack::read(&changed), Err(PackError::Tampered(_))));
        // A file slipped in that the manifest doesn't list.
        let added = rewrite(&bytes, "scripts/extra.py", b"print(1)");
        assert!(matches!(Pack::read(&added), Err(PackError::Unlisted(_))));
        // A manifest edited to match a changed file breaks the signature.
        let pack = Pack::read(&bytes).unwrap();
        let mut forged = pack.manifest.clone();
        forged
            .files
            .insert("workflows/onboard.yaml".into(), sha256_hex(b"evil: true\n"));
        let forged_bytes = serde_json::to_vec_pretty(&forged).unwrap();
        let with_manifest = rewrite(&bytes, MANIFEST, &forged_bytes);
        let both = rewrite(&with_manifest, "workflows/onboard.yaml", b"evil: true\n");
        assert!(matches!(Pack::read(&both), Err(PackError::BadSignature)));
    }

    #[test]
    fn knowledge_pages_go_with_a_project_and_are_signed() {
        let mut files = files();
        files.insert(
            "knowledge/01-overview.md".into(),
            knowledge::render("Overview", "# Hi\n").into_bytes(),
        );
        // Pages need the manifest's project.
        assert!(matches!(
            build(manifest(), &files, None),
            Err(PackError::Format(_))
        ));
        let mut m = manifest();
        m.project = Some(ManifestProject {
            key: "new-starters".into(),
            name: "New starters".into(),
            description: None,
        });
        let key = SigningKey::generate().unwrap();
        let bytes = build(m.clone(), &files, Some((&key, "Contoso"))).unwrap();
        let pack = Pack::read(&bytes).unwrap();
        assert_eq!(pack.manifest.project.as_ref().unwrap().key, "new-starters");
        assert!(matches!(
            pack.trust(&[key.fingerprint()]),
            Trust::Trusted { .. }
        ));
        // The signature covers the pages: changing one is caught.
        let changed = rewrite(&bytes, "knowledge/01-overview.md", b"---\ntitle: X\n---\n");
        assert!(matches!(Pack::read(&changed), Err(PackError::Tampered(_))));
        let added = rewrite(&bytes, "knowledge/02-extra.md", b"---\ntitle: X\n---\n");
        assert!(matches!(Pack::read(&added), Err(PackError::Unlisted(_))));
        // Badly named pages, and pages in folders, aren't.
        for bad in ["knowledge/overview.md", "knowledge/a/01-x.md"] {
            let mut files = files.clone();
            files.insert(bad.into(), b"x".to_vec());
            assert!(build(m.clone(), &files, None).is_err(), "{bad}");
        }
        let mut bad_key = m;
        bad_key.project.as_mut().unwrap().key = "New".into();
        assert!(build(bad_key, &files, None).is_err());
    }

    #[test]
    fn paths_and_manifests_are_checked() {
        for bad in [
            "../etc/passwd",
            "workflows/../x",
            "/abs",
            "other/x.yaml",
            "workflows/a b",
            "workflows\\x",
        ] {
            assert!(check_path(bad).is_err(), "{bad}");
        }
        assert!(check_path("workflows/onboard.yaml").is_ok());
        let traversal = rewrite(&build(manifest(), &files(), None).unwrap(), "../evil", b"x");
        assert!(matches!(Pack::read(&traversal), Err(PackError::BadPath(_))));
        let mut no_file = manifest();
        no_file.contents.forms = vec!["missing".into()];
        assert!(matches!(
            build(no_file, &files(), None),
            Err(PackError::Missing(_))
        ));
        for (key, version) in [
            ("noslash", "1.0.0"),
            ("a/B", "1.0.0"),
            ("a/b", "1.0"),
            ("a/b", "x.y.z"),
        ] {
            let mut m = manifest();
            m.key = key.into();
            m.version = version.into();
            assert!(build(m, &files(), None).is_err(), "{key} {version}");
        }
        assert!(Pack::read(b"not a zip").is_err());
    }
}
