//! Tasks (design §6.10.3.4): what a device is asked to run, and every check
//! the core makes before running it.
//!
//! A [`Task`] carries:
//!
//! - the **envelope**, signed by a dispatch key the policy lists: this run,
//!   on this device, now, with these parameters, as this account, within
//!   these limits, for this approved statement;
//! - the approved **statement** and its **approvals**: who approved exactly
//!   this script source and parameter schema (§6.10.3.3);
//! - the **source** and **parameter schema**, whose hashes the statement
//!   names;
//! - optional **secrets**, sealed to this device's KEM key.
//!
//! [`verify`] checks all of it against the root-signed policy. Nothing from
//! the server is trusted beyond what the policy's keys signed.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use huxley_agent_crypto::approval::{self, Approval, Check};
use huxley_agent_crypto::webauthn::CLI_ORIGIN;
use huxley_agent_crypto::{Label, Sealed, SignatureSuite, Signed, sha384};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

use crate::policy::Policy;

/// The largest task accepted (approvals carry ML-DSA-87 signatures).
pub const MAX_TASK_BYTES: usize = 900 * 1024;
/// The largest script source.
pub const MAX_SOURCE_BYTES: usize = 256 * 1024;
/// The longest a task may be valid for.
pub const MAX_VALIDITY_SECS: i64 = 7 * 24 * 3600;
/// Clock skew tolerated on `not_before`.
pub const SKEW_SECS: i64 = 300;

/// Dispatch suites this build verifies.
const DISPATCH_SUITES: &[SignatureSuite] = &[SignatureSuite::Ed25519MlDsa87];

/// What approving a script version means (§6.10.3.9): exactly this source,
/// these parameters, this script, run as this account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScriptStatement {
    /// `script`.
    pub kind: String,
    pub v: u32,
    /// The provider whose policy lists the approvers.
    pub provider_org_id: Uuid,
    /// The script's organization: the provider (any of its clients'
    /// devices) or one client (only its devices).
    pub org_id: Uuid,
    pub script_id: Uuid,
    pub key: String,
    pub name: String,
    /// `pwsh` or `python`.
    pub language: String,
    pub version: i32,
    /// `system` (root or SYSTEM); low-privilege accounts come later.
    pub run_as: String,
    /// base64url SHA-384 of the source's UTF-8 bytes.
    pub source_sha384: String,
    /// base64url SHA-384 of the parameter schema's JSON bytes.
    pub parameters_sha384: String,
    /// The secret slots the script declares: the only names a run's
    /// sealed secrets may carry. Left out when there are none, so a
    /// statement without slots has the same bytes as before slots existed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secrets: Vec<String>,
    /// The vault items each restricted slot may be filled from, by slot
    /// name (at most [`MAX_SECRET_ITEMS`] each, sorted). A slot left out
    /// takes any item the run's checks allow. Left out when no slot is
    /// restricted, so older statements keep their bytes.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub secret_items: BTreeMap<String, Vec<Uuid>>,
    /// The slots each client's approvers fill with a signed binding
    /// ([`BindingStatement`]): on a device, the item must be one a valid
    /// binding for the device's own organization names (or, if the slot is
    /// also in `secretItems`, one of those). Sorted. Left out when no slot
    /// is bound, so older statements keep their bytes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bound_secrets: Vec<String>,
}

/// The most vault items one secret slot may be restricted to.
pub const MAX_SECRET_ITEMS: usize = 20;

pub const BINDING_KIND: &str = "secret-binding";

/// What approving a secret binding means (sc-229): on `client_org_id`'s
/// devices, this script's `slot` is filled from this vault item, in every
/// version that declares the slot bound. Kept apart from script versions,
/// so adding a client is one binding, not a new version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BindingStatement {
    /// `secret-binding`.
    pub kind: String,
    pub v: u32,
    /// The provider whose policy lists the approvers.
    pub provider_org_id: Uuid,
    /// This binding (a new one after a revocation is a new statement).
    pub binding_id: Uuid,
    pub script_id: Uuid,
    pub slot: String,
    /// The organization whose devices it's for: a client, or the provider.
    pub client_org_id: Uuid,
    /// The vault item that fills the slot there.
    pub item_id: Uuid,
    /// Unix seconds when it was made.
    pub issued_at: i64,
}

/// A binding and its approvals, as a task carries it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SignedBinding {
    /// base64url of the binding statement's exact bytes.
    pub statement: String,
    #[cfg_attr(feature = "utoipa", schema(value_type = Vec<Object>))]
    pub approvals: Vec<Approval>,
}

pub const SCRIPT_KIND: &str = "script";
pub const ADHOC_KIND: &str = "adhoc";
/// The longest an ad-hoc approval may be valid for.
pub const MAX_ADHOC_SECS: i64 = 24 * 3600;
/// The most devices one ad-hoc approval may name.
pub const MAX_ADHOC_DEVICES: usize = 1000;
/// The largest ad-hoc parameters, as JSON.
pub const MAX_ADHOC_PARAMETERS_BYTES: usize = 64 * 1024;

/// What approving an ad-hoc run means (§6.10.3.4): exactly this source,
/// with exactly these parameters, on exactly these devices, as this
/// account, once, before it expires. A passkey tap per run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdHocStatement {
    /// `adhoc`.
    pub kind: String,
    pub v: u32,
    /// The provider whose policy lists the approvers.
    pub provider_org_id: Uuid,
    /// The organization whose devices run it (one client, or the provider).
    pub org_id: Uuid,
    /// The run, for the audit trail.
    pub run_id: Uuid,
    /// `pwsh` or `python`.
    pub language: String,
    pub run_as: String,
    /// base64url SHA-384 of the source's UTF-8 bytes.
    pub source_sha384: String,
    /// The parameters themselves (no schema: these values are approved).
    pub parameters: serde_json::Value,
    pub device_ids: Vec<Uuid>,
    pub issued_at: i64,
    pub expires_at: i64,
}

/// An approved statement of either kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Statement {
    Script(ScriptStatement),
    AdHoc(AdHocStatement),
}

impl Statement {
    pub fn language(&self) -> &str {
        match self {
            Self::Script(s) => &s.language,
            Self::AdHoc(s) => &s.language,
        }
    }

    pub fn source_sha384(&self) -> &str {
        match self {
            Self::Script(s) => &s.source_sha384,
            Self::AdHoc(s) => &s.source_sha384,
        }
    }

    /// For the local log.
    pub fn describe(&self) -> serde_json::Value {
        match self {
            Self::Script(s) => serde_json::json!({
                "kind": SCRIPT_KIND, "script": s.key, "scriptVersion": s.version,
            }),
            Self::AdHoc(s) => serde_json::json!({
                "kind": ADHOC_KIND, "runId": s.run_id,
            }),
        }
    }
}

/// Limits for one run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Limits {
    pub timeout_secs: u32,
    pub output_bytes: u32,
}

/// The dispatch-signed part of a task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Envelope {
    pub v: u32,
    pub task_id: Uuid,
    /// Single use; the core keeps it until `expires_at`.
    pub nonce: String,
    pub org_id: Uuid,
    pub device_id: Uuid,
    /// base64url [`approval::digest`] of the statement's bytes.
    pub statement: String,
    /// The run's parameters: data, never substituted into the source.
    pub parameters: serde_json::Value,
    pub not_before: i64,
    pub expires_at: i64,
    pub run_as: String,
    pub limits: Limits,
    /// base64url SHA-384 of the sealed secrets' JSON, when there are any.
    #[serde(default)]
    pub secrets_sha384: Option<String>,
    /// The vault item that filled each slot, by slot name, when the
    /// statement restricts which items may (`secretItems`): the device
    /// checks each against the approved list. Left out otherwise, so
    /// agents from before restrictions still read the envelope.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub secret_items: BTreeMap<String, Uuid>,
}

/// What the gateway hands a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Task {
    pub envelope: Signed,
    /// base64url of the statement's exact bytes.
    pub statement: String,
    pub approvals: Vec<Approval>,
    pub source: String,
    /// The parameter schema's exact JSON text.
    pub parameters_schema: String,
    #[serde(default)]
    pub secrets: Option<Sealed>,
    /// The signed bindings for the statement's bound slots, for this
    /// device's organization (at most one per bound slot). Left out when
    /// there are none, so older agents still read every other task.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bindings: Vec<SignedBinding>,
}

/// The device as the core knows it.
#[derive(Debug, Clone, Copy)]
pub struct Device {
    pub device_id: Uuid,
    pub org_id: Uuid,
    /// The installed ceiling allows scripts (the config's, which Huxley
    /// can't raise).
    pub scripts_allowed: bool,
    /// The installed ceiling allows ad-hoc scripts too (`scripts+adhoc`).
    pub adhoc_allowed: bool,
}

/// A task that passed every check.
#[derive(Debug, Clone)]
pub struct Verified {
    pub envelope: Envelope,
    pub statement: Statement,
    pub source: String,
    pub secrets: Option<Sealed>,
    /// The approvers whose approvals counted.
    pub approvers: Vec<Uuid>,
    /// The bindings that filled bound slots (checked).
    pub bindings: Vec<BindingStatement>,
    /// For an ad-hoc run: the key to remember until it expires, so the
    /// approval runs once (`seen` refuses it afterwards).
    pub single_use: Option<(String, i64)>,
}

/// Why a task was refused. Each is logged, and reported to the server.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Rejected {
    #[error("the task is malformed: {0}")]
    Malformed(String),
    #[error("no dispatch key in the policy signed the envelope")]
    Unsigned,
    #[error("the task is for another device or organization")]
    WrongDevice,
    #[error("the task isn't valid now")]
    NotNow,
    #[error("the task was already received (replay)")]
    Replay,
    #[error("the ceiling doesn't allow scripts on this device")]
    Ceiling,
    #[error("ad-hoc scripts aren't allowed on this device")]
    AdHocOff,
    #[error("the statement doesn't match the envelope or the script: {0}")]
    Statement(String),
    #[error("not enough valid approvals: {valid} of {required}")]
    Approvals { valid: u32, required: u32 },
    #[error("not enough approvals from the client's own approvers: {valid} of {required}")]
    ClientApprovals { valid: u32, required: u32 },
    #[error("the parameters don't fit the approved schema: {0}")]
    Parameters(String),
    #[error("the secrets don't match the envelope")]
    Secrets,
    #[error("the approved statement doesn't declare the secret {0:?}")]
    UndeclaredSecret(String),
    #[error("the task carries secrets, but the approved statement declares none")]
    NoSecretSlots,
    #[error("the vault item for the secret {0:?} isn't one the approved statement allows")]
    SecretItem(String),
    #[error("the binding for the secret {0:?} isn't valid here: {1}")]
    Binding(String, String),
    #[error("no valid binding for this organization names the vault item for the secret {0:?}")]
    Unbound(String),
}

fn b64_sha384(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(sha384(&[bytes]))
}

/// The ID a policy revokes an approval by: base64url SHA-384 of the
/// approval's JSON.
pub fn approval_id(approval: &Approval) -> String {
    b64_sha384(&serde_json::to_vec(approval).unwrap_or_default())
}

/// base64url SHA-384 of sealed secrets, as the envelope names them.
pub fn secrets_digest(sealed: &Sealed) -> String {
    b64_sha384(&serde_json::to_vec(sealed).unwrap_or_default())
}

/// Whether a ceiling name allows scripts.
fn allows_scripts(ceiling: &str) -> bool {
    matches!(ceiling, "scripts" | "scripts+adhoc")
}

impl Envelope {
    /// Signs the envelope with a dispatch key (the server does this).
    pub fn sign(&self, key: &huxley_agent_crypto::SigningKey) -> Result<Signed, Rejected> {
        let bytes = serde_json::to_vec(self).map_err(|e| Rejected::Malformed(e.to_string()))?;
        Signed::sign(Label::Envelope, &bytes, &[key])
            .map_err(|e| Rejected::Malformed(e.to_string()))
    }
}

/// The envelope's bytes, if one of the policy's live dispatch keys signed it.
fn dispatch_signed(signed: &Signed, policy: &Policy, now: i64) -> Result<Vec<u8>, Rejected> {
    policy
        .dispatch_keys
        .iter()
        .filter(|k| k.not_after > now)
        .find_map(|k| {
            signed
                .verify(Label::Envelope, &[&k.key], DISPATCH_SUITES)
                .ok()
        })
        .ok_or(Rejected::Unsigned)
}

/// Just a statement's kind, to know how to read the rest.
#[derive(Deserialize)]
struct Kind {
    kind: String,
}

/// Checks a task against the policy, for this device, at `now`.
/// `seen(nonce)` says whether the nonce was used already; the caller
/// records it once the task is accepted.
///
/// # Errors
/// The first check that fails.
#[allow(clippy::too_many_lines)] // the checks of §6.10.3.4, in order
pub fn verify(
    task: &Task,
    policy: &Policy,
    device: &Device,
    now: i64,
    seen: impl Fn(&str) -> bool,
) -> Result<Verified, Rejected> {
    // 1. Signed by a dispatch key the policy lists, before parsing.
    let bytes = dispatch_signed(&task.envelope, policy, now)?;
    if bytes.len() > MAX_TASK_BYTES {
        return Err(Rejected::Malformed("envelope too large".into()));
    }
    let envelope: Envelope =
        serde_json::from_slice(&bytes).map_err(|e| Rejected::Malformed(e.to_string()))?;
    if envelope.v != 1 {
        return Err(Rejected::Malformed(format!(
            "envelope version {}",
            envelope.v
        )));
    }
    // 2. This device.
    if envelope.device_id != device.device_id || envelope.org_id != device.org_id {
        return Err(Rejected::WrongDevice);
    }
    // 3. Now, and once.
    if now + SKEW_SECS < envelope.not_before
        || now >= envelope.expires_at
        || envelope.expires_at - envelope.not_before > MAX_VALIDITY_SECS
    {
        return Err(Rejected::NotNow);
    }
    if envelope.nonce.len() < 16 || envelope.nonce.len() > 128 {
        return Err(Rejected::Malformed("nonce".into()));
    }
    if seen(&envelope.nonce) {
        return Err(Rejected::Replay);
    }
    // 4. The ceiling: the installed one, and the policy's for this client.
    let policy_ceiling = policy
        .ceilings
        .per_client
        .get(&device.org_id)
        .unwrap_or(&policy.ceilings.default);
    if !device.scripts_allowed || !allows_scripts(policy_ceiling) {
        return Err(Rejected::Ceiling);
    }
    // 5. The statement: the one the envelope names, for this provider and
    // this device's organization, for exactly this source and schema.
    let statement_bytes = URL_SAFE_NO_PAD
        .decode(&task.statement)
        .map_err(|_| Rejected::Malformed("statement".into()))?;
    if URL_SAFE_NO_PAD.encode(approval::digest(&statement_bytes)) != envelope.statement {
        return Err(Rejected::Statement(
            "the envelope names another statement".into(),
        ));
    }
    let kind: Kind =
        serde_json::from_slice(&statement_bytes).map_err(|e| Rejected::Statement(e.to_string()))?;
    let (statement, cli_only, single_use) = match kind.kind.as_str() {
        SCRIPT_KIND => {
            let s = script_statement(&statement_bytes, task, &envelope, policy, device)?;
            let cli_only = policy.approvals.cli_only_scripts.contains(&s.script_id);
            (Statement::Script(s), cli_only, None)
        }
        ADHOC_KIND => {
            let s = adhoc_statement(&statement_bytes, task, &envelope, policy, device, now)?;
            let key = format!("adhoc:{}", envelope.statement);
            if seen(&key) {
                return Err(Rejected::Replay);
            }
            let expires = s.expires_at;
            (
                Statement::AdHoc(s),
                policy.approvals.cli_only_adhoc,
                Some((key, expires)),
            )
        }
        _ => return Err(Rejected::Statement("an unknown kind of statement".into())),
    };
    // 6. Approvals: distinct approvers the policy lists, not revoked, both
    // halves when the policy says so, from the CLI when it must be.
    let rules = &policy.approvals;
    let origins: Vec<&str> = rules.origins.iter().map(String::as_str).collect();
    let check = Check {
        rp_id: &rules.rp_id,
        origins: &origins,
        user_verification: true,
        require_post_quantum: rules.require_post_quantum,
    };
    let mut approvers: Vec<Uuid> = Vec::new();
    for a in &task.approvals {
        if a.statement != task.statement || policy.revoked_approvals.contains(&approval_id(a)) {
            continue;
        }
        let Some(approver) = policy.approvers.iter().find(|p| {
            p.client_org_id.is_none() && p.key.passkey.credential_id == a.assertion.credential_id
        }) else {
            continue;
        };
        let Ok(verified) = approval::verify(&approver.key, a, &check) else {
            continue;
        };
        if cli_only && verified.origin != CLI_ORIGIN {
            continue;
        }
        if !approvers.contains(&approver.id) {
            approvers.push(approver.id);
        }
    }
    let required = rules.quorum.default.max(1);
    let valid = u32::try_from(approvers.len()).unwrap_or(u32::MAX);
    if valid < required {
        return Err(Rejected::Approvals { valid, required });
    }
    // Co-approval: the client's own approvers, at the portal's relying
    // party, when the policy asks for them on this client's devices.
    if let Some(&client_required) = rules.client_quorum.get(&device.org_id)
        && client_required > 0
    {
        let client_valid = match &rules.client_rp {
            None => 0,
            Some(rp) => {
                let origins: Vec<&str> = rp.origins.iter().map(String::as_str).collect();
                let check = Check {
                    rp_id: &rp.rp_id,
                    origins: &origins,
                    user_verification: true,
                    require_post_quantum: rules.require_post_quantum,
                };
                let mut counted: Vec<Uuid> = Vec::new();
                for a in &task.approvals {
                    if a.statement != task.statement
                        || policy.revoked_approvals.contains(&approval_id(a))
                    {
                        continue;
                    }
                    let Some(approver) = policy.approvers.iter().find(|p| {
                        p.client_org_id == Some(device.org_id)
                            && p.key.passkey.credential_id == a.assertion.credential_id
                    }) else {
                        continue;
                    };
                    if approval::verify(&approver.key, a, &check).is_ok()
                        && !counted.contains(&approver.id)
                    {
                        counted.push(approver.id);
                    }
                }
                u32::try_from(counted.len()).unwrap_or(u32::MAX)
            }
        };
        if client_valid < client_required {
            return Err(Rejected::ClientApprovals {
                valid: client_valid,
                required: client_required,
            });
        }
    }
    // 7. Parameters fit the approved schema (ad-hoc: they're the approved
    // values themselves, checked above).
    if let Statement::Script(_) = statement {
        let schema: serde_json::Value = serde_json::from_str(&task.parameters_schema)
            .map_err(|e| Rejected::Parameters(e.to_string()))?;
        let validator =
            jsonschema::validator_for(&schema).map_err(|e| Rejected::Parameters(e.to_string()))?;
        if let Some(first) = validator.iter_errors(&envelope.parameters).next() {
            return Err(Rejected::Parameters(first.to_string()));
        }
    }
    // 8. Secrets are the ones the envelope names, or there are none; and
    // only a script whose approved statement declares slots gets any
    // (never an ad-hoc run). Their names are checked once they're opened
    // ([`check_secrets`]).
    match (&task.secrets, &envelope.secrets_sha384) {
        (None, None) => {}
        (Some(s), Some(d)) if secrets_digest(s) == *d => {}
        _ => return Err(Rejected::Secrets),
    }
    if task.secrets.is_some() && secret_slots(&statement).is_empty() {
        return Err(Rejected::NoSecretSlots);
    }
    // 9. Which vault items filled the slots, where the approvers limited
    // them: every restricted slot names one of its approved items, and
    // every bound slot one that a valid binding for this device's
    // organization names (or, if it's restricted too, one of those).
    let bound = check_bindings(task, &statement, policy, device, cli_only)?;
    check_secret_items(&statement, &envelope, task.secrets.is_some(), &bound)?;
    Ok(Verified {
        statement,
        source: task.source.clone(),
        secrets: task.secrets.clone(),
        approvers,
        bindings: bound,
        envelope,
        single_use,
    })
}

/// The secret slots a statement declares (none for ad-hoc runs).
pub fn secret_slots(statement: &Statement) -> &[String] {
    match statement {
        Statement::Script(s) => &s.secrets,
        Statement::AdHoc(_) => &[],
    }
}

/// The vault items the envelope says filled the slots, against the
/// statement's restrictions: none without secrets, only declared slots,
/// and each restricted slot filled from one of its approved items.
fn check_secret_items(
    statement: &Statement,
    envelope: &Envelope,
    has_secrets: bool,
    bound: &[BindingStatement],
) -> Result<(), Rejected> {
    let items = &envelope.secret_items;
    if !items.is_empty() && !has_secrets {
        return Err(Rejected::Secrets);
    }
    let slots = secret_slots(statement);
    if let Some(name) = items.keys().find(|k| !slots.contains(k)) {
        return Err(Rejected::UndeclaredSecret(name.clone()));
    }
    let Statement::Script(s) = statement else {
        return Ok(());
    };
    if !has_secrets {
        return Ok(());
    }
    for (slot, allowed) in &s.secret_items {
        if s.bound_secrets.contains(slot) {
            continue; // with the bound slots, below
        }
        if !items.get(slot).is_some_and(|id| allowed.contains(id)) {
            return Err(Rejected::SecretItem(slot.clone()));
        }
    }
    for slot in &s.bound_secrets {
        let Some(item) = items.get(slot) else {
            return Err(Rejected::Unbound(slot.clone()));
        };
        let listed = s.secret_items.get(slot).is_some_and(|l| l.contains(item));
        let binding = bound.iter().any(|b| b.slot == *slot && b.item_id == *item);
        if !listed && !binding {
            return Err(Rejected::Unbound(slot.clone()));
        }
    }
    Ok(())
}

/// Checks every binding a task carries: each for this script, one of its
/// bound slots and this device's organization, once per slot, approved by
/// enough approvers the policy authorises for that organization (the
/// provider's, or the organization's own), none revoked. Returns them.
fn check_bindings(
    task: &Task,
    statement: &Statement,
    policy: &Policy,
    device: &Device,
    cli_only: bool,
) -> Result<Vec<BindingStatement>, Rejected> {
    if task.bindings.is_empty() {
        return Ok(Vec::new());
    }
    let Statement::Script(script) = statement else {
        return Err(Rejected::Statement("an ad-hoc run has no bindings".into()));
    };
    let mut out: Vec<BindingStatement> = Vec::new();
    for signed in &task.bindings {
        let b = verify_binding(signed, script, policy, device, cli_only)?;
        if out.iter().any(|o| o.slot == b.slot) {
            return Err(Rejected::Binding(b.slot, "more than one binding".into()));
        }
        out.push(b);
    }
    Ok(out)
}

/// One binding: its statement, then its approvals against the policy.
///
/// # Errors
/// [`Rejected::Binding`] naming the slot (or `?` when the statement can't
/// be read) and why.
pub fn verify_binding(
    signed: &SignedBinding,
    script: &ScriptStatement,
    policy: &Policy,
    device: &Device,
    cli_only: bool,
) -> Result<BindingStatement, Rejected> {
    let unreadable = |why: &str| Rejected::Binding("?".into(), why.into());
    let bytes = URL_SAFE_NO_PAD
        .decode(&signed.statement)
        .map_err(|_| unreadable("not base64url"))?;
    if bytes.len() > approval::MAX_STATEMENT_BYTES {
        return Err(unreadable("too large"));
    }
    let b: BindingStatement =
        serde_json::from_slice(&bytes).map_err(|e| unreadable(&e.to_string()))?;
    let fail = |why: &str| Rejected::Binding(b.slot.clone(), why.into());
    if b.kind != BINDING_KIND || b.v != 1 {
        return Err(fail("not a binding statement"));
    }
    if b.provider_org_id != policy.org_id {
        return Err(fail("approved under another provider"));
    }
    if b.script_id != script.script_id || !script.bound_secrets.contains(&b.slot) {
        return Err(fail("for another script, or a slot it doesn't bind"));
    }
    if b.client_org_id != device.org_id {
        return Err(fail("for another organization's devices"));
    }
    let rules = &policy.approvals;
    let staff_origins: Vec<&str> = rules.origins.iter().map(String::as_str).collect();
    let staff = Check {
        rp_id: &rules.rp_id,
        origins: &staff_origins,
        user_verification: true,
        require_post_quantum: rules.require_post_quantum,
    };
    let client_origins: Vec<&str> = rules
        .client_rp
        .iter()
        .flat_map(|rp| rp.origins.iter().map(String::as_str))
        .collect();
    let client_check = rules.client_rp.as_ref().map(|rp| Check {
        rp_id: &rp.rp_id,
        origins: &client_origins,
        user_verification: true,
        require_post_quantum: rules.require_post_quantum,
    });
    let mut counted: Vec<Uuid> = Vec::new();
    let mut by_client: Vec<Uuid> = Vec::new();
    for a in &signed.approvals {
        if a.statement != signed.statement || policy.revoked_approvals.contains(&approval_id(a)) {
            continue;
        }
        // Only approvers authorised for this organization: the
        // provider's own, or this organization's.
        let Some(approver) = policy.approvers.iter().find(|p| {
            (p.client_org_id.is_none() || p.client_org_id == Some(device.org_id))
                && p.key.passkey.credential_id == a.assertion.credential_id
        }) else {
            continue;
        };
        let ok = if approver.client_org_id.is_none() {
            approval::verify(&approver.key, a, &staff)
                .is_ok_and(|v| !cli_only || v.origin == CLI_ORIGIN)
        } else {
            client_check
                .as_ref()
                .is_some_and(|c| approval::verify(&approver.key, a, c).is_ok())
        };
        if !ok || counted.contains(&approver.id) {
            continue;
        }
        counted.push(approver.id);
        if approver.client_org_id.is_some() {
            by_client.push(approver.id);
        }
    }
    let required = rules.quorum.default.max(1) as usize;
    if counted.len() < required {
        return Err(fail(&format!(
            "{} of {required} valid approvals",
            counted.len()
        )));
    }
    let client_required = rules
        .client_quorum
        .get(&device.org_id)
        .copied()
        .unwrap_or(0) as usize;
    if by_client.len() < client_required {
        return Err(fail(&format!(
            "{} of {client_required} approvals from the organization's own approvers",
            by_client.len()
        )));
    }
    Ok(b)
}

/// Checks opened secrets: a JSON object of strings, each named by one of
/// the approved statement's slots.
///
/// # Errors
/// [`Rejected::Secrets`] when they aren't an object of strings, or
/// [`Rejected::UndeclaredSecret`] naming the first one the statement
/// doesn't declare.
pub fn check_secrets(opened: &str, slots: &[String]) -> Result<(), Rejected> {
    let value: serde_json::Value = serde_json::from_str(opened).map_err(|_| Rejected::Secrets)?;
    let object = value.as_object().ok_or(Rejected::Secrets)?;
    for (name, value) in object {
        if !slots.contains(name) {
            return Err(Rejected::UndeclaredSecret(name.clone()));
        }
        if !value.is_string() {
            return Err(Rejected::Secrets);
        }
    }
    Ok(())
}

/// A script version's statement: for this provider and this device's
/// organization, for exactly this source and schema.
fn script_statement(
    bytes: &[u8],
    task: &Task,
    envelope: &Envelope,
    policy: &Policy,
    device: &Device,
) -> Result<ScriptStatement, Rejected> {
    let statement: ScriptStatement =
        serde_json::from_slice(bytes).map_err(|e| Rejected::Statement(e.to_string()))?;
    if statement.kind != SCRIPT_KIND || statement.v != 1 {
        return Err(Rejected::Statement("not a script statement".into()));
    }
    if statement.provider_org_id != policy.org_id {
        return Err(Rejected::Statement(
            "approved under another provider".into(),
        ));
    }
    if statement.org_id != policy.org_id && statement.org_id != device.org_id {
        return Err(Rejected::Statement(
            "the script belongs to another client".into(),
        ));
    }
    if statement.run_as != envelope.run_as {
        return Err(Rejected::Statement(
            "approved to run as another account".into(),
        ));
    }
    if task.source.len() > MAX_SOURCE_BYTES
        || b64_sha384(task.source.as_bytes()) != statement.source_sha384
    {
        return Err(Rejected::Statement(
            "the source isn't the approved source".into(),
        ));
    }
    if b64_sha384(task.parameters_schema.as_bytes()) != statement.parameters_sha384 {
        return Err(Rejected::Statement(
            "the parameter schema isn't the approved one".into(),
        ));
    }
    for (slot, items) in &statement.secret_items {
        if !statement.secrets.contains(slot) || items.is_empty() || items.len() > MAX_SECRET_ITEMS {
            return Err(Rejected::Statement(format!(
                "the allowed vault items for {slot:?} aren't valid"
            )));
        }
    }
    if let Some(slot) = statement
        .bound_secrets
        .iter()
        .find(|s| !statement.secrets.contains(s))
    {
        return Err(Rejected::Statement(format!(
            "the bound secret {slot:?} isn't declared"
        )));
    }
    Ok(statement)
}

/// An ad-hoc run's statement: allowed here at all (installed ceiling, the
/// policy, the client's own switch), then exactly this run on this device.
fn adhoc_statement(
    bytes: &[u8],
    task: &Task,
    envelope: &Envelope,
    policy: &Policy,
    device: &Device,
    now: i64,
) -> Result<AdHocStatement, Rejected> {
    let policy_ceiling = policy
        .ceilings
        .per_client
        .get(&device.org_id)
        .unwrap_or(&policy.ceilings.default);
    if !device.adhoc_allowed
        || policy_ceiling != "scripts+adhoc"
        || !policy.adhoc.enabled
        || policy.adhoc.per_client.get(&device.org_id) == Some(&false)
    {
        return Err(Rejected::AdHocOff);
    }
    let statement: AdHocStatement =
        serde_json::from_slice(bytes).map_err(|e| Rejected::Statement(e.to_string()))?;
    if statement.kind != ADHOC_KIND || statement.v != 1 {
        return Err(Rejected::Statement("not an ad-hoc statement".into()));
    }
    if statement.provider_org_id != policy.org_id {
        return Err(Rejected::Statement(
            "approved under another provider".into(),
        ));
    }
    if statement.org_id != device.org_id {
        return Err(Rejected::Statement(
            "approved for another organization's devices".into(),
        ));
    }
    if statement.device_ids.len() > MAX_ADHOC_DEVICES
        || !statement.device_ids.contains(&device.device_id)
    {
        return Err(Rejected::Statement("not approved for this device".into()));
    }
    if statement.expires_at - statement.issued_at > MAX_ADHOC_SECS
        || now >= statement.expires_at
        || envelope.expires_at > statement.expires_at
    {
        return Err(Rejected::Statement(
            "the approval has expired, or lasts too long".into(),
        ));
    }
    if statement.run_as != envelope.run_as {
        return Err(Rejected::Statement(
            "approved to run as another account".into(),
        ));
    }
    if task.source.len() > MAX_SOURCE_BYTES
        || b64_sha384(task.source.as_bytes()) != statement.source_sha384
    {
        return Err(Rejected::Statement(
            "the source isn't the approved source".into(),
        ));
    }
    if serde_json::to_vec(&statement.parameters).map_or(usize::MAX, |b| b.len())
        > MAX_ADHOC_PARAMETERS_BYTES
        || envelope.parameters != statement.parameters
    {
        return Err(Rejected::Parameters("not the approved parameters".into()));
    }
    if !task.parameters_schema.is_empty() {
        return Err(Rejected::Statement(
            "an ad-hoc run has no parameter schema".into(),
        ));
    }
    Ok(statement)
}
