//! `huxley agent approve`: approving a script version, an ad-hoc run or a
//! secret binding from the command line, with a security key (design
//! §6.10.3.9).
//!
//! It doesn't trust the server's page for what it shows. It fetches the
//! statement, checks the source (and the parameter schema, or the ad-hoc
//! run's parameters and devices) against the hashes in it, and shows them.
//! Then it computes the digest itself and talks to the security key over
//! CTAP2. The key signs a `clientDataJSON` at the `huxley-cli:` origin,
//! which a browser can't produce, so a policy can require CLI approvals.
//! The same touch releases the key's `hmac-secret` (the WebAuthn PRF the
//! browser used at enrolment), which unlocks the approver's ML-DSA-87 key
//! for the post-quantum half.

use std::fmt::Write as _;
use std::io::{BufRead as _, Write as _};

use anyhow::{Context as _, bail, ensure};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use clap::{Args, Subcommand};
use huxley_agent_crypto::approval::{self, Approval, ApproverPqKey};
use huxley_agent_crypto::webauthn::{self, Assertion};
use huxley_agent_crypto::wrap::{self, Purpose, Wrapped};
use huxley_agent_proto::task::{AdHocStatement, BindingStatement, ScriptStatement};
use serde_json::{Value as Json, json};
use uuid::Uuid;

#[derive(Debug, Args)]
pub struct ApproveArgs {
    /// The Huxley server, e.g. `https://huxley.example.com`.
    #[arg(long, env = "HUXLEY_SERVER")]
    server: String,
    /// An API token (Settings → Profile → API tokens). It only carries the
    /// approval: the security key makes it.
    #[arg(long, env = "HUXLEY_TOKEN", hide_env_values = true)]
    token: String,
    #[command(subcommand)]
    target: Target,
}

#[derive(Debug, Subcommand)]
pub enum Target {
    /// A script version, for every run of it.
    Script {
        script_id: Uuid,
        #[arg(long)]
        version: i32,
    },
    /// An ad-hoc run, for that run only.
    Adhoc { run_id: Uuid },
    /// A secret binding: which vault item fills a script's bound secret on
    /// one client's devices.
    Binding { binding_id: Uuid },
}

/// A security key's answer over CTAP2.
#[derive(Debug)]
pub struct KeyAssertion {
    pub authenticator_data: Vec<u8>,
    pub signature: Vec<u8>,
    /// The `hmac-secret` output for the salt asked for.
    pub hmac_secret: [u8; 32],
}

/// A security key that signs the hash of a `clientDataJSON` with user
/// verification and returns its `hmac-secret` in the same touch.
pub trait SecurityKey {
    fn assert(
        &mut self,
        rp_id: &str,
        credential_id: &[u8],
        client_data_json: &[u8],
        hmac_salt: &[u8; 32],
    ) -> anyhow::Result<KeyAssertion>;
}

/// What approving needs from the server, after it's been checked.
#[derive(Debug, Clone)]
pub struct ToApprove {
    pub statement: Vec<u8>,
    pub rp_id: String,
    /// The PRF input the approver's key was wrapped under (browser side).
    pub prf_salt: Vec<u8>,
    pub credential_id: String,
    pub wrapped_seed: Wrapped,
}

/// One touch: the security key signs the statement's digest at the CLI
/// origin and releases the secret that unlocks the ML-DSA-87 key, which
/// signs too.
pub fn approve_with(target: &ToApprove, key: &mut dyn SecurityKey) -> anyhow::Result<Approval> {
    let digest = approval::digest(&target.statement);
    let client_data = webauthn::cli_client_data(&digest);
    let credential = URL_SAFE_NO_PAD
        .decode(&target.credential_id)
        .context("the approver's credential ID isn't base64url")?;
    let touched = key.assert(
        &target.rp_id,
        &credential,
        &client_data,
        &webauthn::prf_hmac_salt(&target.prf_salt),
    )?;
    let seed = wrap::unwrap(&touched.hmac_secret, Purpose::ApproverKey, &target.wrapped_seed)
        .map_err(|_| {
            anyhow::anyhow!(
                "this security key doesn't unlock your approver key: approve with the key you enrolled with"
            )
        })?;
    let pq = ApproverPqKey::from_seed(&seed)?;
    Ok(Approval {
        statement: URL_SAFE_NO_PAD.encode(&target.statement),
        assertion: Assertion {
            credential_id: target.credential_id.clone(),
            authenticator_data: URL_SAFE_NO_PAD.encode(&touched.authenticator_data),
            client_data_json: URL_SAFE_NO_PAD.encode(&client_data),
            signature: URL_SAFE_NO_PAD.encode(&touched.signature),
        },
        ml_dsa_87: Some(pq.sign(&target.statement)?),
    })
}

fn sha384_b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(huxley_agent_crypto::sha384(&[bytes]))
}

/// Checks a script version's statement against the source and schema the
/// server sent, and says what it is.
pub fn check_script(
    statement: &[u8],
    script_id: Uuid,
    version: i32,
    source: &str,
    parameters: &Json,
    item_names: &std::collections::BTreeMap<Uuid, String>,
) -> anyhow::Result<(ScriptStatement, String)> {
    let s: ScriptStatement = serde_json::from_slice(statement)
        .context("the server sent something that isn't a script statement")?;
    ensure!(
        s.kind == huxley_agent_proto::task::SCRIPT_KIND
            && s.script_id == script_id
            && s.version == version,
        "the statement is for another script or version"
    );
    ensure!(
        sha384_b64(source.as_bytes()) == s.source_sha384,
        "the source the server sent isn't the one in the statement"
    );
    ensure!(
        sha384_b64(&serde_json::to_vec(parameters)?) == s.parameters_sha384,
        "the parameter schema the server sent isn't the one in the statement"
    );
    let mut secrets = if s.secrets.is_empty() {
        "Secret slots: none".to_owned()
    } else {
        format!(
            "Secret slots (filled from the vault at run time): {}",
            s.secrets.join(", ")
        )
    };
    // The approved restriction is the items' IDs; their names (from the
    // server, when you can see them) are only a reminder of what they are.
    for (slot, items) in &s.secret_items {
        let _ = write!(secrets, "\n  {slot} may only be filled from:");
        for id in items {
            let _ = match item_names.get(id) {
                Some(name) => write!(secrets, "\n    {name} ({id})"),
                None => write!(secrets, "\n    vault item {id}"),
            };
        }
    }
    for slot in &s.bound_secrets {
        let _ = write!(
            secrets,
            "\n  {slot} is filled on each client's devices from that client's signed binding"
        );
        if s.secret_items.contains_key(slot) {
            secrets.push_str(" (or one of the items above, where there's none)");
        }
    }
    let summary = format!(
        "Script {} ({}), version {}, {} as {}\nSource SHA-384 {}\n{}\n\n{}\n\nParameter schema:\n{}",
        s.name,
        s.key,
        s.version,
        s.language,
        s.run_as,
        s.source_sha384,
        secrets,
        source,
        serde_json::to_string_pretty(parameters)?
    );
    Ok((s, summary))
}

/// Checks an ad-hoc run's statement against the source the server sent,
/// and says what it is, with the devices' names.
pub fn check_adhoc(
    statement: &[u8],
    run_id: Uuid,
    source: &str,
    hostnames: &[(Uuid, String)],
) -> anyhow::Result<(AdHocStatement, String)> {
    let s: AdHocStatement = serde_json::from_slice(statement)
        .context("the server sent something that isn't an ad-hoc statement")?;
    ensure!(
        s.kind == huxley_agent_proto::task::ADHOC_KIND && s.run_id == run_id,
        "the statement is for another run"
    );
    ensure!(
        sha384_b64(source.as_bytes()) == s.source_sha384,
        "the source the server sent isn't the one in the statement"
    );
    let devices: Vec<String> = s
        .device_ids
        .iter()
        .map(|id| {
            hostnames
                .iter()
                .find(|(d, _)| d == id)
                .map_or_else(|| id.to_string(), |(_, h)| format!("{h} ({id})"))
        })
        .collect();
    let expires = time::OffsetDateTime::from_unix_timestamp(s.expires_at)
        .map(|t| t.to_string())
        .unwrap_or_default();
    let summary = format!(
        "Ad-hoc run {}, {} as {}, once, before {}\nOn {} device(s): {}\nSource SHA-384 {}\n\n{}\n\nParameters:\n{}",
        s.run_id,
        s.language,
        s.run_as,
        expires,
        devices.len(),
        devices.join(", "),
        s.source_sha384,
        source,
        serde_json::to_string_pretty(&s.parameters)?
    );
    Ok((s, summary))
}

/// Checks a binding's statement against the binding asked for, and says
/// what it is. The names (from the server) are only reminders: the IDs are
/// what's signed.
pub fn check_binding(
    statement: &[u8],
    binding_id: Uuid,
    names: &Json,
) -> anyhow::Result<(BindingStatement, String)> {
    let s: BindingStatement = serde_json::from_slice(statement)
        .context("the server sent something that isn't a binding statement")?;
    ensure!(
        s.kind == huxley_agent_proto::task::BINDING_KIND && s.binding_id == binding_id,
        "the statement is for another binding"
    );
    let name = |field: &str| names[field].as_str().unwrap_or("?").to_owned();
    let summary = format!(
        "Secret binding {}\nScript {} ({})\nSecret {}\nOn the devices of {} ({})\nFilled from the vault item {} ({})\n\nIt holds for every version of the script that binds this secret, until it's revoked or replaced.",
        s.binding_id,
        name("scriptName"),
        s.script_id,
        s.slot,
        name("orgName"),
        s.client_org_id,
        name("itemName"),
        s.item_id,
    );
    Ok((s, summary))
}

struct Client {
    http: reqwest::Client,
    server: String,
    token: String,
}

impl Client {
    async fn get(&self, path: &str) -> anyhow::Result<Json> {
        let res = self
            .http
            .get(format!("{}{path}", self.server))
            .bearer_auth(&self.token)
            .send()
            .await
            .with_context(|| format!("couldn't reach {}", self.server))?;
        let status = res.status();
        let body: Json = res.json().await.unwrap_or(Json::Null);
        if !status.is_success() {
            bail!("{status}: {}", problem(&body));
        }
        Ok(body)
    }

    async fn post(&self, path: &str, body: &Json) -> anyhow::Result<Json> {
        let res = self
            .http
            .post(format!("{}{path}", self.server))
            .bearer_auth(&self.token)
            .json(body)
            .send()
            .await
            .with_context(|| format!("couldn't reach {}", self.server))?;
        let status = res.status();
        let body: Json = res.json().await.unwrap_or(Json::Null);
        if !status.is_success() {
            bail!("{status}: {}", problem(&body));
        }
        Ok(body)
    }
}

fn problem(body: &Json) -> String {
    body["detail"]
        .as_str()
        .or_else(|| body["title"].as_str())
        .unwrap_or("the server refused")
        .to_owned()
}

fn read_line(prompt: &str) -> anyhow::Result<String> {
    eprint!("{prompt}");
    std::io::stderr().flush()?;
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    Ok(line.trim().to_owned())
}

fn approver(state: &Json) -> anyhow::Result<(String, Wrapped)> {
    let me = state.get("me").filter(|m| !m.is_null()).ok_or_else(|| {
        anyhow::anyhow!(
            "you aren't an approver at this provider: enrol in Settings → Huxley Agent first"
        )
    })?;
    Ok((
        me["credentialId"]
            .as_str()
            .context("no credential ID")?
            .to_owned(),
        serde_json::from_value(me["wrappedSeed"].clone()).context("no wrapped key")?,
    ))
}

fn b64_field(v: &Json, what: &str) -> anyhow::Result<Vec<u8>> {
    URL_SAFE_NO_PAD
        .decode(v.as_str().with_context(|| format!("no {what}"))?)
        .with_context(|| format!("{what} isn't base64url"))
}

#[cfg(feature = "fido2")]
fn security_key() -> anyhow::Result<Box<dyn SecurityKey>> {
    let pin = read_line("Security key PIN: ")?;
    Ok(Box::new(fido2::UsbKey::new(pin)))
}

#[cfg(not(feature = "fido2"))]
fn security_key() -> anyhow::Result<Box<dyn SecurityKey>> {
    bail!("this build has no security-key support (build huxley-server with --features fido2)")
}

/// The names of the vault items a statement restricts its slots to, as
/// "name · organization", for those the caller can see.
async fn vault_item_names(
    client: &Client,
    statement: &[u8],
) -> std::collections::BTreeMap<Uuid, String> {
    let mut names = std::collections::BTreeMap::new();
    let Ok(s) = serde_json::from_slice::<ScriptStatement>(statement) else {
        return names;
    };
    for id in s.secret_items.values().flatten() {
        if names.contains_key(id) {
            continue;
        }
        if let Ok(item) = client.get(&format!("/api/v1/vault/items/{id}")).await
            && let (Some(name), Some(org)) = (item["name"].as_str(), item["orgName"].as_str())
        {
            names.insert(*id, format!("{name} · {org}"));
        }
    }
    names
}

/// What approving an ad-hoc run takes: its approval state (with the
/// statement where a script's is), a summary to show, and where to post.
async fn adhoc_target(client: &Client, run_id: Uuid) -> anyhow::Result<(Json, String, String)> {
    let state = client
        .get(&format!("/api/v1/agents/adhoc/{run_id}"))
        .await?;
    let devices = client
        .get("/api/v1/agents/devices")
        .await
        .unwrap_or(Json::Null);
    let hostnames: Vec<(Uuid, String)> = devices
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|d| {
                    Some((
                        d["id"].as_str()?.parse().ok()?,
                        d["hostname"].as_str()?.to_owned(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let statement = b64_field(&state["run"]["statement"], "statement")?;
    let (_, summary) = check_adhoc(
        &statement,
        run_id,
        state["run"]["source"].as_str().unwrap_or_default(),
        &hostnames,
    )?;
    // The approval state's fields, where the script's are.
    let mut flat = state.clone();
    flat["statementBytes"] = state["run"]["statement"].clone();
    Ok((
        flat,
        summary,
        format!("/api/v1/agents/adhoc/{run_id}/approve"),
    ))
}

pub async fn run(args: ApproveArgs) -> anyhow::Result<()> {
    let client = Client {
        http: reqwest::Client::builder().build()?,
        server: args.server.trim_end_matches('/').to_owned(),
        token: args.token,
    };
    let (state, summary, path) = match args.target {
        Target::Script { script_id, version } => {
            let state = client
                .get(&format!(
                    "/api/v1/agents/approvals/scripts/{script_id}/versions/{version}"
                ))
                .await?;
            let source = client
                .get(&format!("/api/v1/scripts/{script_id}/versions/{version}"))
                .await?;
            let statement = b64_field(&state["statementBytes"], "statement")?;
            let item_names = vault_item_names(&client, &statement).await;
            let (_, summary) = check_script(
                &statement,
                script_id,
                version,
                source["source"].as_str().unwrap_or_default(),
                &source["parameters"],
                &item_names,
            )?;
            (
                state,
                summary,
                format!("/api/v1/agents/approvals/scripts/{script_id}/versions/{version}"),
            )
        }
        Target::Adhoc { run_id } => adhoc_target(&client, run_id).await?,
        Target::Binding { binding_id } => {
            let state = client
                .get(&format!("/api/v1/agents/bindings/{binding_id}"))
                .await?;
            let statement = b64_field(&state["binding"]["statementBytes"], "statement")?;
            let (_, summary) = check_binding(&statement, binding_id, &state["binding"])?;
            let mut flat = state.clone();
            flat["statementBytes"] = state["binding"]["statementBytes"].clone();
            (
                flat,
                summary,
                format!("/api/v1/agents/bindings/{binding_id}/approve"),
            )
        }
    };
    let (credential_id, wrapped_seed) = approver(&state)?;
    let target = ToApprove {
        statement: b64_field(&state["statementBytes"], "statement")?,
        rp_id: state["rpId"]
            .as_str()
            .context("no relying party")?
            .to_owned(),
        prf_salt: b64_field(&state["prfSalt"], "PRF salt")?,
        credential_id,
        wrapped_seed,
    };
    println!("{summary}\n");
    println!(
        "Statement digest {}",
        URL_SAFE_NO_PAD.encode(approval::digest(&target.statement))
    );
    let answer = read_line("\nType `approve` to sign this with your security key: ")?;
    ensure!(answer == "approve", "not approved; nothing was signed");
    let mut key = security_key()?;
    let approval = approve_with(&target, key.as_mut())?;
    let done = client.post(&path, &json!({ "approval": approval })).await?;
    if done["run"]["status"] == "dispatched" {
        println!("Approved. That completed the approvals: it's on its way to the devices.");
    } else if done["status"] == "active" {
        println!("Approved. That completed the approvals: runs use this binding from now on.");
    } else {
        println!("Approved.");
    }
    Ok(())
}

#[cfg(feature = "fido2")]
mod fido2 {
    //! A FIDO2 security key over USB HID (CTAP2): the PIN for user
    //! verification, a touch for presence.
    use ctap_hid_fido2::fidokey::GetAssertionArgsBuilder;
    use ctap_hid_fido2::fidokey::get_assertion::get_assertion_params::Extension;
    use ctap_hid_fido2::{FidoKeyHidFactory, LibCfg};

    pub struct UsbKey {
        pin: zeroize::Zeroizing<String>,
    }

    impl std::fmt::Debug for UsbKey {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("UsbKey").finish_non_exhaustive()
        }
    }

    impl UsbKey {
        pub fn new(pin: String) -> Self {
            Self {
                pin: zeroize::Zeroizing::new(pin),
            }
        }
    }

    impl super::SecurityKey for UsbKey {
        fn assert(
            &mut self,
            rp_id: &str,
            credential_id: &[u8],
            client_data_json: &[u8],
            hmac_salt: &[u8; 32],
        ) -> anyhow::Result<super::KeyAssertion> {
            eprintln!("Touch your security key...");
            let device = FidoKeyHidFactory::create(&LibCfg::init())
                .map_err(|e| anyhow::anyhow!("no security key found: {e}"))?;
            // The library hashes what it's given as the challenge with
            // SHA-256: given the clientDataJSON, that's its hash, as CTAP2
            // expects.
            let args = GetAssertionArgsBuilder::new(rp_id, client_data_json)
                .pin(&self.pin)
                .credential_id(credential_id)
                .extensions(&[Extension::HmacSecret(Some(*hmac_salt))])
                .build();
            let assertions = device
                .get_assertion_with_args(&args)
                .map_err(|e| anyhow::anyhow!("the security key refused: {e}"))?;
            let a = assertions
                .into_iter()
                .next()
                .ok_or_else(|| anyhow::anyhow!("the security key returned nothing"))?;
            let hmac_secret = a
                .extensions
                .iter()
                .find_map(|e| match e {
                    Extension::HmacSecret(Some(s)) => Some(*s),
                    _ => None,
                })
                .ok_or_else(|| {
                    anyhow::anyhow!("the security key returned no hmac-secret (PRF): it can't unlock an approver key")
                })?;
            Ok(super::KeyAssertion {
                authenticator_data: a.auth_data,
                signature: a.signature,
                hmac_secret,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use huxley_agent_crypto::approval::{ApproverKey, Check};
    use huxley_agent_crypto::webauthn::testing::{SoftPasskey, UP_UV};

    const RP: &str = "huxley.example.com";

    /// A software security key: an ES256 passkey and a fixed secret.
    struct SoftKey {
        passkey: SoftPasskey,
        secret: [u8; 32],
        salt_seen: Option<[u8; 32]>,
    }

    impl SecurityKey for SoftKey {
        fn assert(
            &mut self,
            rp_id: &str,
            credential_id: &[u8],
            client_data_json: &[u8],
            hmac_salt: &[u8; 32],
        ) -> anyhow::Result<KeyAssertion> {
            ensure!(
                credential_id == self.passkey.id.as_slice(),
                "not this key's credential"
            );
            self.salt_seen = Some(*hmac_salt);
            let (authenticator_data, signature) =
                self.passkey
                    .sign_client_data(rp_id, client_data_json, UP_UV);
            Ok(KeyAssertion {
                authenticator_data,
                signature,
                hmac_secret: self.secret,
            })
        }
    }

    #[test]
    fn a_cli_approval_verifies_at_the_cli_origin_with_both_halves() {
        let passkey = SoftPasskey::new();
        let credential = passkey.credential();
        let (pq, seed) = ApproverPqKey::generate().unwrap();
        // At enrolment the browser wrapped the seed under the PRF output.
        let secret = [7u8; 32];
        let wrapped = wrap::wrap(
            &secret,
            Purpose::ApproverKey,
            &credential.credential_id,
            &seed[..],
        )
        .unwrap();
        let statement = br#"{"kind":"script"}"#.to_vec();
        let prf_salt = wrap::prf_salt(Purpose::ApproverKey).to_vec();
        let mut key = SoftKey {
            passkey,
            secret,
            salt_seen: None,
        };
        let approval = approve_with(
            &ToApprove {
                statement: statement.clone(),
                rp_id: RP.into(),
                prf_salt: prf_salt.clone(),
                credential_id: credential.credential_id.clone(),
                wrapped_seed: wrapped.clone(),
            },
            &mut key,
        )
        .unwrap();
        // The key was asked for the browser's PRF, as hmac-secret.
        assert_eq!(key.salt_seen, Some(webauthn::prf_hmac_salt(&prf_salt)));
        let approver = ApproverKey {
            passkey: credential.clone(),
            ml_dsa_87: Some(pq.public()),
        };
        let check = |origins: &[&str]| {
            approval::verify(
                &approver,
                &approval,
                &Check {
                    rp_id: RP,
                    origins,
                    user_verification: true,
                    require_post_quantum: true,
                },
            )
        };
        let verified = check(&[webauthn::CLI_ORIGIN]).unwrap();
        assert_eq!(verified.origin, webauthn::CLI_ORIGIN);
        assert!(verified.post_quantum);
        // A policy that allows only the browser doesn't take it.
        assert!(check(&["https://huxley.example.com"]).is_err());

        // Another key's secret doesn't unlock the approver key.
        let mut wrong = SoftKey {
            passkey: SoftPasskey::new(),
            secret: [9u8; 32],
            salt_seen: None,
        };
        let other = approve_with(
            &ToApprove {
                statement,
                rp_id: RP.into(),
                prf_salt,
                credential_id: URL_SAFE_NO_PAD.encode(&wrong.passkey.id),
                wrapped_seed: wrapped,
            },
            &mut wrong,
        );
        assert!(other.is_err());
    }

    #[test]
    fn what_the_server_sends_must_match_the_statement() {
        let source = "Get-PSDrive";
        let schema = json!({ "type": "object" });
        let script_id = Uuid::now_v7();
        let statement = ScriptStatement {
            kind: "script".into(),
            v: 1,
            provider_org_id: Uuid::now_v7(),
            org_id: Uuid::now_v7(),
            script_id,
            key: "drives".into(),
            name: "Drives".into(),
            language: "pwsh".into(),
            version: 2,
            run_as: "system".into(),
            source_sha384: sha384_b64(source.as_bytes()),
            parameters_sha384: sha384_b64(&serde_json::to_vec(&schema).unwrap()),
            secrets: vec![],
            secret_items: std::collections::BTreeMap::new(),
            bound_secrets: Vec::new(),
        };
        let none = std::collections::BTreeMap::new();
        let bytes = serde_json::to_vec(&statement).unwrap();
        let (_, summary) = check_script(&bytes, script_id, 2, source, &schema, &none).unwrap();
        assert!(summary.contains("Get-PSDrive") && summary.contains("version 2"));
        assert!(summary.contains("Secret slots: none"));
        // A swapped source, schema, version or script is refused.
        assert!(check_script(&bytes, script_id, 2, "Format-Volume", &schema, &none).is_err());
        assert!(check_script(&bytes, script_id, 2, source, &json!({}), &none).is_err());
        assert!(check_script(&bytes, script_id, 3, source, &schema, &none).is_err());
        assert!(check_script(&bytes, Uuid::now_v7(), 2, source, &schema, &none).is_err());

        // A restricted slot lists its allowed items, by name where known.
        let (known, unknown) = (Uuid::now_v7(), Uuid::now_v7());
        let mut restricted = statement.clone();
        restricted.secrets = vec!["api_key".into()];
        restricted.secret_items = [("api_key".to_owned(), vec![known, unknown])].into();
        let bytes = serde_json::to_vec(&restricted).unwrap();
        let names = [(known, "Acme API · Acme".to_owned())].into();
        let (_, summary) = check_script(&bytes, script_id, 2, source, &schema, &names).unwrap();
        assert!(summary.contains("api_key may only be filled from:"));
        assert!(summary.contains(&format!("Acme API · Acme ({known})")));
        assert!(summary.contains(&format!("vault item {unknown}")));
        // A bound slot says it's filled per client.
        restricted.bound_secrets = vec!["api_key".into()];
        let bytes = serde_json::to_vec(&restricted).unwrap();
        let (_, summary) = check_script(&bytes, script_id, 2, source, &schema, &names).unwrap();
        assert!(summary.contains("api_key is filled on each client's devices"));

        // A binding, with the server's names as reminders.
        let binding = BindingStatement {
            kind: "secret-binding".into(),
            v: 1,
            provider_org_id: Uuid::now_v7(),
            binding_id: Uuid::now_v7(),
            script_id,
            slot: "api_key".into(),
            client_org_id: Uuid::now_v7(),
            item_id: known,
            issued_at: 0,
        };
        let bytes = serde_json::to_vec(&binding).unwrap();
        let names = json!({ "scriptName": "Drives", "orgName": "Acme", "itemName": "Acme API" });
        let (_, summary) = check_binding(&bytes, binding.binding_id, &names).unwrap();
        assert!(summary.contains("Secret api_key") && summary.contains("Acme API"));
        assert!(summary.contains(&known.to_string()));
        assert!(check_binding(&bytes, Uuid::now_v7(), &names).is_err());
        assert!(check_binding(br#"{"kind":"script"}"#, binding.binding_id, &names).is_err());

        let device = Uuid::now_v7();
        let run_id = Uuid::now_v7();
        let adhoc = AdHocStatement {
            kind: "adhoc".into(),
            v: 1,
            provider_org_id: Uuid::now_v7(),
            org_id: Uuid::now_v7(),
            run_id,
            language: "python".into(),
            run_as: "system".into(),
            source_sha384: sha384_b64(b"print(1)"),
            parameters: json!({ "n": 1 }),
            device_ids: vec![device],
            issued_at: 0,
            expires_at: 3600,
        };
        let bytes = serde_json::to_vec(&adhoc).unwrap();
        let (_, summary) =
            check_adhoc(&bytes, run_id, "print(1)", &[(device, "pc-1".into())]).unwrap();
        assert!(summary.contains("pc-1") && summary.contains("\"n\": 1"));
        assert!(check_adhoc(&bytes, run_id, "print(2)", &[]).is_err());
        assert!(check_adhoc(&bytes, Uuid::now_v7(), "print(1)", &[]).is_err());
    }
}
