//! `NetBIOS` node-status answers from anyone on the LAN: never a panic, and
//! what's kept stays capped.
#![no_main]

use huxley_agent_proto::lan::nbstat;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let id = data.first().map_or(0, |b| u16::from(*b) << 8 | u16::from(*data.get(1).unwrap_or(&0)));
    if let Some(status) = nbstat::parse(data, id) {
        assert!(status.names.len() <= nbstat::MAX_NAMES);
        for n in &status.names {
            assert!(n.name.len() <= 15);
            assert!(n.name.bytes().all(|b| (0x20..0x7f).contains(&b)));
        }
    }
});
