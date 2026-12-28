//! The network process's side of the results socket (ADR-158): it hears
//! what the scan process can do, for the heartbeat, and passes its reports
//! and results to the gateway as they are. It checks nothing: the gateway
//! takes them as hostile input.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use huxley_agent_proto::proto::agent_gateway_client::AgentGatewayClient;
use huxley_agent_proto::proto::{ReportScanRequest, ScanResultsChunk, ScanStats};
use tokio_util::sync::CancellationToken;
use tonic::Code;
use tonic::transport::Channel;

use crate::ipc::{self, NetToScan, ScanItem, ScanToNet, ScannerStatus};

/// A status older than this means the scan process isn't there.
const STALE: Duration = Duration::from_secs(90);

#[derive(Debug, Default)]
pub struct ScanLink {
    status: Mutex<Option<(ScannerStatus, Instant)>>,
    gateway: tokio::sync::Mutex<Option<AgentGatewayClient<Channel>>>,
}

impl ScanLink {
    pub fn new() -> std::sync::Arc<Self> {
        std::sync::Arc::default()
    }

    /// The scan process's last word, if it's recent.
    pub fn scanner(&self) -> Option<ScannerStatus> {
        self.status
            .lock()
            .ok()?
            .as_ref()
            .filter(|(_, at)| at.elapsed() < STALE)
            .map(|(s, _)| s.clone())
    }

    /// Sets (or clears) the gateway connection results go out on.
    pub async fn set_gateway(&self, gateway: Option<AgentGatewayClient<Channel>>) {
        *self.gateway.lock().await = gateway;
    }

    fn heard(&self, status: ScannerStatus) {
        if let Ok(mut s) = self.status.lock() {
            *s = Some((status, Instant::now()));
        }
    }

    /// Passes `item` to the gateway.
    pub async fn deliver(&self, item: ScanItem) -> NetToScan {
        let Some(mut gateway) = self.gateway.lock().await.clone() else {
            return NetToScan::Retry {
                reason: "not connected to the gateway".into(),
            };
        };
        let sent = match item {
            ScanItem::Report {
                scan_id,
                status,
                reason,
                counts,
            } => gateway
                .report_scan(ReportScanRequest {
                    scan_id: scan_id.to_string(),
                    status,
                    reason,
                    stats: Some(ScanStats {
                        addresses: counts.addresses,
                        probes: counts.probes,
                        hosts: counts.hosts,
                        millis: counts.millis,
                        methods: counts.methods,
                        skipped: counts.skipped,
                    }),
                    refused_ranges: Vec::new(),
                })
                .await
                .map(drop),
            ScanItem::Chunk {
                scan_id,
                seq,
                last,
                json,
            } => gateway
                .push_scan_results(ScanResultsChunk {
                    scan_id: scan_id.to_string(),
                    seq,
                    last,
                    results_json: json.into_bytes(),
                })
                .await
                .map(drop),
        };
        match sent {
            Ok(()) => NetToScan::Delivered,
            Err(status)
                if matches!(
                    status.code(),
                    Code::InvalidArgument | Code::NotFound | Code::FailedPrecondition
                ) =>
            {
                NetToScan::Refused {
                    reason: status.message().to_owned(),
                }
            }
            Err(status) => NetToScan::Retry {
                reason: status.message().to_owned(),
            },
        }
    }
}

/// Serves the scan process on the results socket until `stop`.
pub async fn serve(
    mut listener: crate::transport::Listener,
    link: std::sync::Arc<ScanLink>,
    stop: CancellationToken,
) {
    loop {
        let accepted = tokio::select! {
            () = stop.cancelled() => return,
            accepted = listener.accept() => accepted,
        };
        let Ok((mut stream, allowed)) = accepted else {
            continue;
        };
        if !allowed {
            tracing::warn!("refused a connection to the results socket from another user");
            continue;
        }
        let link = link.clone();
        tokio::spawn(async move {
            while let Ok(message) = ipc::read_frame::<ScanToNet>(&mut stream).await {
                let answer = match message {
                    ScanToNet::Status { status } => {
                        link.heard(status);
                        NetToScan::Ok
                    }
                    ScanToNet::Deliver { item } => link.deliver(item).await,
                };
                if ipc::write_frame(&mut stream, &answer).await.is_err() {
                    break;
                }
            }
        });
    }
}
