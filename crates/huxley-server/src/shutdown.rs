//! Shutdown signal handling.

use tokio_util::sync::CancellationToken;

/// Cancels `token` on SIGINT (Ctrl-C) or SIGTERM (container stop).
pub fn spawn_signal_listener(token: CancellationToken) {
    tokio::spawn(async move {
        let ctrl_c = async {
            if let Err(e) = tokio::signal::ctrl_c().await {
                tracing::error!(error = %e, "failed to listen for Ctrl-C");
                std::future::pending::<()>().await;
            }
        };

        #[cfg(unix)]
        let terminate = async {
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(mut signal) => {
                    signal.recv().await;
                }
                Err(e) => {
                    tracing::error!(error = %e, "failed to listen for SIGTERM");
                    std::future::pending::<()>().await;
                }
            }
        };
        #[cfg(not(unix))]
        let terminate = std::future::pending::<()>();

        tokio::select! {
            () = ctrl_c => tracing::info!("received Ctrl-C, shutting down"),
            () = terminate => tracing::info!("received SIGTERM, shutting down"),
        }
        token.cancel();
    });
}

/// The exit status after the database was replaced under the process (the
/// setup wizard's Restore From Backup, sc-428): `EX_TEMPFAIL`, for the
/// supervisor (Docker's restart policy, systemd, Kubernetes) to start it
/// again.
pub const RESTART_EXIT_CODE: i32 = 75;

/// The database was replaced: the process stopped to be started again.
#[derive(Debug)]
pub struct DatabaseReplaced;

impl std::fmt::Display for DatabaseReplaced {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "the database was replaced by a restore from a backup: exiting, to be started again",
        )
    }
}

impl std::error::Error for DatabaseReplaced {}

/// Cancels `token` when the database `pool` reaches is replaced under this
/// process; the flag says it was.
pub fn spawn_replacement_watch(
    pool: huxley_db::sqlx::PgPool,
    token: CancellationToken,
) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    let replaced = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = replaced.clone();
    tokio::spawn(async move {
        if huxley_engine::backup::replace::watch_for_replacement(&pool, &token).await {
            tracing::warn!("the database was replaced by a restore: stopping, to start again");
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
            token.cancel();
        }
    });
    replaced
}

/// `result`, or [`DatabaseReplaced`] when `replaced`.
pub fn after(
    result: anyhow::Result<()>,
    replaced: &std::sync::atomic::AtomicBool,
) -> anyhow::Result<()> {
    if replaced.load(std::sync::atomic::Ordering::SeqCst) {
        if let Err(e) = result {
            tracing::warn!(error = %format!("{e:#}"), "while stopping after the restore");
        }
        return Err(DatabaseReplaced.into());
    }
    result
}

/// Exits with [`RESTART_EXIT_CODE`] when `result` is [`DatabaseReplaced`].
pub fn exit_if_replaced(result: &anyhow::Result<()>) {
    if result
        .as_ref()
        .is_err_and(anyhow::Error::is::<DatabaseReplaced>)
    {
        eprintln!("{DatabaseReplaced}");
        std::process::exit(RESTART_EXIT_CODE);
    }
}
