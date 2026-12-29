//! mDNS / DNS-SD (ADR-158): which service types the link offers
//! (`_services._dns-sd._udp`), plus a fixed list of the types that say
//! most about a device, then each type's instances with their SRV and TXT
//! records. Through the `mdns-sd` querier, on UDP 5353 beside the system's
//! own responder (`SO_REUSEPORT`).
//!
//! The querier is started for one scan and shut down after it. It's
//! limited to the device's interfaces on the job's networks, registers
//! nothing (so it answers no one), and keeps answers only from addresses
//! the job covers.

use std::collections::BTreeSet;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use huxley_agent_proto::discovery::Mdns;
use mdns_sd::{IfKind, IfPredicate, ServiceDaemon, ServiceEvent};

use super::services::Lan;

/// The meta-query: every service type on the link.
const META: &str = "_services._dns-sd._udp.local.";
/// Types asked for whether or not the meta-query lists them (some devices
/// don't answer it): printers, cameras, media and smart-home devices, file
/// servers and computers.
const KNOWN: &[&str] = &[
    "_ipp._tcp",
    "_ipps._tcp",
    "_printer._tcp",
    "_pdl-datastream._tcp",
    "_scanner._tcp",
    "_axis-video._tcp",
    "_rtsp._tcp",
    "_googlecast._tcp",
    "_airplay._tcp",
    "_raop._tcp",
    "_hap._tcp",
    "_hue._tcp",
    "_sonos._tcp",
    "_spotify-connect._tcp",
    "_smb._tcp",
    "_afpovertcp._tcp",
    "_workstation._tcp",
    "_device-info._tcp",
    "_companion-link._tcp",
    "_sip._udp",
    "_http._tcp",
];
/// Service types browsed in one scan, at most.
const MAX_TYPES: usize = 48;
/// How long the first round (the meta-query and the known types) listens.
const FIRST_ROUND: Duration = Duration::from_secs(3);
/// How long the second round (types only the meta-query found) listens.
const SECOND_ROUND: Duration = Duration::from_secs(3);
/// Instances kept in one scan, at most.
const MAX_INSTANCES: usize = 8192;

/// One service instance at one address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    pub ip: IpAddr,
    /// Its host name, without `.local.`.
    pub host: Option<String>,
    pub record: Mdns,
}

/// Browses the link. `Err`: why it couldn't (with the method skipped).
pub async fn browse(lan: &Lan) -> Result<Vec<Service>, String> {
    let links: Vec<IpAddr> = lan.links().iter().map(|o| o.ip).collect();
    if links.is_empty() {
        return Ok(Vec::new());
    }
    let daemon = ServiceDaemon::new()
        .map_err(|e| format!("mDNS: couldn't listen on UDP 5353 ({e}); skipped"))?;
    let result = run(&daemon, lan, links).await;
    if let Ok(done) = daemon.shutdown() {
        let _ = tokio::time::timeout(Duration::from_secs(2), done.recv_async()).await;
    }
    result
}

async fn run(
    daemon: &ServiceDaemon,
    lan: &Lan,
    links: Vec<IpAddr>,
) -> Result<Vec<Service>, String> {
    let setup = |e: mdns_sd::Error| format!("mDNS: couldn't set up the querier ({e}); skipped");
    daemon.disable_interface(IfKind::All).map_err(setup)?;
    daemon
        .enable_interface(IfKind::Predicate(IfPredicate::new(move |i| {
            links.contains(&i.ip())
        })))
        .map_err(setup)?;
    daemon.set_multicast_loop_v4(false).map_err(setup)?;
    daemon.set_multicast_loop_v6(false).map_err(setup)?;

    let found = Arc::new(Mutex::new(Vec::<Service>::new()));
    let types = Arc::new(Mutex::new(BTreeSet::<String>::new()));
    let mut browsed: BTreeSet<String> = BTreeSet::new();

    // The first round: what the link lists, and the known types.
    let mut first = vec![META.to_owned()];
    first.extend(KNOWN.iter().map(|t| format!("{t}.local.")));
    let mut listeners = tokio::task::JoinSet::new();
    for ty in first {
        start(daemon, lan, &ty, &mut listeners, &found, &types).await;
        browsed.insert(ty);
    }
    wait(&mut listeners, FIRST_ROUND, lan).await;
    for ty in &browsed {
        let _ = daemon.stop_browse(ty);
    }

    // The second round: types only the meta-query turned up.
    let more: Vec<String> = types.lock().map_or_default(|t| {
        t.iter()
            .filter(|t| !browsed.contains(*t))
            .cloned()
            .collect()
    });
    let room = MAX_TYPES.saturating_sub(browsed.len());
    let mut second = Vec::new();
    for ty in more.into_iter().take(room) {
        start(daemon, lan, &ty, &mut listeners, &found, &types).await;
        second.push(ty);
    }
    if !second.is_empty() {
        wait(&mut listeners, SECOND_ROUND, lan).await;
        for ty in &second {
            let _ = daemon.stop_browse(ty);
        }
    }
    listeners.abort_all();
    Ok(found.lock().map_or_default(|f| f.clone()))
}

/// Starts browsing `ty` (one turn from the budget), collecting what comes
/// back until the round ends.
async fn start(
    daemon: &ServiceDaemon,
    lan: &Lan,
    ty: &str,
    listeners: &mut tokio::task::JoinSet<()>,
    found: &Arc<Mutex<Vec<Service>>>,
    types: &Arc<Mutex<BTreeSet<String>>>,
) {
    lan.limiter.take().await;
    let Ok(events) = daemon.browse(ty) else {
        return;
    };
    let (lan, found, types, meta) = (lan.clone(), found.clone(), types.clone(), ty == META);
    listeners.spawn(async move {
        while let Ok(event) = events.recv_async().await {
            match event {
                ServiceEvent::ServiceFound(_, name) if meta => {
                    if let Some(t) = service_type(&name)
                        && let Ok(mut types) = types.lock()
                        && types.len() < MAX_TYPES
                    {
                        types.insert(format!("{t}.local."));
                    }
                }
                ServiceEvent::ServiceResolved(resolved) => {
                    let Ok(mut found) = found.lock() else {
                        return;
                    };
                    for scoped in resolved.get_addresses() {
                        let ip = scoped.to_ip_addr();
                        if found.len() >= MAX_INSTANCES || !lan.permits(ip) {
                            continue;
                        }
                        if let Some(record) = record(&resolved) {
                            found.push(Service {
                                ip,
                                host: host_name(&resolved.host),
                                record,
                            });
                        }
                    }
                }
                _ => {}
            }
        }
    });
}

/// Waits out a round, or until the scan stops.
async fn wait(listeners: &mut tokio::task::JoinSet<()>, round: Duration, lan: &Lan) {
    tokio::select! {
        () = tokio::time::sleep(round) => {}
        () = lan.stop.cancelled() => listeners.abort_all(),
    }
}

/// `_ipp._tcp` from `_ipp._tcp.local.`; `None` for anything that isn't a
/// service type.
pub fn service_type(name: &str) -> Option<String> {
    let t = name.trim_end_matches('.').strip_suffix(".local")?;
    let (service, proto) = t.rsplit_once('.')?;
    let ok = service.starts_with('_')
        && service.len() <= 64
        && service[1..]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
        && matches!(proto, "_tcp" | "_udp");
    ok.then(|| t.to_owned())
}

/// The results schema's record for a resolved instance.
fn record(resolved: &mdns_sd::ResolvedService) -> Option<Mdns> {
    let service = service_type(resolved.get_primary_type())?;
    let suffix = format!(".{}", resolved.get_primary_type());
    let instance = resolved
        .fullname
        .strip_suffix(&suffix)
        .map(mdns_sd::instance_name_unescaped)
        .and_then(|i| clean(&i));
    let txt = resolved
        .get_properties()
        .iter()
        .take(32)
        .filter_map(|p| {
            let text = if p.val().is_some() {
                format!("{}={}", p.key(), p.val_str())
            } else {
                p.key().to_owned()
            };
            clean(&text)
        })
        .collect();
    Some(Mdns {
        service,
        instance,
        port: Some(resolved.port).filter(|p| *p != 0),
        txt,
    })
}

/// `printer` from `printer.local.`.
fn host_name(host: &str) -> Option<String> {
    clean(host.trim_end_matches('.').trim_end_matches(".local"))
}

/// Text to keep: no control characters, at most 500 characters.
fn clean(raw: &str) -> Option<String> {
    let out: String = raw.chars().filter(|c| !c.is_control()).take(500).collect();
    let out = out.trim().to_owned();
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_types() {
        assert_eq!(
            service_type("_ipp._tcp.local.").as_deref(),
            Some("_ipp._tcp")
        );
        assert_eq!(
            service_type("_sip._udp.local").as_deref(),
            Some("_sip._udp")
        );
        for bad in [
            "printer._ipp._tcp.local.x",
            "_ipp._sctp.local.",
            "ipp._tcp.local.",
            "_ip p._tcp.local.",
            "_ipp._tcp.example.com.",
            "",
        ] {
            assert_eq!(service_type(bad), None, "{bad}");
        }
        assert_eq!(host_name("BRN001122.local.").as_deref(), Some("BRN001122"));
        assert_eq!(host_name(".local."), None);
    }

    /// The fixed list asks for what the classifier reads. (Browsing itself
    /// is tested in the lab, `scripts/discovery-lab.sh`.)
    #[test]
    fn known_types_cover_the_classifier() {
        for t in [
            "_ipp._tcp",
            "_axis-video._tcp",
            "_googlecast._tcp",
            "_hap._tcp",
        ] {
            assert!(KNOWN.contains(&t), "{t}");
        }
        assert!(KNOWN.len() < MAX_TYPES);
    }
}
