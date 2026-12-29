//! The service probes (ADR-158 slice 6): what devices say about themselves
//! over mDNS/DNS-SD ([`super::mdns`]), SSDP ([`super::ssdp`]) and `NetBIOS`
//! node status ([`super::netbios`]).
//!
//! - **In range only.** The multicast searches go out only on the device's
//!   own subnets that overlap the job's networks, and answers from
//!   addresses the job doesn't cover are dropped unread. Node-status
//!   queries go only to IPv4 hosts already found.
//! - **Read-only and rate-limited.** Each search, query and description
//!   fetch takes a turn from the scan's budget. Nothing is registered or
//!   announced: the mDNS querier answers no one.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::sync::Arc;

use huxley_agent_proto::discovery::{Mdns, Netbios, Ssdp};
use huxley_agent_proto::scan::{Method, Plan};
use ipnet::IpNet;
use tokio_util::sync::CancellationToken;

use super::neighbours::Own;
use super::rate::Limiter;

/// Records kept per host and protocol (the results schema's cap).
pub const MAX_RECORDS: usize = 64;
/// The methods run here.
pub const METHODS: [Method; 3] = [Method::Mdns, Method::Ssdp, Method::Netbios];

/// What a host said about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Heard {
    pub mdns: Vec<Mdns>,
    pub ssdp: Vec<Ssdp>,
    pub netbios: Option<Netbios>,
    /// The MAC its node-status answer gave.
    pub nbstat_mac: Option<String>,
    /// Its mDNS host name, without `.local.`.
    pub mdns_host: Option<String>,
}

impl Heard {
    pub fn is_empty(&self) -> bool {
        self.mdns.is_empty() && self.ssdp.is_empty() && self.netbios.is_none()
    }

    fn add_mdns(&mut self, m: Mdns) {
        if self.mdns.len() < MAX_RECORDS
            && !self
                .mdns
                .iter()
                .any(|x| x.service == m.service && x.instance == m.instance)
        {
            self.mdns.push(m);
        }
    }

    fn add_ssdp(&mut self, s: Ssdp) {
        if self.ssdp.len() < MAX_RECORDS && !self.ssdp.iter().any(|x| x.st == s.st) {
            self.ssdp.push(s);
        }
    }
}

/// What the probes may touch.
#[derive(Debug, Clone)]
pub struct Lan {
    pub plan: Plan,
    pub own: Vec<Own>,
    pub limiter: Arc<Limiter>,
    pub stop: CancellationToken,
}

impl Lan {
    /// Whether an address is one the job covers (and may be probed).
    pub fn permits(&self, ip: IpAddr) -> bool {
        let own: Vec<IpAddr> = self.own.iter().map(|o| o.ip).collect();
        let attached: Vec<IpNet> = self.own.iter().map(|o| o.net).collect();
        self.plan.permits(ip, &own, &attached)
    }

    /// The device's own addresses on subnets that overlap the job's
    /// networks: where a multicast search may go out.
    pub fn links(&self) -> Vec<Own> {
        self.own
            .iter()
            .filter(|o| !o.ip.is_loopback())
            .filter(|o| {
                self.plan
                    .nets
                    .iter()
                    .any(|n| n.contains(&o.net.network()) || o.net.contains(&n.network()))
            })
            .copied()
            .collect()
    }
}

/// What the service probes found, and how it went.
#[derive(Debug, Default)]
pub struct Outcome {
    pub heard: BTreeMap<IpAddr, Heard>,
    pub ran: Vec<String>,
    pub skipped: Vec<String>,
    pub notes: Vec<String>,
}

impl Outcome {
    fn host(&mut self, ip: IpAddr) -> &mut Heard {
        self.heard.entry(ip).or_default()
    }
}

/// Runs the service methods the job asked for: mDNS and SSDP side by side,
/// then node status on `live` and whatever they found.
pub async fn run(methods: &BTreeSet<Method>, lan: &Lan, live: &[IpAddr]) -> Outcome {
    let mut out = Outcome::default();
    let want = |m| methods.contains(&m);
    let (mdns, ssdp) = tokio::join!(
        async {
            if want(Method::Mdns) {
                Some(super::mdns::browse(lan).await)
            } else {
                None
            }
        },
        async {
            if want(Method::Ssdp) {
                Some(super::ssdp::search(lan).await)
            } else {
                None
            }
        },
    );
    for (method, result) in [
        (Method::Mdns, mdns.map(|r| r.map(Found::Mdns))),
        (Method::Ssdp, ssdp.map(|r| r.map(Found::Ssdp))),
    ] {
        match result {
            None => {}
            Some(Ok(found)) => {
                out.ran.push(method.as_str().into());
                found.into_outcome(&mut out);
            }
            Some(Err(note)) => {
                out.skipped.push(method.as_str().into());
                out.notes.push(note);
            }
        }
    }
    if want(Method::Netbios) {
        let mut targets: BTreeSet<IpAddr> = live.iter().copied().collect();
        targets.extend(out.heard.keys().copied());
        match super::netbios::status(lan, targets.into_iter().filter(IpAddr::is_ipv4).collect())
            .await
        {
            Ok(answers) => {
                out.ran.push(Method::Netbios.as_str().into());
                for (ip, status) in answers {
                    let h = out.host(ip);
                    h.nbstat_mac = status.mac_text();
                    let netbios = Netbios {
                        name: status.computer_name().map(str::to_owned),
                        workgroup: status.workgroup().map(str::to_owned),
                    };
                    if netbios.name.is_some() || netbios.workgroup.is_some() {
                        h.netbios = Some(netbios);
                    }
                }
            }
            Err(note) => {
                out.skipped.push(Method::Netbios.as_str().into());
                out.notes.push(note);
            }
        }
    }
    out
}

/// One multicast probe's findings.
enum Found {
    Mdns(Vec<super::mdns::Service>),
    Ssdp(Vec<(IpAddr, Ssdp)>),
}

impl Found {
    fn into_outcome(self, out: &mut Outcome) {
        match self {
            Self::Mdns(services) => {
                for s in services {
                    let h = out.host(s.ip);
                    if h.mdns_host.is_none() {
                        h.mdns_host.clone_from(&s.host);
                    }
                    h.add_mdns(s.record);
                }
            }
            Self::Ssdp(answers) => {
                for (ip, s) in answers {
                    out.host(ip).add_ssdp(s);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lan(nets: &[&str], own: &[(&str, &str)]) -> Lan {
        Lan {
            plan: Plan {
                nets: nets.iter().map(|n| n.parse().unwrap()).collect(),
                refused: vec![],
                addresses: 0,
                allow_public: false,
            },
            own: own
                .iter()
                .map(|(ip, net)| Own {
                    ip: ip.parse().unwrap(),
                    net: net.parse().unwrap(),
                })
                .collect(),
            limiter: Arc::new(Limiter::new(
                100,
                Box::new(super::super::rate::SystemClock::default()),
            )),
            stop: CancellationToken::new(),
        }
    }

    /// Searches go out only where the job's networks are; answers count
    /// only from addresses the job covers.
    #[test]
    fn only_links_and_hosts_in_range() {
        let l = lan(
            &["192.168.10.0/25"],
            &[
                ("192.168.10.5", "192.168.10.0/24"),
                ("10.1.0.5", "10.1.0.0/16"),
                ("127.0.0.1", "127.0.0.0/8"),
            ],
        );
        let links: Vec<String> = l.links().iter().map(|o| o.ip.to_string()).collect();
        assert_eq!(links, ["192.168.10.5"]);
        assert!(l.permits("192.168.10.20".parse().unwrap()));
        assert!(
            !l.permits("192.168.10.200".parse().unwrap()),
            "outside the /25"
        );
        assert!(
            !l.permits("192.168.10.5".parse().unwrap()),
            "its own address"
        );
        assert!(!l.permits("10.1.0.9".parse().unwrap()));
        // A job wider than the subnet still uses the link.
        let wide = lan(&["192.168.0.0/16"], &[("192.168.10.5", "192.168.10.0/24")]);
        assert_eq!(wide.links().len(), 1);
    }

    #[test]
    fn records_are_deduplicated_and_capped() {
        let mut h = Heard::default();
        for i in 0..100 {
            h.add_mdns(Mdns {
                service: "_ipp._tcp".into(),
                instance: Some(format!("p{}", i % 70)),
                ..Mdns::default()
            });
            h.add_ssdp(Ssdp {
                st: Some(format!("st{}", i % 3)),
                ..Ssdp::default()
            });
        }
        assert_eq!(h.mdns.len(), MAX_RECORDS);
        assert_eq!(h.ssdp.len(), 3);
    }
}
