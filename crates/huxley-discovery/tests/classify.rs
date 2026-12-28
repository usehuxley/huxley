//! Classification table tests from recorded scans (trimmed to what
//! matters): each fixture's first device must come out as the expected
//! asset type, sure enough.

use huxley_agent_proto::discovery::{Host, ScanResults, VERSION};
use huxley_discovery::{classify, observe};
use serde::Deserialize;

#[derive(Deserialize)]
struct Case {
    name: String,
    expect: String,
    #[serde(default)]
    min: Option<u8>,
    #[serde(default)]
    max: Option<u8>,
    hosts: Vec<Host>,
}

#[test]
fn recorded_devices_are_classified() {
    let cases: Vec<Case> =
        serde_json::from_str(include_str!("fixtures/devices.json")).expect("fixtures parse");
    let mut wrong = Vec::new();
    for case in &cases {
        // Every fixture is valid results, as an agent would send them.
        ScanResults {
            version: VERSION,
            hosts: case.hosts.clone(),
            ..ScanResults::default()
        }
        .check()
        .unwrap_or_else(|e| panic!("{}: {e}", case.name));
        let devices = observe::group(&case.hosts);
        let got = classify::classify(&devices[0]);
        let sure = case.min.is_none_or(|m| got.confidence >= m)
            && case.max.is_none_or(|m| got.confidence <= m);
        if got.type_key != case.expect || !sure {
            wrong.push(format!(
                "{}: {} ({}), evidence {:?}",
                case.name,
                got.type_key,
                got.confidence,
                got.evidence
                    .iter()
                    .map(|e| format!("{} {} → {} {}", e.signal, e.detail, e.type_key, e.weight))
                    .collect::<Vec<_>>()
            ));
        }
    }
    assert!(wrong.is_empty(), "misclassified:\n{}", wrong.join("\n"));
}

#[test]
fn vendors_and_names_come_through() {
    let cases: Vec<Case> = serde_json::from_str(include_str!("fixtures/devices.json")).unwrap();
    let catalyst = observe::group(&cases[0].hosts).remove(0);
    assert_eq!(catalyst.display_name(), "SW-CORE-01");
    assert_eq!(catalyst.serial.as_deref(), Some("FOC2412X0AB"));
    assert_eq!(catalyst.model.as_deref(), Some("C9300-48P"));
    assert_eq!(catalyst.firmware.as_deref(), Some("17.9.4a"));
    assert_eq!(catalyst.vendor.as_deref(), Some("Cisco"));
    let brother = observe::group(&cases[8].hosts).remove(0);
    assert_eq!(brother.display_name(), "Brother HL-L2350DW series");
    assert_eq!(brother.model.as_deref(), Some("Brother HL-L2350DW series"));
    assert!(brother.vendor.as_deref().unwrap().starts_with("Brother"));
    let hikvision = observe::group(&cases[11].hosts).remove(0);
    // No name at all: the vendor and address.
    assert_eq!(
        hikvision.display_name(),
        "Hangzhou Hikvision Digital Technology 192.168.1.80"
    );
}
