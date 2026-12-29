//! `NetBIOS` node status (ADR-158): one query to UDP 137 of each IPv4 host
//! already found, and one more to those that stayed quiet. The parsing is
//! [`huxley_agent_proto::lan::nbstat`]'s; an answer counts only from the
//! address asked, with the transaction ID it was asked with.

use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use huxley_agent_proto::lan::nbstat::{self, NodeStatus};

use super::services::Lan;

/// Rounds of queries (the ADR allows three attempts per address).
const ROUNDS: usize = 2;
/// How long answers are waited for after a round's last query.
const GRACE: Duration = Duration::from_millis(1500);

/// Asks each of `targets`. `Err`: why it couldn't.
pub async fn status(lan: &Lan, targets: Vec<IpAddr>) -> Result<Vec<(IpAddr, NodeStatus)>, String> {
    let targets: Vec<IpAddr> = targets
        .into_iter()
        .filter(|ip| ip.is_ipv4() && lan.permits(*ip))
        .collect();
    if targets.is_empty() {
        return Ok(Vec::new());
    }
    let socket = Arc::new(
        tokio::net::UdpSocket::bind("0.0.0.0:0")
            .await
            .map_err(|e| format!("NetBIOS: couldn't open a socket ({e}); skipped"))?,
    );
    // A transaction ID per address, from a random start.
    let base = u16::try_from(uuid::Uuid::now_v7().as_u128() & 0xffff).unwrap_or(0);
    let asked: BTreeMap<IpAddr, u16> = targets
        .iter()
        .enumerate()
        .map(|(i, ip)| {
            let i = u16::try_from(i % 65_536).unwrap_or(0);
            (*ip, base.wrapping_add(i))
        })
        .collect();
    let answers: Arc<Mutex<BTreeMap<IpAddr, NodeStatus>>> = Arc::default();
    let stop = lan.stop.child_token();
    let _guard = stop.clone().drop_guard();
    let listener = {
        let (socket, asked, answers, stop) =
            (socket.clone(), asked.clone(), answers.clone(), stop.clone());
        tokio::spawn(async move {
            let mut buf = [0u8; 2048];
            loop {
                let received = tokio::select! {
                    () = stop.cancelled() => return,
                    r = socket.recv_from(&mut buf) => r,
                };
                let Ok((n, from)) = received else {
                    // (Windows reports an ICMP unreachable as an error.)
                    tokio::time::sleep(Duration::from_millis(5)).await;
                    continue;
                };
                let Some(id) = asked.get(&from.ip()) else {
                    continue;
                };
                if let Some(status) = nbstat::parse(&buf[..n], *id)
                    && let Ok(mut a) = answers.lock()
                {
                    a.entry(from.ip()).or_insert(status);
                }
            }
        })
    };
    for _ in 0..ROUNDS {
        let pending: Vec<(IpAddr, u16)> = asked
            .iter()
            .filter(|(ip, _)| answers.lock().is_ok_and(|a| !a.contains_key(*ip)))
            .map(|(ip, id)| (*ip, *id))
            .collect();
        if pending.is_empty() {
            break;
        }
        for (ip, id) in pending {
            if lan.stop.is_cancelled() {
                break;
            }
            lan.limiter.take().await;
            let _ = socket
                .send_to(&nbstat::query(id), SocketAddr::new(ip, nbstat::PORT))
                .await;
        }
        tokio::time::sleep(GRACE).await;
    }
    stop.cancel();
    let _ = listener.await;
    let answers = answers.lock().map_or_default(|a| a.clone());
    Ok(answers.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in host on loopback isn't asked (loopback is never probed),
    /// so this checks the plumbing with the rules relaxed: the plan covers
    /// nothing, and nothing is sent.
    #[tokio::test]
    async fn nothing_out_of_range_is_asked() {
        let lan = Lan {
            plan: huxley_agent_proto::scan::Plan::default(),
            own: vec![],
            limiter: Arc::new(super::super::rate::Limiter::new(
                100,
                Box::new(super::super::rate::SystemClock::default()),
            )),
            stop: tokio_util::sync::CancellationToken::new(),
        };
        let got = status(
            &lan,
            vec!["127.0.0.1".parse().unwrap(), "10.0.0.1".parse().unwrap()],
        )
        .await
        .unwrap();
        assert_eq!(got, vec![]);
        assert_eq!(lan.limiter.sent(), 0);
    }
}
