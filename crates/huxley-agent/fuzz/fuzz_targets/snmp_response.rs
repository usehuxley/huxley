//! An SNMP response from a LAN host (ADR-158 §5), as the scan process
//! parses it: v1/v2c and v3 messages, their variable bindings, and what
//! the results make of them. Nothing may panic, and whatever the bytes,
//! the results must be ones the server takes.
#![no_main]

use huxley_agent::scan::snmp_decode;
use huxley_agent_proto::discovery::{self, Host, ScanResults};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    for rows in [
        snmp_decode::message_rows(data),
        snmp_decode::v3_message_rows(data),
    ]
    .into_iter()
    .flatten()
    {
        let mut snmp = snmp_decode::decode(&rows);
        snmp.credential = Some("snmp-1".into());
        let results = ScanResults {
            version: discovery::VERSION,
            hosts: vec![Host {
                ip: "10.0.0.1".into(),
                snmp: Some(snmp),
                ..Host::default()
            }],
            ..ScanResults::default()
        };
        let json = serde_json::to_vec(&results).unwrap();
        ScanResults::parse(&json).expect("results the server takes");
    }
});
