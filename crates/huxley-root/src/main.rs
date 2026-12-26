//! `huxley-root`: make the org root under security keys, add keys, and
//! review and sign policies. Offline: it never touches the network.
//!
//!   huxley-root init --org <provider org id> --keys 2 --out root.json
//!   huxley-root show --root root.json
//!   huxley-root add-key --root root.json --label "spare"
//!   huxley-root sign --root root.json --state policy.json --out upload.json

use std::io::{BufRead as _, Write as _};
use std::path::PathBuf;

use clap::{Parser, Subcommand};
use huxley_root::{PolicyState, RootFile, SecurityKey};

#[derive(Debug, Parser)]
#[command(
    name = "huxley-root",
    version,
    about = "The Huxley Agent's org root, offline"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Make a new root, wrapped under each security key in turn.
    Init {
        /// The provider organization's id in Huxley.
        #[arg(long)]
        org: uuid::Uuid,
        /// How many security keys to enrol (at least 2).
        #[arg(long, default_value_t = 2)]
        keys: usize,
        #[arg(long)]
        out: PathBuf,
    },
    /// Print the root's public key (to register in Huxley) and fingerprint.
    Show {
        #[arg(long)]
        root: PathBuf,
    },
    /// Wrap the root under another security key.
    AddKey {
        #[arg(long)]
        root: PathBuf,
        #[arg(long)]
        label: String,
    },
    /// Sign the agent update repository's root (huxley agent release
    /// root-draft writes the draft).
    TufSign {
        #[arg(long)]
        root: PathBuf,
        #[arg(long)]
        draft: PathBuf,
        /// A root already signed by another root (a rotation), to add to.
        #[arg(long)]
        signed: Option<PathBuf>,
        #[arg(long)]
        out: PathBuf,
    },
    /// Review a client's tunnel allowlist draft (ADR-151) and sign it.
    TunnelSign {
        #[arg(long)]
        root: PathBuf,
        /// The JSON from GET /api/v1/agents/tunnels/allowlists/{orgId}.
        #[arg(long)]
        state: PathBuf,
        /// Where to write the body for POST /api/v1/agents/tunnels/allowlists.
        #[arg(long)]
        out: PathBuf,
    },
    /// Review the draft policy against the current one, and sign it.
    Sign {
        #[arg(long)]
        root: PathBuf,
        /// The JSON from GET /api/v1/agents/policy?orgId=….
        #[arg(long)]
        state: PathBuf,
        /// For a rotation: the next root's file (it signs too).
        #[arg(long)]
        next_root: Option<PathBuf>,
        /// Where to write the body for POST /api/v1/agents/policy.
        #[arg(long)]
        out: PathBuf,
    },
}

fn read_line(prompt: &str) -> anyhow::Result<String> {
    eprint!("{prompt}");
    std::io::stderr().flush()?;
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    Ok(line.trim().to_owned())
}

#[cfg(feature = "fido2")]
fn security_key() -> anyhow::Result<Box<dyn SecurityKey>> {
    let pin = read_line("Security key PIN: ")?;
    Ok(Box::new(huxley_root::fido2::UsbKey::new(pin)))
}

#[cfg(not(feature = "fido2"))]
fn security_key() -> anyhow::Result<Box<dyn SecurityKey>> {
    anyhow::bail!("this build has no security-key support (build with --features fido2)")
}

fn load(path: &PathBuf) -> anyhow::Result<RootFile> {
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}

fn grouped(fp: &str) -> String {
    fp.parse::<huxley_agent_crypto::Fingerprint>()
        .map_or_default(|f| f.grouped_hex())
}

#[allow(clippy::too_many_lines)] // one arm per command
fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::Init { org, keys, out } => {
            anyhow::ensure!(!out.exists(), "{} exists already", out.display());
            let mut devices: Vec<(String, Box<dyn SecurityKey>)> = Vec::new();
            for i in 1..=keys {
                let label = read_line(&format!(
                    "Name for security key {i} (e.g. \"office safe\"): "
                ))?;
                read_line(&format!("Insert security key {i} and press Enter... "))?;
                devices.push((label, security_key()?));
            }
            let root = huxley_root::init(
                org,
                devices
                    .iter_mut()
                    .map(|(l, k)| (l.clone(), k.as_mut() as &mut dyn SecurityKey)),
            )?;
            std::fs::write(&out, serde_json::to_vec_pretty(&root)?)?;
            println!(
                "Wrote {}. Back it up: it's useless without a security key.",
                out.display()
            );
            println!(
                "Register this public key under the organization in Huxley:\n\n  {}\n",
                root.public_key
            );
            println!(
                "Fingerprint (compare on each device with `huxley-agent status`):\n\n  {}",
                grouped(&root.fingerprint)
            );
        }
        Command::TufSign {
            root: path,
            draft,
            signed,
            out,
        } => {
            let root = load(&path)?;
            let draft: huxley_agent_proto::update::Root =
                serde_json::from_slice(&std::fs::read(&draft)?)?;
            println!("Update repository root:\n");
            for line in huxley_root::tuf_summary(&draft) {
                println!("{line}");
            }
            println!();
            if read_line("Type \"sign\" to sign this root: ")? != "sign" {
                anyhow::bail!("not signed");
            }
            let existing = match signed {
                Some(p) => Some(serde_json::from_slice(&std::fs::read(p)?)?),
                None => None,
            };
            let mut key = security_key()?;
            let signing = huxley_root::unlock(&root, key.as_mut())?;
            eprintln!("Signing (SLH-DSA takes a few seconds)...");
            let signed = huxley_root::tuf_sign(&signing, &draft, existing)?;
            std::fs::write(&out, serde_json::to_vec_pretty(&signed)?)?;
            println!(
                "Wrote {}: add it with huxley agent release root-add.",
                out.display()
            );
        }
        Command::Show { root } => {
            let root = load(&root)?;
            println!("organization: {}", root.org_id);
            println!("public key:   {}", root.public_key);
            println!("fingerprint:  {}", grouped(&root.fingerprint));
            for k in &root.keys {
                println!("security key: {}", k.label);
            }
        }
        Command::AddKey { root: path, label } => {
            let mut root = load(&path)?;
            read_line("Insert an enrolled security key and press Enter... ")?;
            let mut existing = security_key()?;
            let signing = huxley_root::unlock(&root, existing.as_mut())?;
            drop(signing);
            read_line(&format!(
                "Insert the new security key \"{label}\" and press Enter... "
            ))?;
            let mut new = security_key()?;
            huxley_root::add_key(&mut root, existing.as_mut(), new.as_mut(), &label)?;
            std::fs::write(&path, serde_json::to_vec_pretty(&root)?)?;
            println!("Added \"{label}\" ({} security keys).", root.keys.len());
        }
        Command::Sign {
            root,
            state,
            next_root,
            out,
        } => sign(&root, &state, next_root.as_ref(), &out)?,
        Command::TunnelSign { root, state, out } => {
            let root = load(&root)?;
            let state: huxley_root::TunnelAllowlistState =
                serde_json::from_slice(&std::fs::read(state)?)?;
            let draft = state
                .draft
                .ok_or_else(|| anyhow::anyhow!("the state has no draft"))?;
            let current = match &state.current {
                Some(signed) => Some(
                    huxley_agent_proto::tunnels::PushedAllowlist::verify(
                        signed,
                        &root.public()?,
                        draft.org_id,
                        None,
                    )
                    .map_err(|e| anyhow::anyhow!("the current allowlist doesn't verify: {e}"))?,
                ),
                None => None,
            };
            println!("Tunnel allowlist (root {}):\n", grouped(&root.fingerprint));
            for line in
                huxley_root::tunnel_diff(current.as_ref(), &draft, state.org_name.as_deref())
            {
                println!("{line}");
            }
            println!();
            if read_line("Type \"sign\" to sign this allowlist: ")? != "sign" {
                anyhow::bail!("not signed");
            }
            let mut key = security_key()?;
            let signing = huxley_root::unlock(&root, key.as_mut())?;
            eprintln!("Signing (SLH-DSA takes a few seconds)...");
            let upload = huxley_root::tunnel_sign(&root, &signing, &draft, state.current.as_ref())?;
            std::fs::write(&out, serde_json::to_vec_pretty(&upload)?)?;
            println!(
                "Wrote {}: POST it to /api/v1/agents/tunnels/allowlists.",
                out.display()
            );
        }
    }
    Ok(())
}

/// Reviews the draft against the current policy and signs it.
fn sign(
    path: &PathBuf,
    state: &PathBuf,
    next_root: Option<&PathBuf>,
    out: &PathBuf,
) -> anyhow::Result<()> {
    let root = load(path)?;
    let state: PolicyState = serde_json::from_slice(&std::fs::read(state)?)?;
    let draft = state
        .draft
        .ok_or_else(|| anyhow::anyhow!("the state has no draft"))?;
    // The current policy, checked against this root before trusting
    // it as the baseline of the diff.
    let current = match &state.current {
        Some(signed) => Some(
            huxley_agent_proto::policy::Policy::verify(signed, &root.public()?, None)
                .map_err(|e| anyhow::anyhow!("the current policy doesn't verify: {e}"))?
                .0,
        ),
        None => None,
    };
    println!(
        "Policy for {} (root {}):\n",
        draft.org_id,
        grouped(&root.fingerprint)
    );
    for line in huxley_root::diff(current.as_ref(), &draft) {
        println!("{line}");
    }
    println!();
    if read_line("Type \"sign\" to sign this policy: ")? != "sign" {
        anyhow::bail!("not signed");
    }
    let mut key = security_key()?;
    let signing = huxley_root::unlock(&root, key.as_mut())?;
    let next = match next_root {
        Some(p) => {
            let next_file = load(p)?;
            read_line("Insert a security key for the NEXT root and press Enter... ")?;
            let mut next_key = security_key()?;
            Some(huxley_root::unlock(&next_file, next_key.as_mut())?)
        }
        None => None,
    };
    eprintln!("Signing (SLH-DSA takes a few seconds)...");
    let upload = huxley_root::sign(&root, &signing, &draft, next.as_ref())?;
    std::fs::write(out, serde_json::to_vec_pretty(&upload)?)?;
    println!("Wrote {}: POST it to /api/v1/agents/policy.", out.display());
    Ok(())
}
