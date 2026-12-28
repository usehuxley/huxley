//! The core checks tasks itself (§6.10.3.4): against the policy it holds,
//! this device, its installed ceiling and the nonces it has seen. Each
//! verdict goes into the local audit log.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use huxley_agent::config::AgentConfig;
use huxley_agent::core::Core;
use huxley_agent::ipc::{Request, Response};
use huxley_agent::state::{State, Store};
use huxley_agent_crypto::approval::{Approval, ApproverKey, ApproverPqKey, digest};
use huxley_agent_crypto::webauthn::testing::{SoftPasskey, UP_UV};
use huxley_agent_crypto::{SignatureSuite, SigningKey, sha384};
use huxley_agent_proto::policy::{
    AdHoc, ApprovalRules, Approver, Ceilings, DispatchKey, Policy, Quorum, Suites,
};
use huxley_agent_proto::task::{
    AdHocStatement, BindingStatement, Envelope, Limits, ScriptStatement, SignedBinding, Task,
};
use uuid::Uuid;

const RP: &str = "huxley.example.com";
const ORIGIN: &str = "https://huxley.example.com";
const SOURCE: &str = "Get-Date";
const SCHEMA: &str = r#"{"type":"object"}"#;

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn config(dir: &std::path::Path, ceiling: &str, root: &SigningKey) -> AgentConfig {
    let ca = rcgen::generate_simple_self_signed(vec!["localhost".into()])
        .unwrap()
        .cert
        .pem();
    AgentConfig::parse(&format!(
        "gateway = \"127.0.0.1:1\"\nserver_name = \"localhost\"\nenrollment_token = \"t\"\n\
         ceiling = \"{ceiling}\"\nroot_key = \"{}\"\nstate_dir = \"{}\"\nsocket = \"{}\"\nca_pem = \"\"\"\n{ca}\"\"\"\n",
        root.public().to_text(),
        dir.join("state").display(),
        dir.join("run/core.sock").display(),
    ))
    .unwrap()
}

struct Setup {
    core: Core,
    dir: tempfile::TempDir,
    task: Task,
    /// The same approval in another envelope (a new nonce and task ID).
    again: Task,
}

#[allow(clippy::too_many_lines)] // builds the whole world a task lives in
async fn setup(ceiling: &str) -> Setup {
    setup_with(ceiling, false).await
}

async fn setup_with(ceiling: &str, adhoc: bool) -> Setup {
    setup_full(ceiling, adhoc, &[], None).await
}

/// A script declaring `slots`, its task carrying `secrets` (JSON) sealed
/// to the device.
async fn setup_full(ceiling: &str, adhoc: bool, slots: &[&str], secrets: Option<&str>) -> Setup {
    setup_items(ceiling, adhoc, slots, secrets, &[], &[]).await
}

/// As [`setup_full`], the first slot limited to `allowed` vault items (when
/// there are any) and the envelope naming `named` as the items used.
async fn setup_items(
    ceiling: &str,
    adhoc: bool,
    slots: &[&str],
    secrets: Option<&str>,
    allowed: &[Uuid],
    named: &[(&str, Uuid)],
) -> Setup {
    setup_bound(ceiling, adhoc, slots, secrets, allowed, named, None).await
}

/// As [`setup_items`]; with `bound`, the first slot is bound per client
/// and the task carries a binding, signed by the approver, of that slot
/// on this device's organization to the item `bound` names.
#[allow(clippy::too_many_lines)] // builds the whole world a task lives in
async fn setup_bound(
    ceiling: &str,
    adhoc: bool,
    slots: &[&str],
    secrets: Option<&str>,
    allowed: &[Uuid],
    named: &[(&str, Uuid)],
    bound: Option<Uuid>,
) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let provider = Uuid::now_v7();
    let device_id = Uuid::now_v7();
    let root = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
    let dispatch = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
    let passkey = SoftPasskey::new();
    let (pq, _) = ApproverPqKey::generate().unwrap();
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let policy = Policy {
        version: 1,
        org_id: provider,
        root: root.public(),
        next_root: None,
        issued_at: now,
        suites: Suites::default(),
        dispatch_keys: vec![DispatchKey {
            key: dispatch.public(),
            not_after: now + 86_400,
        }],
        approvers: vec![Approver {
            id: Uuid::now_v7(),
            name: "Approver".into(),
            key: ApproverKey {
                passkey: passkey.credential(),
                ml_dsa_87: Some(pq.public()),
            },
            client_org_id: None,
        }],
        approvals: ApprovalRules {
            require_post_quantum: true,
            origins: vec![ORIGIN.into()],
            rp_id: RP.into(),
            quorum: Quorum::default(),
            cli_only_scripts: Vec::new(),
            cli_only_adhoc: false,
            client_quorum: std::collections::BTreeMap::new(),
            client_rp: None,
        },
        revoked_approvals: Vec::new(),
        ceilings: Ceilings::default(),
        adhoc: AdHoc {
            enabled: adhoc,
            ..AdHoc::default()
        },
        discovery: huxley_agent_proto::policy::Discovery::default(),
    };
    let script_id = Uuid::now_v7();
    let script = serde_json::to_vec(&ScriptStatement {
        kind: "script".into(),
        v: 1,
        provider_org_id: provider,
        org_id: provider,
        script_id,
        key: "date".into(),
        name: "Date".into(),
        language: "pwsh".into(),
        version: 1,
        run_as: "system".into(),
        source_sha384: b64(&sha384(&[SOURCE.as_bytes()])),
        parameters_sha384: b64(&sha384(&[SCHEMA.as_bytes()])),
        secrets: slots.iter().map(|s| (*s).to_owned()).collect(),
        secret_items: if allowed.is_empty() {
            std::collections::BTreeMap::new()
        } else {
            [(slots[0].to_owned(), allowed.to_vec())].into()
        },
        bound_secrets: if bound.is_some() {
            vec![slots[0].to_owned()]
        } else {
            Vec::new()
        },
    })
    .unwrap();
    let statement = if adhoc {
        serde_json::to_vec(&AdHocStatement {
            kind: "adhoc".into(),
            v: 1,
            provider_org_id: provider,
            org_id: provider,
            run_id: Uuid::now_v7(),
            language: "pwsh".into(),
            run_as: "system".into(),
            source_sha384: b64(&sha384(&[SOURCE.as_bytes()])),
            parameters: serde_json::json!({}),
            device_ids: vec![device_id],
            issued_at: now - 5,
            expires_at: now + 900,
        })
        .unwrap()
    } else {
        script
    };
    let task_id = Uuid::now_v7();
    let config = config(dir.path(), ceiling, &root);
    let store = Store::open(&config.state_dir).unwrap();
    let sealed = secrets.map(|plain| {
        store
            .kem_key()
            .unwrap()
            .public()
            .unwrap()
            .seal(plain.as_bytes(), task_id.as_bytes())
            .unwrap()
    });
    let envelope = Envelope {
        v: 1,
        task_id,
        nonce: "nonce-0123456789abcdef".into(),
        org_id: provider,
        device_id,
        statement: b64(&digest(&statement)),
        parameters: serde_json::json!({}),
        not_before: now - 5,
        expires_at: now + 600,
        run_as: "system".into(),
        limits: Limits {
            timeout_secs: 60,
            output_bytes: 65_536,
        },
        secrets_sha384: sealed
            .as_ref()
            .map(huxley_agent_proto::task::secrets_digest),
        secret_items: named.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect(),
    };
    let task = Task {
        envelope: envelope.sign(&dispatch).unwrap(),
        statement: b64(&statement),
        approvals: vec![Approval {
            statement: b64(&statement),
            assertion: passkey.assert(RP, ORIGIN, &digest(&statement), UP_UV),
            ml_dsa_87: Some(pq.sign(&statement).unwrap()),
        }],
        source: SOURCE.into(),
        parameters_schema: if adhoc { String::new() } else { SCHEMA.into() },
        secrets: sealed,
        bindings: bound
            .map(|item| {
                let bytes = serde_json::to_vec(&BindingStatement {
                    kind: "secret-binding".into(),
                    v: 1,
                    provider_org_id: provider,
                    binding_id: Uuid::now_v7(),
                    script_id,
                    slot: slots[0].to_owned(),
                    client_org_id: provider,
                    item_id: item,
                    issued_at: now - 60,
                })
                .unwrap();
                SignedBinding {
                    statement: b64(&bytes),
                    approvals: vec![Approval {
                        statement: b64(&bytes),
                        assertion: passkey.assert(RP, ORIGIN, &digest(&bytes), UP_UV),
                        ml_dsa_87: Some(pq.sign(&bytes).unwrap()),
                    }],
                }
            })
            .into_iter()
            .collect(),
    };
    let again = Task {
        envelope: Envelope {
            task_id: Uuid::now_v7(),
            nonce: "nonce-another-0123456789".into(),
            ..envelope
        }
        .sign(&dispatch)
        .unwrap(),
        ..task.clone()
    };
    // An enrolled device of the provider (enrolment is tested elsewhere).
    store
        .save(&State {
            device_id: Some(device_id),
            org_id: Some(provider),
            status: Some("active".into()),
            ..State::default()
        })
        .unwrap();
    let core = Core::open(config).unwrap();
    let signed = serde_json::to_string(&policy.sign(&[&root]).unwrap()).unwrap();
    assert!(matches!(
        core.handle(Request::Policy {
            signed_json: signed
        })
        .await,
        Response::Ok
    ));
    Setup {
        core,
        dir,
        task,
        again,
    }
}

async fn send(core: &Core, task: &Task) -> Response {
    core.handle(Request::Task {
        task_json: serde_json::to_string(task).unwrap(),
    })
    .await
}

#[tokio::test]
async fn the_core_accepts_a_task_once_and_logs_it() {
    let s = setup("scripts").await;
    let id = match send(&s.core, &s.task).await {
        Response::TaskAccepted { task_id } => task_id,
        other => panic!("refused: {other:?}"),
    };
    // Replayed, it's refused.
    let Response::TaskRejected { reason, .. } = send(&s.core, &s.task).await else {
        panic!("a replay was accepted");
    };
    assert!(reason.contains("replay"), "{reason}");
    // A swapped source is refused.
    let mut swapped = s.task.clone();
    swapped.source = "Remove-Item C:\\ -Recurse".into();
    assert!(matches!(
        send(&s.core, &swapped).await,
        Response::TaskRejected { .. }
    ));
    // The audit log has the verdicts, and its chain holds.
    let log = std::fs::read_to_string(s.dir.path().join("state/audit.log")).unwrap();
    assert!(log.contains("task.accepted") && log.contains(&id.to_string()));
    assert_eq!(log.matches("task.rejected").count(), 2);
    huxley_agent::audit::verify(&s.dir.path().join("state/audit.log")).unwrap();
}

#[tokio::test]
async fn an_inventory_only_device_refuses_every_task() {
    let s = setup("inventory").await;
    let Response::TaskRejected { reason, .. } = send(&s.core, &s.task).await else {
        panic!("an inventory-only device accepted a task");
    };
    assert!(reason.contains("ceiling"), "{reason}");
}

#[tokio::test]
async fn an_adhoc_approval_runs_once_even_in_a_new_envelope() {
    let s = setup_with("scripts+adhoc", true).await;
    assert!(matches!(
        send(&s.core, &s.task).await,
        Response::TaskAccepted { .. }
    ));
    // The server can't run it again with a fresh envelope.
    let Response::TaskRejected { reason, .. } = send(&s.core, &s.again).await else {
        panic!("an ad-hoc approval ran twice");
    };
    assert!(reason.contains("replay"), "{reason}");
    let log = std::fs::read_to_string(s.dir.path().join("state/audit.log")).unwrap();
    assert!(log.contains(r#""kind":"adhoc""#), "{log}");
}

#[tokio::test]
async fn a_script_version_runs_again_in_a_new_envelope() {
    let s = setup("scripts").await;
    for task in [&s.task, &s.again] {
        assert!(matches!(
            send(&s.core, task).await,
            Response::TaskAccepted { .. }
        ));
    }
}

#[tokio::test]
async fn a_device_installed_for_scripts_only_refuses_adhoc_runs() {
    let s = setup_with("scripts", true).await;
    let Response::TaskRejected { reason, .. } = send(&s.core, &s.task).await else {
        panic!("a scripts-only device ran an ad-hoc script");
    };
    assert!(reason.contains("ad-hoc"), "{reason}");
}

/// The next run the core hands the exec process.
async fn next_run(core: &Core) -> huxley_agent::ipc::ExecResponse {
    core.handle_exec(huxley_agent::ipc::ExecRequest::NextRun)
        .await
}

#[tokio::test]
async fn declared_secrets_reach_the_run() {
    let s = setup_full(
        "scripts",
        false,
        &["api_key"],
        Some(r#"{"api_key":"hunter2"}"#),
    )
    .await;
    assert!(matches!(
        send(&s.core, &s.task).await,
        Response::TaskAccepted { .. }
    ));
    let huxley_agent::ipc::ExecResponse::Run { job } = next_run(&s.core).await else {
        panic!("no run");
    };
    assert_eq!(job.secrets.as_deref(), Some(r#"{"api_key":"hunter2"}"#));
}

#[tokio::test]
async fn a_secret_the_approval_doesnt_declare_is_refused() {
    // The server (or anyone with the dispatch key) slips in a second one.
    let s = setup_full(
        "scripts",
        false,
        &["api_key"],
        Some(r#"{"api_key":"hunter2","domain_admin":"letmein"}"#),
    )
    .await;
    // The names are sealed, so the core can only check them once opened.
    let Response::TaskAccepted { task_id } = send(&s.core, &s.task).await else {
        panic!("refused before it was opened");
    };
    assert!(matches!(
        next_run(&s.core).await,
        huxley_agent::ipc::ExecResponse::Idle
    ));
    let state = Store::open(&s.dir.path().join("state"))
        .unwrap()
        .load()
        .unwrap();
    let report = state
        .reports
        .iter()
        .rev()
        .find(|r| r.task_id == task_id)
        .unwrap();
    assert_eq!(report.status, "rejected");
    assert!(report.reason.contains("domain_admin"), "{}", report.reason);
    let log = std::fs::read_to_string(s.dir.path().join("state/audit.log")).unwrap();
    assert!(
        log.contains("domain_admin") && !log.contains("letmein"),
        "{log}"
    );
}

#[tokio::test]
async fn secrets_for_a_script_without_slots_are_refused() {
    let s = setup_full("scripts", false, &[], Some(r#"{"api_key":"hunter2"}"#)).await;
    let Response::TaskRejected { reason, .. } = send(&s.core, &s.task).await else {
        panic!("accepted secrets no slot declares");
    };
    assert!(reason.contains("declares none"), "{reason}");
}

#[tokio::test]
async fn secrets_that_dont_match_the_envelopes_digest_are_refused() {
    let s = setup_full(
        "scripts",
        false,
        &["api_key"],
        Some(r#"{"api_key":"hunter2"}"#),
    )
    .await;
    let mut swapped = s.task.clone();
    let other = Store::open(&s.dir.path().join("state"))
        .unwrap()
        .kem_key()
        .unwrap()
        .public()
        .unwrap()
        .seal(br#"{"api_key":"other"}"#, b"x")
        .unwrap();
    swapped.secrets = Some(other);
    let Response::TaskRejected { reason, .. } = send(&s.core, &swapped).await else {
        panic!("accepted secrets the envelope doesn't name");
    };
    assert!(reason.contains("secrets don't match"), "{reason}");
}

#[tokio::test]
async fn a_secret_from_an_allowed_item_reaches_the_run() {
    let item = Uuid::now_v7();
    let s = setup_items(
        "scripts",
        false,
        &["api_key"],
        Some(r#"{"api_key":"hunter2"}"#),
        &[Uuid::now_v7(), item],
        &[("api_key", item)],
    )
    .await;
    assert!(matches!(
        send(&s.core, &s.task).await,
        Response::TaskAccepted { .. }
    ));
    let huxley_agent::ipc::ExecResponse::Run { job } = next_run(&s.core).await else {
        panic!("no run");
    };
    assert_eq!(job.secrets.as_deref(), Some(r#"{"api_key":"hunter2"}"#));
}

#[tokio::test]
async fn a_secret_from_an_item_the_approval_doesnt_allow_is_rejected() {
    // Another item, or none named: refused, and nothing is opened.
    for named in [vec![("api_key", Uuid::now_v7())], vec![]] {
        let s = setup_items(
            "scripts",
            false,
            &["api_key"],
            Some(r#"{"api_key":"hunter2"}"#),
            &[Uuid::now_v7()],
            &named,
        )
        .await;
        let Response::TaskRejected { task_id, reason } = send(&s.core, &s.task).await else {
            panic!("accepted a secret from an item the approval doesn't allow");
        };
        assert!(reason.contains("api_key"), "{reason}");
        let state = Store::open(&s.dir.path().join("state"))
            .unwrap()
            .load()
            .unwrap();
        let report = state
            .reports
            .iter()
            .rev()
            .find(|r| Some(r.task_id) == task_id)
            .unwrap();
        assert_eq!(report.status, "rejected");
        let log = std::fs::read_to_string(s.dir.path().join("state/audit.log")).unwrap();
        assert!(
            log.contains("isn't one the approved statement allows") && !log.contains("hunter2"),
            "{log}"
        );
    }
}

#[tokio::test]
async fn a_secret_from_the_item_a_binding_names_reaches_the_run() {
    let item = Uuid::now_v7();
    let s = setup_bound(
        "scripts",
        false,
        &["api_key"],
        Some(r#"{"api_key":"hunter2"}"#),
        &[],
        &[("api_key", item)],
        Some(item),
    )
    .await;
    assert!(matches!(
        send(&s.core, &s.task).await,
        Response::TaskAccepted { .. }
    ));
    let huxley_agent::ipc::ExecResponse::Run { job } = next_run(&s.core).await else {
        panic!("no run");
    };
    assert_eq!(job.secrets.as_deref(), Some(r#"{"api_key":"hunter2"}"#));
    // The log names the binding that filled the slot.
    let log = std::fs::read_to_string(s.dir.path().join("state/audit.log")).unwrap();
    assert!(log.contains(r#""bindings":{"api_key":"#), "{log}");
}

#[tokio::test]
async fn a_bound_secret_without_a_binding_for_its_item_is_rejected() {
    let item = Uuid::now_v7();
    let s = setup_bound(
        "scripts",
        false,
        &["api_key"],
        Some(r#"{"api_key":"hunter2"}"#),
        &[],
        &[("api_key", Uuid::now_v7())],
        Some(item),
    )
    .await;
    let Response::TaskRejected { reason, .. } = send(&s.core, &s.task).await else {
        panic!("accepted a bound secret from an item no binding names");
    };
    assert!(reason.contains("api_key"), "{reason}");
    let log = std::fs::read_to_string(s.dir.path().join("state/audit.log")).unwrap();
    assert!(
        log.contains("no valid binding") && !log.contains("hunter2"),
        "{log}"
    );
    // Without the binding at all.
    let s = setup_bound(
        "scripts",
        false,
        &["api_key"],
        Some(r#"{"api_key":"hunter2"}"#),
        &[],
        &[("api_key", item)],
        Some(item),
    )
    .await;
    let mut unbound = s.task.clone();
    unbound.bindings.clear();
    assert!(matches!(
        send(&s.core, &unbound).await,
        Response::TaskRejected { .. }
    ));
}
