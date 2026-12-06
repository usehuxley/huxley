//! `huxley admin`: one-off administrative commands.

use std::io::BufRead as _;

use anyhow::{Context as _, bail};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use clap::Subcommand;
use huxley_core::{Actor, RequestContext, Via};
use huxley_db::audit::{self, AuditRecord, ChainStatus};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::json;

use crate::config::Config;

#[derive(Debug, Subcommand)]
pub enum AdminCommand {
    /// Set up a new instance: create the root organization and the first user.
    /// Applies migrations first. Fails if the instance is already set up.
    Bootstrap {
        /// Name of the owning company (the root organization). The setup
        /// wizard asks for it again.
        #[arg(long, default_value = "My Company")]
        org_name: String,
        /// Email of the first user.
        #[arg(long)]
        email: String,
        /// Display name of the first user (default: the email's local part).
        /// The setup wizard asks for it again.
        #[arg(long)]
        name: Option<String>,
        /// Read the password from the first line of stdin. Without this, a
        /// random password is generated and printed once.
        #[arg(long)]
        password_stdin: bool,
        /// Feature modules to turn on: `automation` (none: automation engine
        /// only), `service-desk`, or `full`. Modules can be changed later.
        #[arg(long, default_value = "automation")]
        preset: String,
        /// Mark first-run setup complete, so the first sign-in doesn't open
        /// the setup wizard (for automated installs and tests). Without it,
        /// the first owner to sign in sets their name and a new password,
        /// the company name, modules and packs.
        #[arg(long)]
        skip_setup: bool,
    },
    /// Create a local user.
    CreateUser {
        #[arg(long)]
        email: String,
        #[arg(long)]
        name: String,
        /// Read the password from the first line of stdin. Without this, a
        /// random password is generated and printed once.
        #[arg(long)]
        password_stdin: bool,
        /// Also grant the Owner role at the root organization. Use this to
        /// recover access if no owner can sign in.
        #[arg(long)]
        owner: bool,
    },
    /// How the instance sends its own email (ADR-121): show it, set SMTP or
    /// Microsoft Graph, or send a test message. The first-run wizard and
    /// Settings → Email do the same; this is for automated installs.
    #[command(subcommand)]
    Email(EmailCommand),
    /// Recompute the audit log hash chain and report whether it is intact.
    /// Exits non-zero if any record was altered or removed.
    VerifyAudit,
    /// Print a new random key-encryption key for `crypto.kek`. Needs no
    /// database or configuration.
    GenerateKek,
    /// Before restoring a backup into a new PostgreSQL server: create the
    /// roles Huxley's grants refer to (`pg_dump` doesn't carry them). Run it
    /// against the empty target database, then `pg_restore`.
    PrepareRestore,
    /// After restoring: check migrations, the application role, the
    /// key-encryption keys, the audit chain, and that every file the
    /// database refers to is in object storage. Exits non-zero on a problem.
    VerifyRestore {
        /// Check this many files of each kind, chosen at random, instead of
        /// all of them (for large instances).
        #[arg(long)]
        sample: Option<i64>,
    },
    /// Re-wrap every data key under the active key-encryption key. Run after
    /// rotating `crypto.kek` (with the old key in `crypto.retired_keks`) or
    /// moving to a key service (`crypto.active`); once it succeeds the retired
    /// keys can be removed.
    RewrapKeys {
        /// Also re-wrap keys already under the active key-encryption key, e.g.
        /// to move them to a new key version after rotating it in Vault.
        #[arg(long)]
        all: bool,
    },
    /// List the script runners' CAs: when each was made, expires, and stops
    /// being trusted. Prints the trusted ones as a PEM bundle with `--pem`.
    RunnerCa {
        #[arg(long)]
        pem: bool,
    },
    /// Make a new runner CA now (it also rotates by itself every year). The
    /// old one stays trusted for a year, so runners switch when they renew.
    RotateRunnerCa {
        /// Stop trusting the old CAs at once, e.g. if a CA key may have
        /// leaked. Every Huxley-enrolled runner must then enrol again.
        #[arg(long)]
        retire_previous: bool,
    },
    /// Create (or reset the password of) the agent gateway's database login:
    /// a member of `huxley_agent_gateway` and nothing else. Reads the
    /// password from stdin, or `--password-file`. Needs a database user
    /// with CREATEROLE.
    AgentGatewayLogin {
        /// The login's name, e.g. `huxley_gateway`.
        #[arg(long, default_value = "huxley_gateway")]
        name: String,
        /// Read the password from this file instead of stdin.
        #[arg(long)]
        password_file: Option<std::path::PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
pub enum EmailCommand {
    /// Print the saved settings (never the password or secret).
    Show,
    /// Send through an SMTP server.
    Smtp {
        #[arg(long)]
        host: String,
        #[arg(long, default_value_t = 587)]
        port: u16,
        /// `starttls` (usually port 587), `tls` (usually 465), or `none`
        /// (only for a relay on your own network).
        #[arg(long, default_value = "starttls")]
        security: String,
        /// Leave out for a server that takes mail without a login.
        #[arg(long)]
        username: Option<String>,
        /// Read the password from the first line of stdin.
        #[arg(long)]
        password_stdin: bool,
        /// The From address, e.g. `Huxley <huxley@example.com>`.
        #[arg(long)]
        from: String,
    },
    /// Send through Microsoft Graph with an Entra app registration that has
    /// the Mail.Send application permission.
    Graph {
        #[arg(long)]
        tenant_id: String,
        #[arg(long)]
        client_id: String,
        /// Read the client secret from the first line of stdin (required).
        #[arg(long)]
        client_secret_stdin: bool,
        /// The mailbox to send as, e.g. `Huxley <huxley@example.com>`.
        #[arg(long)]
        from: String,
        /// Another Microsoft cloud's Graph URL.
        #[arg(long)]
        graph_url: Option<String>,
        /// Another Microsoft cloud's sign-in URL.
        #[arg(long)]
        login_url: Option<String>,
    },
    /// Send a test message with the saved settings.
    Test {
        #[arg(long)]
        to: String,
    },
}

fn stdin_line(what: &str) -> anyhow::Result<String> {
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut line)
        .with_context(|| format!("failed to read the {what} from stdin"))?;
    Ok(line.trim_end_matches(['\r', '\n']).to_owned())
}

fn show_email(saved: Option<&huxley_auth::system_email::Stored>) {
    use huxley_auth::system_email::Settings;
    let Some(s) = saved else {
        println!("Email isn't set up.");
        return;
    };
    println!("From:      {}", s.from);
    match &s.settings {
        Settings::Smtp(m) => {
            println!("Transport: SMTP {}:{} ({:?})", m.host, m.port, m.security);
            if !m.username.is_empty() {
                println!("Username:  {}", m.username);
            }
        }
        Settings::Graph(g) => {
            println!("Transport: Microsoft Graph");
            println!("Tenant:    {}", g.tenant_id);
            println!("Client ID: {}", g.client_id);
        }
    }
    println!("Secret:    {}", if s.has_secret { "saved" } else { "none" });
    println!("Updated:   {}", s.updated_at);
}

async fn email(
    config: &Config,
    db_config: &huxley_db::DatabaseConfig,
    command: EmailCommand,
) -> anyhow::Result<()> {
    use huxley_auth::system_email::{Change, GraphSettings, Settings, SmtpSettings};
    let db = huxley_db::connect(db_config)?;
    let crypto = huxley_crypto::Crypto::new(db.clone(), config.crypto.key_ring()?);
    let auth = huxley_auth::AuthService::new(db, config.auth.clone(), crypto);
    let change = match command {
        EmailCommand::Show => {
            show_email(auth.email_settings().await?.as_ref());
            return Ok(());
        }
        EmailCommand::Test { to } => {
            let Some(s) = auth.email_settings().await? else {
                bail!("email isn't set up");
            };
            auth.test_email_settings(
                Change {
                    from: s.from,
                    settings: s.settings,
                    secret: None,
                },
                &to,
            )
            .await?;
            println!("Sent a test message to {to}.");
            return Ok(());
        }
        EmailCommand::Smtp {
            host,
            port,
            security,
            username,
            password_stdin,
            from,
        } => {
            let security = match security.to_ascii_lowercase().as_str() {
                "starttls" => huxley_email::SmtpSecurity::StartTls,
                "tls" => huxley_email::SmtpSecurity::Tls,
                "none" => huxley_email::SmtpSecurity::None,
                other => bail!("--security {other}: use starttls, tls or none"),
            };
            Change {
                from,
                settings: Settings::Smtp(SmtpSettings {
                    host,
                    port,
                    security,
                    username: username.unwrap_or_default(),
                }),
                secret: Some(if password_stdin {
                    stdin_line("password")?
                } else {
                    String::new()
                }),
            }
        }
        EmailCommand::Graph {
            tenant_id,
            client_id,
            client_secret_stdin,
            from,
            graph_url,
            login_url,
        } => {
            if !client_secret_stdin {
                bail!("pass the client secret on stdin with --client-secret-stdin");
            }
            Change {
                from,
                settings: Settings::Graph(GraphSettings {
                    tenant_id,
                    client_id,
                    url: graph_url,
                    login_url,
                }),
                secret: Some(stdin_line("client secret")?),
            }
        }
    };
    let ctx = RequestContext::system(Via::Cli).with_actor(Actor::System);
    auth.save_email_settings(&ctx, None, change).await?;
    println!("Saved. Running servers pick up the change within 15 seconds.");
    Ok(())
}

pub async fn run(config: &Config, command: AdminCommand) -> anyhow::Result<()> {
    if let AdminCommand::GenerateKek = command {
        println!("{}", huxley_crypto::generate_key_base64());
        return Ok(());
    }
    let db_config = config.database()?;
    match command {
        AdminCommand::GenerateKek => unreachable!("handled above"),
        AdminCommand::RewrapKeys { all } => rewrap_keys(config, db_config, all).await,
        AdminCommand::RunnerCa { pem } => runner_ca(config, db_config, false, false, pem).await,
        AdminCommand::RotateRunnerCa { retire_previous } => {
            runner_ca(config, db_config, true, retire_previous, false).await
        }
        AdminCommand::Email(command) => email(config, db_config, command).await,
        AdminCommand::AgentGatewayLogin {
            name,
            password_file,
        } => agent_gateway_login(db_config, &name, password_file.as_deref()).await,
        AdminCommand::PrepareRestore => crate::restore::prepare(db_config).await,
        AdminCommand::VerifyRestore { sample } => {
            crate::restore::verify(config, db_config, sample).await
        }
        AdminCommand::Bootstrap {
            org_name,
            email,
            name,
            password_stdin,
            preset,
            skip_setup,
        } => {
            bootstrap(
                db_config,
                &org_name,
                &email,
                name,
                password_stdin,
                &preset,
                skip_setup,
            )
            .await
        }
        AdminCommand::CreateUser {
            email,
            name,
            password_stdin,
            owner,
        } => {
            let db = huxley_db::connect(db_config)?;
            let (password, generated) = password(password_stdin)?;
            let ctx = RequestContext::system(Via::Cli).with_actor(Actor::System);
            let mut tx = begin_scoped(&db, &OrgScope::System).await?;
            let user = huxley_auth::create_user(&mut tx, &ctx, &email, &name, &password).await?;
            if owner {
                huxley_authz::grant_root_owner(&mut tx, &ctx, user.id).await?;
            }
            tx.commit().await?;
            println!(
                "Created user {} ({}){}",
                user.email,
                user.id,
                if owner { " with the Owner role" } else { "" }
            );
            print_generated(generated.then_some(password.as_str()));
            Ok(())
        }
        AdminCommand::VerifyAudit => {
            let owner = huxley_db::connect_owner(db_config)?;
            match audit::verify_chain(&owner).await? {
                ChainStatus::Intact { records } => {
                    println!("Audit log intact: {records} records verified.");
                    Ok(())
                }
                ChainStatus::Broken { seq, reason } => {
                    bail!("audit log chain is broken at record {seq}: {reason}")
                }
            }
        }
    }
}

async fn rewrap_keys(
    config: &Config,
    db_config: &huxley_db::DatabaseConfig,
    all: bool,
) -> anyhow::Result<()> {
    let db = huxley_db::connect(db_config)?;
    let ring = config.crypto.key_ring()?;
    let active = ring.active_id().to_owned();
    let retired: Vec<String> = ring.retired_ids().map(str::to_owned).collect();
    let crypto = huxley_crypto::Crypto::new(db, ring);
    let count = crypto
        .rewrap(&RequestContext::system(Via::Cli), None, all)
        .await?;
    println!("Re-wrapped {count} data key(s) under key-encryption key {active}.");
    if !retired.is_empty() {
        println!(
            "These key-encryption keys are no longer needed and can be removed from configuration: {}",
            retired.join(", ")
        );
    }
    Ok(())
}

async fn runner_ca(
    config: &Config,
    db_config: &huxley_db::DatabaseConfig,
    rotate: bool,
    retire_previous: bool,
    pem: bool,
) -> anyhow::Result<()> {
    use huxley_runners::registry;
    let db = huxley_db::connect(db_config)?;
    let crypto = huxley_crypto::Crypto::new(db.clone(), config.crypto.key_ring()?);
    let mut tx = begin_scoped(&db, &OrgScope::System).await?;
    if rotate {
        let ctx = RequestContext::system(Via::Cli);
        registry::rotate(&mut tx, &ctx, &crypto, retire_previous).await?;
    }
    let cas = registry::cas(&mut tx, &crypto).await?;
    let list = registry::list_cas(&mut tx).await?;
    tx.commit().await?;
    if pem {
        print!("{}", cas.bundle_pem);
        return Ok(());
    }
    if rotate {
        println!(
            "Made a new runner CA. {}",
            if retire_previous {
                "The old ones are no longer trusted: enrol Huxley's runners again."
            } else {
                "The old one stays trusted for a year; runners switch when they renew."
            }
        );
    }
    let now = time::OffsetDateTime::now_utc();
    for (i, ca) in list.iter().enumerate() {
        let until = ca.retire_at.map_or(ca.not_after, |r| r.min(ca.not_after));
        let state = if until <= now {
            "no longer trusted"
        } else if i == 0 {
            "issuing"
        } else {
            "trusted"
        };
        println!(
            "{}  made {}  expires {}  trusted until {}  {state}",
            ca.id,
            ca.created_at.date(),
            ca.not_after.date(),
            until.date()
        );
    }
    println!("Restart the API (or wait up to an hour) for the runner gateway to pick up a change.");
    Ok(())
}

/// Returns `(password, was_generated)`.
fn password(from_stdin: bool) -> anyhow::Result<(String, bool)> {
    if from_stdin {
        let mut line = String::new();
        std::io::stdin()
            .lock()
            .read_line(&mut line)
            .context("failed to read password from stdin")?;
        let password = line.trim_end_matches(['\r', '\n']).to_owned();
        huxley_auth::password::validate(&password)?;
        return Ok((password, false));
    }
    let mut bytes = [0u8; 18];
    getrandom::fill(&mut bytes).context("the operating system RNG is unavailable")?;
    Ok((URL_SAFE_NO_PAD.encode(bytes), true))
}

fn print_generated(password: Option<&str>) {
    if let Some(password) = password {
        println!();
        println!("  Generated password: {password}");
        println!("  It is shown only once. Sign in and change it from your profile.");
    }
}

/// `admin bootstrap`: the root organization, the first owner, the preset's
/// modules, and (with `skip_setup`) first-run setup marked complete.
#[allow(clippy::fn_params_excessive_bools)]
async fn bootstrap(
    db_config: &huxley_db::DatabaseConfig,
    org_name: &str,
    email: &str,
    name: Option<String>,
    password_stdin: bool,
    preset: &str,
    skip_setup: bool,
) -> anyhow::Result<()> {
    let name = name.unwrap_or_else(|| email.split('@').next().unwrap_or(email).to_owned());
    let preset = huxley_modules::Preset::parse(preset).ok_or_else(|| {
        anyhow::anyhow!("unknown preset `{preset}`: use automation, service-desk, or full")
    })?;
    let owner = huxley_db::connect_owner(db_config)?;
    huxley_db::migrate(&owner)
        .await
        .context("migrations failed")?;
    let db = huxley_db::connect(db_config)?;
    let (password, generated) = password(password_stdin)?;
    let ctx = RequestContext::system(Via::Cli);

    let mut tx = begin_scoped(&db, &OrgScope::System).await?;
    if huxley_orgs::root(&mut tx).await?.is_some() {
        bail!("this instance is already set up (a root organization exists)");
    }
    let root = huxley_orgs::create_root(&mut tx, &ctx, org_name).await?;
    let user = huxley_auth::create_user(&mut tx, &ctx, email, &name, &password).await?;
    huxley_authz::grant_root_owner(&mut tx, &ctx, user.id).await?;
    huxley_modules::apply_preset(&mut tx, &ctx, preset).await?;
    if skip_setup {
        huxley_orgs::setup::complete(&mut tx, &ctx, None).await?;
    }
    audit::record(
        &mut tx,
        &ctx,
        AuditRecord::new("instance.bootstrapped")
            .org(root.id)
            .target("user", user.id)
            .details(json!({ "rootOrg": root.name, "firstUser": user.email })),
    )
    .await?;
    tx.commit().await?;

    println!("Instance set up.");
    println!("  Root organization: {} ({})", root.name, root.id);
    println!("  First user:        {} ({})", user.email, user.id);
    print_generated(generated.then_some(password.as_str()));
    if !skip_setup {
        println!(
            "Sign in as {} to finish setting up: the setup wizard asks you to choose a new password.",
            user.email
        );
    }
    Ok(())
}

/// `huxley admin agent-gateway-login`.
async fn agent_gateway_login(
    db_config: &huxley_db::DatabaseConfig,
    name: &str,
    password_file: Option<&std::path::Path>,
) -> anyhow::Result<()> {
    let valid = name.len() <= 63
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    anyhow::ensure!(
        valid,
        "a login name is lowercase letters, digits and underscores"
    );
    anyhow::ensure!(
        !matches!(
            name,
            "huxley_app" | "huxley_agent_gateway" | "huxley_datasets_reader"
        ),
        "{name} is one of Huxley's own roles"
    );
    let mut password = String::new();
    match password_file {
        Some(path) => {
            password = std::fs::read_to_string(path)
                .with_context(|| format!("couldn't read {}", path.display()))?;
        }
        None => {
            std::io::stdin().read_line(&mut password)?;
        }
    }
    let password = zeroize::Zeroizing::new(password.trim_end_matches(['\r', '\n']).to_owned());
    anyhow::ensure!(
        password.len() >= 16,
        "use a password of at least 16 characters"
    );
    let owner = huxley_db::connect_owner(db_config)?;
    let exists: bool =
        huxley_db::sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = $1)")
            .bind(name)
            .fetch_one(&owner)
            .await?;
    // Identifiers and literals can't be bound; let PostgreSQL quote them.
    let statement: String = huxley_db::sqlx::query_scalar(if exists {
        "SELECT format('ALTER ROLE %I LOGIN PASSWORD %L', $1::text, $2::text)"
    } else {
        "SELECT format('CREATE ROLE %I LOGIN PASSWORD %L IN ROLE huxley_agent_gateway', $1::text, $2::text)"
    })
    .bind(name)
    .bind(password.as_str())
    .fetch_one(&owner)
    .await?;
    let statement = zeroize::Zeroizing::new(statement);
    huxley_db::sqlx::query(huxley_db::sqlx::AssertSqlSafe(statement.as_str()))
        .execute(&owner)
        .await
        .context("couldn't create the login (the connecting user needs CREATEROLE)")?;
    // It must be a member of the gateway role and nothing else.
    let others: Vec<String> = huxley_db::sqlx::query_scalar(
        "SELECT r.rolname FROM pg_auth_members m JOIN pg_roles r ON r.oid = m.roleid \
          JOIN pg_roles u ON u.oid = m.member WHERE u.rolname = $1 AND r.rolname <> 'huxley_agent_gateway'",
    )
    .bind(name)
    .fetch_all(&owner)
    .await?;
    anyhow::ensure!(
        others.is_empty(),
        "{name} is also a member of {}: give the gateway a login of its own",
        others.join(", ")
    );
    if exists {
        huxley_db::sqlx::query(huxley_db::sqlx::AssertSqlSafe(
            huxley_db::sqlx::query_scalar::<_, String>(
                "SELECT format('GRANT huxley_agent_gateway TO %I', $1::text)",
            )
            .bind(name)
            .fetch_one(&owner)
            .await?,
        ))
        .execute(&owner)
        .await?;
        println!("Reset the password of {name}.");
    } else {
        println!("Created login {name}, a member of huxley_agent_gateway only.");
    }
    println!(
        "Set agents.gateway.database_url (HUXLEY_AGENTS__GATEWAY__DATABASE_URL) to a URL for {name}."
    );
    Ok(())
}
